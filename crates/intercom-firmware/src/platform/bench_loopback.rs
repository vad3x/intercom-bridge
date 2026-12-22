//! Records Talk audio and plays it back as Listen audio, for tests without an intercom line.

use core::cell::RefCell;

use embassy_sync::blocking_mutex::{raw::CriticalSectionRawMutex, Mutex};

const MAX_LOOPBACK_FRAMES: usize = 500; // 10 seconds @ 20 ms/frame

struct Storage {
    state: intercom_media::BenchLoopbackState,
    frames: alloc::vec::Vec<intercom_media::PcmFrame>,
    was_recording: bool,
}

static STORAGE: Mutex<CriticalSectionRawMutex, RefCell<Option<Storage>>> =
    Mutex::new(RefCell::new(None));

pub fn init() {
    let frames = alloc::vec![intercom_media::PcmFrame::SILENCE; MAX_LOOPBACK_FRAMES];
    STORAGE.lock(|cell| {
        *cell.borrow_mut() = Some(Storage {
            state: intercom_media::BenchLoopbackState::new(),
            frames,
            was_recording: false,
        });
    });
    intercom_media::set_bench_tx_tap(Some(on_tx_frame));
    intercom_media::set_bench_loopback_reader(Some(read_frame));
    log::info!(
        "Bench talk loopback enabled: {} frames ({} s max)",
        MAX_LOOPBACK_FRAMES,
        MAX_LOOPBACK_FRAMES / 50
    );
}

fn read_frame(index: usize) -> (usize, Option<intercom_media::PcmFrame>) {
    STORAGE.lock(|cell| {
        let guard = cell.borrow();
        let Some(storage) = guard.as_ref() else {
            return (0, None);
        };
        let len = storage.state.recorded_frames().min(storage.frames.len());
        let frame = (index < len).then(|| storage.frames[index]);
        (len, frame)
    })
}

fn on_tx_frame(frame: &intercom_media::PcmFrame) {
    let now_ms = embassy_time::Instant::now().as_millis();
    STORAGE.lock(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(storage) = guard.as_mut() else {
            return;
        };
        storage
            .state
            .push_tx_frame(&mut storage.frames, frame, now_ms);
        storage.was_recording = true;
    });
}

pub fn next_playback_frame(now_ms: u64) -> Option<intercom_media::PcmFrame> {
    STORAGE.lock(|cell| {
        let mut guard = cell.borrow_mut();
        let storage = guard.as_mut()?;
        let Storage {
            state,
            frames,
            was_recording,
        } = storage;
        let frame = state.poll_playback_frame(frames, now_ms);
        if !state.is_recording() && *was_recording {
            *was_recording = false;
            log::info!(
                "Bench talk loopback: looping {} recorded frames ({} ms)",
                state.recorded_frames(),
                state.recorded_frames() * 20
            );
        }
        frame
    })
}
