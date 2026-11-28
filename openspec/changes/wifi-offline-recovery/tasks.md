# Tasks

## 1. Bounded Wireless Connect and Scan Wrapper (`intercom-adapter-matter`)

- [x] 1.1 [RED] Write failing unit tests in `crates/intercom-adapter-matter/tests/timed_net_ctl_tests.rs` covering:
  - **CASE:** times out and returns network control error when inner connect hangs
    - **UNIT:** `TimedNetCtl::connect`
    - **GIVEN:** an inner `NetCtl` implementation whose `connect` future never resolves and a 20 ms connect timeout
    - **WHEN:** `TimedNetCtl::connect` is awaited with Wi-Fi credentials
    - **THEN:**
      - returns `Err(NetCtlError::Other(_))` after the timeout elapses
      - drops the pending inner `connect` future
  - **CASE:** passes through inner connect success before timeout
    - **UNIT:** `TimedNetCtl::connect`
    - **GIVEN:** an inner `NetCtl` implementation that resolves `Ok(())` immediately and a 20 ms connect timeout
    - **WHEN:** `TimedNetCtl::connect` is awaited with Wi-Fi credentials
    - **THEN:**
      - returns `Ok(())`
  - **CASE:** times out when inner scan hangs
    - **UNIT:** `TimedNetCtl::scan`
    - **GIVEN:** an inner `NetCtl` implementation whose `scan` future never resolves and a 20 ms scan timeout
    - **WHEN:** `TimedNetCtl::scan` is awaited
    - **THEN:**
      - returns `Err(NetCtlError::Other(_))` after the timeout elapses
  Verify failure with: `mise exec -- cargo test -p intercom-adapter-matter --test timed_net_ctl_tests --target x86_64-apple-darwin`
- [x] 1.2 [GREEN] Implement `TimedNetCtl<T>` in `crates/intercom-adapter-matter/src/timed_net_ctl.rs` (implementing `NetCtl`, `NetCtlStatus`, `WirelessDiag`, `NetChangeNotif`, and `WifiDiag`) and export it from `crates/intercom-adapter-matter/src/lib.rs`; verify tests pass with: `mise exec -- cargo test -p intercom-adapter-matter --test timed_net_ctl_tests --target x86_64-apple-darwin`
- [x] 1.3 [RED] Write a failing host async integration test in `crates/intercom-adapter-matter/tests/timed_net_ctl_tests.rs` covering:
  - **CASE:** releases shared mutex on connect timeout so subsequent retry succeeds
    - **UNIT:** `TimedNetCtl` with `embassy_executor::Executor`
    - **GIVEN:** a scripted `MockNetCtl` sharing an `IfMutex` between `connect` and `wait_changed`, where attempt 1 holds the mutex and hangs forever while attempt 2 succeeds
    - **WHEN:** attempt 1 times out via `TimedNetCtl::connect` and `wait_changed` + attempt 2 are polled
    - **THEN:**
      - attempt 1 returns `Err(NetCtlError::Other(_))` and releases the `IfMutex`
      - `wait_changed` acquires the `IfMutex` without deadlocking
      - attempt 2 returns `Ok(())`
  Verify failure with: `mise exec -- cargo test -p intercom-adapter-matter --test timed_net_ctl_tests --target x86_64-apple-darwin`
- [x] 1.4 [GREEN] Ensure `TimedNetCtl` delegation and timeout cancellation pass the host async integration test; verify with: `mise exec -- cargo test -p intercom-adapter-matter --test timed_net_ctl_tests --target x86_64-apple-darwin`

## 2. Commissioned Offline Recovery Watchdog (`intercom-firmware`)

- [x] 2.1 [RED] Write failing unit tests in `crates/intercom-firmware/src/offline_watchdog.rs` covering:
  - **CASE:** never triggers reboot when uncommissioned
    - **UNIT:** `OfflineWatchdog::step`
    - **GIVEN:** `OfflineWatchdog` with `timeout_secs = 300` and `is_commissioned = false`
    - **WHEN:** `step` is called repeatedly with `is_online = false` beyond 300 seconds total
    - **THEN:**
      - returns `WatchdogAction::Continue` on every tick
  - **CASE:** triggers reboot once commissioned offline duration reaches threshold
    - **UNIT:** `OfflineWatchdog::step`
    - **GIVEN:** `OfflineWatchdog` with `timeout_secs = 300` and `is_commissioned = true`
    - **WHEN:** `step` is called with `is_online = false` until elapsed reaches 300 seconds
    - **THEN:**
      - returns `WatchdogAction::Continue` before 300 seconds
      - returns `WatchdogAction::Reboot` at 300 seconds
  - **CASE:** resets offline timer when connectivity returns before threshold
    - **UNIT:** `OfflineWatchdog::step`
    - **GIVEN:** `OfflineWatchdog` with `timeout_secs = 300`, `is_commissioned = true`, and 250 seconds of accumulated offline time
    - **WHEN:** `step` is called once with `is_online = true`, followed by 250 seconds with `is_online = false`
    - **THEN:**
      - returns `WatchdogAction::Continue` (timer reset when `is_online = true`, so 250 seconds < 300 seconds)
  Verify failure with: `mise exec -- cargo test -p intercom-firmware --lib offline_watchdog --target x86_64-apple-darwin`
- [x] 2.2 [GREEN] Implement `OfflineWatchdog` and `WatchdogAction` in `crates/intercom-firmware/src/offline_watchdog.rs` and export it from `crates/intercom-firmware/src/lib.rs`; verify tests pass with: `mise exec -- cargo test -p intercom-firmware --lib offline_watchdog --target x86_64-apple-darwin`

## 3. Firmware Wiring & Radio `tx_queue_size` Headroom (`intercom-firmware`)

- [x] 3.1 [RED] Write a failing unit test in `crates/intercom-firmware/src/config.rs` covering:
  - **CASE:** defines Wi-Fi TX queue headroom and offline recovery timeout constants
    - **UNIT:** `config::WIFI_TX_QUEUE_SIZE`, `config::OFFLINE_RECOVERY_TIMEOUT_SECS`
    - **GIVEN:** firmware configuration constants
    - **WHEN:** constants are evaluated
    - **THEN:**
      - `WIFI_TX_QUEUE_SIZE >= 16`
      - `OFFLINE_RECOVERY_TIMEOUT_SECS == 300`
  Verify failure with: `mise exec -- cargo test -p intercom-firmware --lib wifi_recovery_config --target x86_64-apple-darwin`
- [x] 3.2 [GREEN] Define `WIFI_TX_QUEUE_SIZE = 16` and `OFFLINE_RECOVERY_TIMEOUT_SECS = 300` in `crates/intercom-firmware/src/config.rs`, configure `.with_tx_queue_size(config::WIFI_TX_QUEUE_SIZE)` in `init_esp_network`, wrap `EspWifiController` in `TimedNetCtl` in `run_esp_preexisting_stack` (`crates/intercom-firmware/src/platform/mod.rs`), and run the `OfflineWatchdog` loop in `crates/intercom-firmware/src/main.rs`; verify host tests pass with: `mise exec -- cargo test -p intercom-firmware --lib --target x86_64-apple-darwin`

## 4. Target Build & Full Host Verification

- [x] 4.1 Verify full host test suite and ESP32-C6 release firmware compilation pass cleanly with: `mise exec -- cargo test -p intercom-core -p intercom-adapter-matter -p intercom-adapter-http -p intercom-firmware --lib --target x86_64-apple-darwin && mise exec -- cargo build -p intercom-firmware --release`
