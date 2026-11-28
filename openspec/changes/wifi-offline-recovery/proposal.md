# Proposal

## Why

A production ESP32-C6 Intercom Bridge experienced a silent network stall (`net_stall` in `/api/last-failure` with `link=true`, `ip=192.168.0.150`, `heap=156880`) followed by a `software_reset()`, after which the board remained stuck in a non-operational blinking-LED state (`!link_up`) until manually restarted. Because `edf-diag` is strictly diagnostic and only resets on `net_stall` (when `link_up == true`), WDT freeze, or panic, a board that fails to re-associate with Wi-Fi or whose `esp-radio` `connect_async()` hangs holding `EspWifiController`'s `IfMutex` stays offline indefinitely.

## What Changes

- **Increase `esp-radio` Wi-Fi `tx_queue_size` headroom** in `intercom-firmware` (`ControllerConfig`) from the default `3` to `16` to reduce susceptibility to `WIFI_TX_INFLIGHT` counter exhaustion on transient disconnects.
- **Add a bounded timeout wrapper (`TimedNetCtl`)** in `intercom-adapter-matter` around `NetCtl::connect` and `NetCtl::scan` (wrapping `EspWifiController`) so a missed `EVENT_CHANNEL` event in `esp-radio` cannot wedge `WirelessMgr` or `IfMutex` indefinitely.
- **Add a commissioned offline watchdog** in `intercom-firmware` (composition root, keeping `edf-diag` purely diagnostic) that reboots the device via `SystemResetDriver::reboot()` if `is_commissioned == true` and the device remains without an operational IPv4 link (`!stack.is_link_up() || stack.config_v4().is_none()`) beyond a bounded grace period.
- **Add automated host integration tests** in `intercom-adapter-matter` and `intercom-firmware` exercising `TimedNetCtl` with `rs-matter`'s `WirelessMgr` and `OfflineWatchdog` under simulated hangs, transient drops, and prolonged Wi-Fi outages.

## Capabilities

### New Capabilities
- `wifi-offline-recovery`: Bounded Wi-Fi connect/scan timeouts, TX queue headroom configuration, and commissioned offline watchdog recovery in the firmware composition root without modifying `rs-matter-*` or `edf-diag`.

### Modified Capabilities
<!-- None: v1-firmware-network-stack is scoped to v1; this introduces a new durable recovery capability. -->

## Impact

- `crates/intercom-adapter-matter`: New `TimedNetCtl` wrapper implementing `NetCtl`, `NetCtlStatus`, `WirelessDiag`, `NetChangeNotif`, and `WifiDiag`, plus `embassy_executor` + `WirelessMgr` host integration tests.
- `crates/intercom-firmware`: Updated `init_esp_network` (`ControllerConfig::with_tx_queue_size(16)`), `run_esp_preexisting_stack` (wrapping `EspWifiController` in `TimedNetCtl`), and `OfflineWatchdog` task wired into `main.rs` alongside `diag_future` (without modifying `edf-diag`, `rs-matter`, or `rs-matter-embassy`).
