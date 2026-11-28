# Design

## Context

See [proposal.md](proposal.md) for the incident motivation. Key constraints:
- `rs-matter` and `rs-matter-embassy` are upstream dependencies and MUST NOT be modified.
- `edf-diag` is strictly a diagnostic and failure-persistence library; recovery policy belongs in the firmware composition root (`intercom-firmware`) and Matter adapter (`intercom-adapter-matter`).
- `PreexistingWireless::new(net_stack, netif, net_ctl, mdns, gatt)` in `rs-matter-embassy` is generic over `net_ctl`, allowing `intercom-adapter-matter` to wrap `EspWifiController` without upstream changes.

## Goals / Non-Goals

**Goals:**
- Prevent `esp_radio::wifi::WifiController::connect_async()` from deadlocking `EspWifiController`'s `IfMutex` when an `EVENT_CHANNEL` event is missed.
- Provide `tx_queue_size` headroom in `ControllerConfig` so transient disconnects do not exhaust `WIFI_TX_INFLIGHT` and freeze both RX and TX.
- Guarantee automatic reboot recovery in `intercom-firmware` when a commissioned device stays offline (`!link_up || config_v4().is_none()`) across prolonged Wi-Fi outages or failed post-reset reconnects.
- Validate the full async recovery loop (`WirelessMgr` + `TimedNetCtl` + `OfflineWatchdog`) via automated host integration tests under `embassy_executor::Executor`.

**Non-Goals:**
- Modifying `rs-matter`, `rs-matter-embassy`, `esp-radio`, or `edf-diag`.
- Triggering reboots while uncommissioned (BLE commissioning must remain uninterrupted).

## Decisions

1. **Wrap `EspWifiController` in `TimedNetCtl<T>` decorator inside `intercom-adapter-matter`:**
   - *Rationale:* `PreexistingWireless::new` accepts any `net_ctl` implementing `NetCtl + NetCtlStatus + WirelessDiag + NetChangeNotif + WifiDiag`. Wrapping `connect()` (default 30s timeout) and `scan()` (default 20s timeout) with `embassy_time::with_timeout` drops the stalled future on timeout, which drops the `IfMutexGuard` and unblocks `wait_changed()` and `WirelessMgr` retries.
   - *Contract:*

```mermaid
classDiagram
    class TimedNetCtl~T~ {
        -T inner
        -Duration connect_timeout = 30s
        -Duration scan_timeout = 20s
        +new(inner: T) TimedNetCtl~T~
        +with_timeouts(inner: T, connect_timeout: Duration, scan_timeout: Duration) TimedNetCtl~T~
        +connect(creds) Result~(), NetCtlError~
        +scan(network, cb) Result~(), NetCtlError~
    }
    TimedNetCtl~T~ o-- NetCtl : wraps connect/scan
    TimedNetCtl~T~ ..|> NetCtlStatus : delegates
    TimedNetCtl~T~ ..|> NetChangeNotif : delegates
    TimedNetCtl~T~ ..|> WirelessDiag : delegates
    TimedNetCtl~T~ ..|> WifiDiag : delegates
```

| Operation | Timeout | On Expiry | Other Methods |
|-----------|---------|-----------|---------------|
| `connect(creds)` | `30s` | Drops future (releases `IfMutex`), returns `NetCtlError::Other(ErrorCode::Failure.into())` | `net_type`, `connect_max_time_seconds`, `scan_max_time_seconds`, `supported_wifi_bands`, `supported_thread_features`, `thread_version`, `set_enabled` forwarded to `inner` |
| `scan(network, cb)` | `20s` | Drops future, returns `NetCtlError::Other(ErrorCode::Failure.into())` | `NetCtlStatus`, `NetChangeNotif`, `WirelessDiag`, `WifiDiag` forwarded to `inner` |

   - *Alternative considered:* Patching `EspWifiController::connect()` in `rs-matter-embassy` — rejected to keep upstream `rs-matter-*` untouched.

2. **Place `OfflineWatchdog` policy in `intercom-firmware` (pure state tracker + async runner):**
   - *Rationale:* Keeps `edf-diag` purely diagnostic. A pure, host-testable `OfflineWatchdog` tracker is driven by a lightweight async loop in `intercom-firmware` checking `stack.is_link_up() && stack.config_v4().is_some()` every 5s.
   - *Contract (`crates/intercom-firmware/src/offline_watchdog.rs`):*

```mermaid
classDiagram
    class WatchdogAction {
        <<enumeration>>
        Continue
        Reboot
    }
    class OfflineWatchdog {
        -u64 timeout_ms
        -u64 offline_ms = 0
        +new(timeout_ms: u64) OfflineWatchdog
        +step(is_commissioned: bool, is_online: bool, elapsed_ms: u64) WatchdogAction
    }
    OfflineWatchdog --> WatchdogAction : returns
```

| Condition | State Transition | Return Value |
|-----------|-----------------|--------------|
| `!is_commissioned` or `is_online` | `offline_ms = 0` | `WatchdogAction::Continue` |
| `is_commissioned && !is_online` (`offline_ms < timeout_ms`) | `offline_ms = offline_ms.saturating_add(elapsed_ms)` | `WatchdogAction::Continue` |
| `is_commissioned && !is_online` (`offline_ms >= timeout_ms`) | `offline_ms` saturated at/above `timeout_ms` | `WatchdogAction::Reboot` |

   - *Alternative considered:* Adding `!link_up` reset logic into `edf-diag::run_diag_monitor` — rejected because `edf-diag` is a diagnostic library, not a recovery policy owner.

3. **Configuration constants (`crates/intercom-firmware/src/config.rs`) & radio `tx_queue_size` headroom:**
   - *Contract:*

| Constant | Type | Default | Constraint / Usage |
|----------|------|---------|--------------------|
| `WIFI_TX_QUEUE_SIZE` | `usize` | `16` | Passed to `ControllerConfig::default().with_tx_queue_size(...)` in `init_esp_network`; must be `>= 16` |
| `OFFLINE_RECOVERY_TIMEOUT_SECS` | `u64` | `300` | Threshold for `OfflineWatchdog` (`300s` / 5 minutes) |

   - *Rationale:* `esp-radio` defaults `tx_queue_size` to `3`. Raising it to `16` in `init_esp_network` costs minimal RAM while preventing 3 transient disconnects from permanently wedging `can_send()`.

## Risks / Trade-offs

- [Cancelling `connect_async()` leaves `esp_wifi` in `Connecting` state] → `EspWifiController::connect()` already checks `if ctl.is_connected() { ctl.disconnect_async().await; }` before reconnecting; if `esp_wifi` remains stuck, `OfflineWatchdog` forces a clean `software_reset()` after 5 minutes.
- [5-minute offline reboot during a longer router outage] → Rebooting every 5 minutes while offline is harmless (relays are forced low before reset) and ensures immediate recovery once the router returns.
