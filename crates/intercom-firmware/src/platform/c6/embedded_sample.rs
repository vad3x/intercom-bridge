//! Test audio for the DevKit, which has no codec.

/// Feed the embedded sample, or a recorded talk loopback, to the receive queue forever.
pub async fn run_embedded_sample(rx_audio: &'static intercom_media::RxAudioChannel) {
    #[cfg(feature = "bench-talk-loopback")]
    crate::platform::bench_loopback::init();

    let mut speech = intercom_media::Pcm16LeLoopingSource::new(
        include_bytes!("../../../assets/devkit_test_music.pcm"),
        0,
    )
    .expect("embedded DevKit speech sample must contain complete PCM samples");
    let mut schedule =
        intercom_media::AudioCaptureSchedule::new(embassy_time::Instant::now().as_millis());
    let mut drop_window = intercom_media::AudioFrameDropWindow::new();
    let mut simulated_dma_overruns = 0u64;
    let levels = intercom_media::compute_frame_levels_dbfs(&speech.next_frame());
    intercom_core::domain::diagnostics::update_rx_levels_dbfs(levels.rms_dbfs, levels.peak_dbfs);
    log::info!("Test audio input: embedded 16 kHz mono speech sample, continuous loop");
    loop {
        let now_ms = embassy_time::Instant::now().as_millis();
        embassy_time::Timer::after_millis(schedule.delay_until_next_ms(now_ms)).await;
        let batch = schedule.take_due_frames(embassy_time::Instant::now().as_millis());
        simulated_dma_overruns = simulated_dma_overruns.saturating_add(batch.overruns);

        for _ in 0..batch.frames {
            #[cfg(feature = "bench-talk-loopback")]
            let frame = crate::platform::bench_loopback::next_playback_frame(
                embassy_time::Instant::now().as_millis(),
            )
            .unwrap_or_else(|| speech.next_frame());
            #[cfg(not(feature = "bench-talk-loopback"))]
            let frame = speech.next_frame();

            let levels = intercom_media::compute_frame_levels_dbfs(&frame);
            intercom_core::domain::diagnostics::update_rx_levels_dbfs(
                levels.rms_dbfs,
                levels.peak_dbfs,
            );
            let queue_dropped = rx_audio.try_send(frame).is_err();
            if let Some(queue_drops) = drop_window.record(queue_dropped) {
                log::debug!(
                    "Test audio frames=50 simulated_overruns={} queue_drops={}",
                    simulated_dma_overruns,
                    queue_drops,
                );
                simulated_dma_overruns = 0;
            }
        }
    }
}
