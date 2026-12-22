//! Safe `picoserve` runtime and TCP socket bindings for `xarxa`-backed `embassy-net`.

use embassy_futures::select::{select, Either};
use embassy_net::tcp::{Error as TcpError, TcpReader, TcpSocket, TcpWriter};

use crate::config::CLOSE_LINGER_TIMEOUT;

/// Marker runtime type decoupling `picoserve` from its `smoltcp`-tied `embassy` feature.
pub struct XarxaEmbassyRuntime;

/// `embassy_time`-backed timer implementing `picoserve::Timer<XarxaEmbassyRuntime>`.
#[derive(Clone, Copy, Default)]
pub struct XarxaEmbassyTimer;

impl picoserve::Timer<XarxaEmbassyRuntime> for XarxaEmbassyTimer {
    async fn delay(&self, duration: picoserve::time::Duration) {
        embassy_time::Timer::after_millis(duration.as_millis()).await;
    }
}

/// Convert an `embassy_time::Duration` into `picoserve::time::Duration`.
pub const fn to_pico_duration(duration: embassy_time::Duration) -> picoserve::time::Duration {
    picoserve::time::Duration::from_millis(duration.as_millis())
}

#[derive(Debug, Clone, Copy)]
pub struct XarxaIoError(pub TcpError);

impl core::fmt::Display for XarxaIoError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl core::error::Error for XarxaIoError {}

impl picoserve::io::Error for XarxaIoError {
    fn kind(&self) -> picoserve::io::ErrorKind {
        picoserve::io::ErrorKind::ConnectionReset
    }
}

pub struct XarxaTcpReadHalf<'a, 'd>(pub TcpReader<'a, 'd>);

impl picoserve::io::ErrorType for XarxaTcpReadHalf<'_, '_> {
    type Error = XarxaIoError;
}

impl picoserve::io::Read for XarxaTcpReadHalf<'_, '_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        self.0.read(buf).await.map_err(XarxaIoError)
    }
}

pub struct XarxaTcpWriteHalf<'a, 'd>(pub TcpWriter<'a, 'd>);

impl picoserve::io::ErrorType for XarxaTcpWriteHalf<'_, '_> {
    type Error = XarxaIoError;
}

impl picoserve::io::BaseWrite for XarxaTcpWriteHalf<'_, '_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        self.0.write(buf).await.map_err(XarxaIoError)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush().await.map_err(XarxaIoError)
    }
}

impl picoserve::io::Write for XarxaTcpWriteHalf<'_, '_> {
    async fn write_with<F: FnOnce(picoserve::mem::BorrowedCursor<'_>) -> Res, Res>(
        &mut self,
        f: F,
    ) -> Result<Res, Self::Error> {
        let mut result = None;
        self.0
            .write_with(|buffer| {
                let mut buffer = picoserve::mem::BorrowedBuffer::new(buffer);
                result = Some(f(buffer.unfilled()));
                buffer.filled().len()
            })
            .await
            .map_err(XarxaIoError)?;
        Ok(result.expect("a successful write runs the closure"))
    }
}

pub struct XarxaPicoserveSocket<'s, 'd>(pub TcpSocket<'s, 'd>);

impl<'s, 'd> picoserve::io::Socket<XarxaEmbassyRuntime> for XarxaPicoserveSocket<'s, 'd> {
    type Error = XarxaIoError;
    type ReadHalf<'a>
        = XarxaTcpReadHalf<'a, 'd>
    where
        Self: 'a;
    type WriteHalf<'a>
        = XarxaTcpWriteHalf<'a, 'd>
    where
        Self: 'a;

    fn split(&mut self) -> (Self::ReadHalf<'_>, Self::WriteHalf<'_>) {
        let (reader, writer) = self.0.split();
        (XarxaTcpReadHalf(reader), XarxaTcpWriteHalf(writer))
    }

    async fn abort<T: picoserve::Timer<XarxaEmbassyRuntime>>(
        mut self,
        timeouts: &picoserve::Timeouts,
        timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        self.0.abort();
        timer
            .run_with_timeout(timeouts.write, self.0.flush())
            .await
            .map_err(picoserve::Error::WriteTimeout)?
            .map_err(|e| picoserve::Error::Write(XarxaIoError(e)))
    }

    async fn shutdown<T: picoserve::Timer<XarxaEmbassyRuntime>>(
        mut self,
        timeouts: &picoserve::Timeouts,
        timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        self.0.close();

        {
            let (mut rx, mut tx) = self.0.split();
            let discard_fut = async {
                let mut discard_buf = [0u8; 128];
                loop {
                    match rx.read(&mut discard_buf).await {
                        Ok(0) => return Ok(()),
                        Ok(_) => {}
                        Err(e) => return Err(e),
                    }
                }
            };
            let flush_fut = async {
                tx.flush().await?;
                core::future::pending::<Result<(), TcpError>>().await
            };

            match select(linger_for_peer_close(timer, discard_fut), flush_fut).await {
                Either::First(res) => {
                    res.map_err(|e| picoserve::Error::Read(XarxaIoError(e)))?;
                }
                Either::Second(res) => {
                    res.map_err(|e| picoserve::Error::Write(XarxaIoError(e)))?;
                }
            }
        }

        timer
            .run_with_timeout(timeouts.write, self.0.flush())
            .await
            .map_err(picoserve::Error::WriteTimeout)?
            .map_err(|e| picoserve::Error::Write(XarxaIoError(e)))
    }
}

/// Waits for the peer to close its side, but no longer than [`CLOSE_LINGER_TIMEOUT`].
///
/// Browsers keep answered connections half-open. Each one holds an HTTP worker, so a peer that
/// never closes must not count as an error or block the server.
async fn linger_for_peer_close<T: picoserve::Timer<XarxaEmbassyRuntime>, E>(
    timer: &T,
    peer_closed: impl core::future::Future<Output = Result<(), E>>,
) -> Result<(), E> {
    timer
        .run_with_timeout(to_pico_duration(CLOSE_LINGER_TIMEOUT), peer_closed)
        .await
        .unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use embassy_time::{Duration, Instant};

    #[test]
    fn peer_that_never_closes_releases_the_worker_after_the_linger_time() {
        // Arrange
        let never_closes = core::future::pending::<Result<(), TcpError>>();
        let started = Instant::now();

        // Act
        let result =
            futures::executor::block_on(linger_for_peer_close(&XarxaEmbassyTimer, never_closes));

        // Assert
        assert!(result.is_ok());
        assert!(started.elapsed() < CLOSE_LINGER_TIMEOUT + Duration::from_secs(1));
    }

    #[test]
    fn peer_that_closes_releases_the_worker_at_once() {
        // Arrange
        let closes = core::future::ready(Ok::<(), TcpError>(()));
        let started = Instant::now();

        // Act
        let result = futures::executor::block_on(linger_for_peer_close(&XarxaEmbassyTimer, closes));

        // Assert
        assert!(result.is_ok());
        assert!(started.elapsed() < CLOSE_LINGER_TIMEOUT);
    }
}
