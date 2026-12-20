# Xarxa (`embassy-net`) Migration & Matter Transport Liveness Design

## 1. Overview & Root Cause Context

Live investigation of Intercom v1 (`98:A3:16:A6:78:44`, `192.168.0.150`, firmware `v1.4.0` / `7d26a85`) uncovered a multi-layer deadlock that froze both Matter (UDP `5540`) and `BuiltinMdns` (UDP `5353`, `98a316a678440000.local`) for over 6 days while Wi-Fi, HTTP (`8080`), GPIO ring/unlock, `timg0_wdt`, `net_stall`, and `OfflineWatchdog` remained healthy with a solid `Operational` LED:

1. **Stale Neighbor Suppression (`edf-matter::ipv6_compat::NeighborLearningDriver`)**: `smoltcp` flushes its entire neighbor cache on every `update_ip_addrs` call (e.g., DHCPv4 lease renewal or link flap) and evicts entries beyond 8 peers or 60s TTL. Meanwhile, `NeighborLearningDriver::learned` had no TTL and never cleared on `LinkState::Down`, permanently suppressing synthetic Neighbor Solicitation re-injection once a peer was seen at boot.
2. **Infinite Head-of-Line UDP TX Block (`smoltcp 0.13.1` + `EnetSocket`)**: In `smoltcp`, `udp::Socket::dispatch` (`PacketBuffer::dequeue_with`) never drops a datagram returning `Err(DispatchError::NeighborPending)`. Once 4 subscription/MRP packets queued behind an unresolvable IPv6 peer on Matter port `5540`, `rs-matter-transport`'s `process_tx` suspended forever inside `UdpSocket::send_to().await` while holding `matter.transport().tx_buffer()`.
3. **Cascade Deadlock into `BuiltinMdns` & RX**: The next mDNS query caused `BuiltinMdns::respond` to acquire `matter.transport().rx_buffer()` and block indefinitely awaiting `tx_buffer()` in `respond_one`, locking both singleton transport buffers forever.
4. **Watchdog Blind Spot (`edf-diag` & `OfflineWatchdog`)**: Existing recovery checks only verified IPv4 link/config and an independent IPv4 UDP DNS probe, leaving Matter/mDNS transport deadlocks undetected.

This specification migrates the shared foundation and all three firmware targets—**`embedded-device-foundation`**, **`intercom-matter` v1 (`main`)**, **`intercom-matter` v2 (`v2`)**, and **`hvac-bridge`**—to upstream **`rs-matter-embassy` `a2dd866` (`xarxa`-backed `embassy-net`)**, while adding defense-in-depth protections in EDF without patching upstream `rs-matter` or `rs-matter-embassy`.

---

## 2. Goals & Non-Goals

### Goals
- Eliminate `smoltcp` per-socket UDP head-of-line `NeighborPending` deadlocks by migrating all 4 workspaces to `xarxa`-backed `embassy-net` (`rs-matter-embassy` `a2dd866`).
- Keep `rs-matter` and `rs-matter-embassy` 100% unpatched upstream.
- Keep `embedded-device-foundation` free of `picoserve` and chip-specific policy.
- Refresh `NeighborLearningDriver` entries after a short cooldown and clear on `LinkState::Down`.
- Enforce bounded UDP `send_to` timeouts via a `TimedNetStack` decorator in `edf-matter`.
- Detect any future Matter singleton buffer deadlock (`rx_buffer` / `tx_buffer`) in `edf-diag`, persist a `"matter_stall"` diagnostic failure record, and trigger `software_reset()` (paused during OTA `SystemState::Updating`).
- Recover live Intercom v1 (`192.168.0.150:8080`) via OTA once all 4 targets pass host tests and `--release` builds.

### Non-Goals
- Forking or modifying upstream `rs-matter` or `rs-matter-embassy`.
- Replacing `picoserve` with a different HTTP/WebSocket framework on Intercom v1 or v2.
- Pushing OTA updates to live HVAC Bridge or Intercom v2 hardware during the initial v1 recovery step.

---

## 3. Dependency Graph & Upstream Alignment

All four workspaces (`embedded-device-foundation`, `intercom-matter` `main`, `intercom-matter` `v2`, `hvac-bridge`) align on:

- `rs-matter-embassy`: `git = "https://github.com/sysgrok/rs-matter-embassy"`, `rev = "a2dd866d0497427d7111fbfc89cd4a1812c6f7d8"`.
- `embassy-net`: `version = "0.9.1"`, `default-features = false`, with feature names updated from `proto-ipv4` / `proto-ipv6` to `ipv4` / `ipv6` (plus `udp`, `tcp`, `multicast`, `dhcpv4`, `dhcpv4-hostname`, `medium-ethernet` as needed per crate).
- `embassy-net-driver`: `version = "0.2"` in `edf-matter` so `Ipv6CompatDriver` continues wrapping `esp_radio::wifi::Interface` and composes into `rs_matter_embassy::enet::EnetLegacyDriver`.
- Deterministic pinned git `rev` hashes in `[patch.crates-io]` for:
  - `https://github.com/embassy-rs/embassy` (`embassy-net`, `embassy-net-driver-channel`, `embassy-time`, `embassy-time-driver`, `embassy-time-queue-utils`, `embassy-executor`, `embassy-embedded-hal`).
  - `https://github.com/embassy-rs/xarxa` (`xarxa-driver`, `rev = "b13f21360587d4e021c9798a49e7a0d36468f693"`).
  - `https://github.com/esp-rs/esp-hal` (`esp-hal` family crates if required by `rs-matter-embassy` `a2dd866` trait resolution; kept compatible with `esp-storage` and `v2`'s `esp-hal-smartled`).
- `picoserve` (Intercom v1 & v2 only): `version = "=0.20.1"`, `default-features = false`, **removing** the `embassy` feature (`features = ["alloc", "log"]` on v1; `features = ["alloc", "log", "ws"]` on v2) so `picoserve` does not pull in `smoltcp`-API `embassy-net`.

---

## 4. Shared Foundation (`embedded-device-foundation`)

### 4.1 `edf-matter::ipv6_compat::NeighborLearningDriver`
- **Driver Trait**: Implements `embassy_net_driver::Driver` (`0.2`), allowing `EnetLegacyDriver::new(wrap_ipv6_compat(esp_radio::wifi::Interface::station()))` to bridge directly into `xarxa`.
- **Link-Down Reset**: In `NeighborLearningDriver::link_state`, whenever the inner driver reports `LinkState::Down`, clear both `self.pending` and all slots in `self.learned`.
- **Per-Peer Cooldown TTL**:
  - Replace permanent `(ipv6, mac)` suppression with `(ipv6, mac, last_learned_at: Instant)` using `embassy_time::Instant` (and an injectable/monotonic clock helper for deterministic host unit tests).
  - Define `pub const DEFAULT_NEIGHBOR_RELEARN_INTERVAL: Duration = Duration::from_secs(15);`.
  - When a unicast IPv6 Ethernet frame arrives:
    - If `(src_ipv6, src_mac)` is not in `learned`, or its `mac` changed, or `now.saturating_duration_since(last_learned_at) >= relearn_interval`, queue a synthetic Neighbor Solicitation in `pending` and update `last_learned_at = now`.
    - Otherwise, suppress duplicate injection within the 15s window.

### 4.2 `edf-matter::TimedNetStack`
- New module `crates/edf-matter/src/timed_net_stack.rs` exported as `edf_matter::{TimedNetStack, DEFAULT_UDP_SEND_TIMEOUT}`.
- `pub const DEFAULT_UDP_SEND_TIMEOUT: Duration = Duration::from_secs(2);`
- Wraps any `S: rs_matter::transport::network::NetStack` (or `rs_matter_stack::net::NetStack`):
  - Delegates `bind(...)` and `tcp()` (behind `#[cfg(feature = "tcp")]` or generic passthrough matching `NetStack`) to the inner stack.
  - Wraps the bound UDP socket's `NetworkSend::send_to` in `embassy_time::with_timeout(self.send_timeout, inner.send_to(data, addr)).await`.
  - On timeout, logs `warn!("Matter UDP send_to timed out after {} ms; dropping datagram", ...)` and returns `Err(ErrorCode::NetIoError.into())`. Both `rs-matter-transport`'s `netw_send` and `BuiltinMdns` log and drop `Err` returns without terminating the Matter event loop.

### 4.3 `edf-matter::readiness::ClusterReadinessBarrier`
- Add a helper method (or standalone helper function `edf_matter::is_matter_transport_free(matter: &rs_matter::Matter<'_>) -> bool`):
  ```rust
  pub fn is_matter_transport_free(matter: &rs_matter::Matter<'_>) -> bool {
      use rs_matter::utils::storage::pooled::Buffers;
      let rx_free = matter.transport().rx_buffer().get_immediate().is_some();
      let tx_free = matter.transport().tx_buffer().get_immediate().is_some();
      rx_free && tx_free
  }
  ```
  *(Note: `ExternalPacketBuffer` is dropped immediately before returning, clearing `buf` and releasing the `IfMultiMutexGuard` within the same microsecond.)*

### 4.4 `edf-diag` (`Iface` Migration + `matter_stall` Watchdog + OTA Guard)
- **Trait Extensions (`crates/edf-diag/src/lib.rs`)**:
  Extend `DiagContext` with two defaulted methods so existing host mocks remain simple while firmware targets opt in:
  ```rust
  pub trait DiagContext {
      fn free_heap_bytes(&self) -> usize;
      fn log_tail(&self, out: &mut [u8]) -> usize;
      /// Returns true while an OTA update (`SystemState::Updating`) is active; pauses stall reboots.
      fn is_updating(&self) -> bool { false }
      /// Returns false if a paired Matter transport's singleton RX or TX buffer is currently wedged.
      fn is_matter_healthy(&self) -> bool { true }
  }
  ```
- **`xarxa` `Iface` Migration (`crates/edf-diag/src/target.rs`)**:
  - Change `run_diag_monitor` parameter from `stack: Stack<'static>` to `iface: Iface<'static>`.
  - Read `link_up = iface.is_link_up()`, extract active IPv4 address / gateway / DNS server from `iface`, and construct `UdpSocket::new(iface.stack())` in `probe_udp_dns` (binding ephemeral local `ListenSocketAddr::UNSPECIFIED` and sending DNS query to `(target, 53)` with 3s timeout).
- **`matter_stall` Detection & OTA Pause**:
  - Constants: `FEED_INTERVAL_SECS = 5`, `MATTER_STALL_THRESHOLD_TICKS: u32 = 24` (`24 * 5s = 120s`).
  - On each 5s tick:
    - If `ctx.is_updating()` is `true`: reset `stall_count = 0` and `matter_stall_ticks = 0`, skip `probe_udp_dns` and `matter_stall` evaluation.
    - Otherwise, evaluate `ctx.is_matter_healthy()`:
      - If `true`: `matter_stall_ticks = 0`.
      - If `false`: `matter_stall_ticks += 1`. At `MATTER_STALL_THRESHOLD_TICKS` (120s of continuous buffer lock across all 24 samples), format failure summary with kind `"matter_stall"` (including `uptime_sec`, `free_heap`, `link_up`, `ipv4`, and `log_tail`), persist via `store.persist(summary)`, and call `esp_hal::system::software_reset()`.

---

## 5. Consumer Migrations

### 5.1 Shared `StaticPool` & `create_enet_stack` Wiring (v1, v2, HVAC)
- **Pool Sizing**:
  - **ESP32-C6 (`intercom-matter` v1, `hvac-bridge`, `intercom-matter` v2 C6 profile)**: `StaticPool<1514, 16>` (~24 KiB). On `v2` C6, allocate the pool backing on heap (`Box::leak`) so static `.bss` does not shrink `.stack` below the `48,240`-byte Opus Silk minimum enforced by `v2`'s memory budget test.
  - **ESP32-S3 (`intercom-matter` v2 S3 profile)**: `StaticPool<1514, 32>` (~48 KiB) to accommodate concurrent Matter UDP, Matter-over-TCP, HTTP/WebSocket audio, and WebRTC ICE/RTP/SRTP traffic.
- **Initialization**:
  - Wrap `esp_radio::wifi::Interface::station()` with `edf_matter::ipv6_compat::wrap_ipv6_compat(...)`, then `EnetLegacyDriver::new(...)` stored in a `StaticCell`.
  - Call `rs_matter_embassy::enet::create_enet_stack(driver, pool, storage, seed)` to obtain `(iface, runner)`.
  - Configure DHCPv4 with Option 12 hostname via `iface.set_dhcpv4(Some(dhcp_config_with_hostname(hostname)))`.
  - Pass `TimedNetStack::new(EnetStack::new(iface))` (or `EnetStack::new_with_tcp(...)` on `v2`) into `PreexistingWireless::new(...)`.
  - Update `OfflineWatchdog` online predicate from `stack.is_link_up() && stack.config_v4().is_some()` to `iface.is_link_up() && iface_has_ipv4(&iface)`.
  - Wire `IntercomDiagContext` / `HvacDiagContext` to report `is_updating()` from `STATE_WATCH.try_get() == Some(SystemState::Updating)` and `is_matter_healthy()` from `!readiness.is_paired() || readiness.is_transport_healthy()`.

### 5.2 HTTP Servers
- **`hvac-bridge` (`crates/hvac-adapter-http`)**:
  - Replace `Option<Stack<'static>>` with `Option<Iface<'static>>`.
  - Bind a `TcpListener::new(iface.stack())` on `self.config.port`; accept incoming `TcpSocket` connections (`listener.accept(...)`), apply socket timeout, and stream responses as before.
- **`intercom-matter` v1 & v2 (`crates/intercom-adapter-http`)**:
  - Add an internal `picoserve_runtime.rs` module (~45 lines, `#![forbid(unsafe_code)]` / zero unsafe):
    - `pub struct XarxaEmbassyRuntime;`
    - `pub struct XarxaEmbassyTimer;` implementing `picoserve::Timer<XarxaEmbassyRuntime>` via `embassy_time::{with_timeout, Duration, Timer}`.
    - `XarxaTcpSocketWrapper` implementing `picoserve::io::Socket<XarxaEmbassyRuntime>` over `xarxa`'s `embassy_net::tcp::TcpSocket` (`socket.split()` → `(TcpReader, TcpWriter)` forwarding `embedded_io_async::{Read, Write}`, preserving full-duplex WebSocket streaming in `v2`'s `ws_audio.rs`), plus migrating `SocketStream<S: OtaStream>` to `picoserve::io::Socket<XarxaEmbassyRuntime>` for host unit tests.
  - Replace `picoserve::Server::new(...)` with `picoserve::Server::custom(&router, XarxaEmbassyTimer, &picoserve_config, &mut http_buffer)`.
  - Replace `TcpSocket::new(stack, &mut rx, &mut tx)` + `socket.accept(port)` with `TcpListener::new(iface.stack())` + accepting a `TcpSocket` per sequential connection.

### 5.3 WebRTC Adapter (`intercom-matter` v2 — `crates/intercom-adapter-webrtc`)
- Replace `Stack<'static>` with `Iface<'static>` (or `embassy_net::Stack<'static>` from `iface.stack()`).
- Replace `UdpSocket::new(stack, &mut rx_meta, &mut rx_buf, &mut tx_meta, &mut tx_buf)` with `UdpSocket::new(stack)` + `socket.bind(local_listen_addr, ListenSocketAddr::UNSPECIFIED)` and update `IpEndpoint` / `SocketAddr` conversions to `xarxa`'s `embassy_net::wire` types.

---

## 6. Testing & Rollout Verification

1. **Unit & Integration Tests (Host `x86_64-apple-darwin`)**:
   - `edf-matter`:
     - `NeighborLearningDriver` re-injects synthetic NS after 15s TTL expiry, suppresses within <15s, re-injects immediately if peer MAC changes, and clears learned table on `LinkState::Down`.
     - `TimedNetStack` returns `Ok(())` when `send_to` completes before timeout and returns `Err(NetIoError)` when an underlying `NetworkSend::send_to` future hangs past timeout.
   - `edf-diag`:
     - Pure state/stall tests verifying `matter_stall` triggers after 24 consecutive unhealthy ticks, resets on a healthy tick, and both `net_stall` and `matter_stall` pause while `is_updating() == true`.
   - Consumer host test suites:
     - `embedded-device-foundation`: `cargo test` across all host-testable crates.
     - `intercom-matter` v1 (`main`): `intercom-core`, `intercom-adapter-http`, `intercom-pairing-tool`, `intercom-firmware --lib`, `partitioned_kv_tests`.
     - `intercom-matter` v2 (`v2`): full host test suite (`intercom-core`, `intercom-media`, `intercom-adapter-webrtc`, `intercom-adapter-http`, `intercom-firmware --lib` including C6 stack budget assertions).
     - `hvac-bridge`: full host test suite (`hvac-core`, `hvac-adapter-cn105`, `hvac-adapter-http`, `hvac-pairing-tool`, `hvac-firmware --lib`).

2. **Target Firmware `--release` Builds**:
   - `intercom-matter` v1 (`riscv32imac-unknown-none-elf`, ESP32-C6 `--release`).
   - `intercom-matter` v2 (ESP32-S3 `--release` and ESP32-C6 check/build).
   - `hvac-bridge` (`riscv32imac-unknown-none-elf`, ESP32-C6 `--release`).

3. **Live Intercom v1 OTA Recovery**:
   - Push v1 `--release` image directly to `192.168.0.150:8080` via `python3 scripts/ota.py --target 192.168.0.150 target/riscv32imac-unknown-none-elf/release/intercom-bridge`.
   - Verify post-OTA boot confirms slot valid (`slot_valid: true`), `http://98a316a678440000.local:8080/api/status` resolves over mDNS and returns HTTP 200, and all 5 Home Assistant entities (`lock.smart_intercom`, `binary_sensor.smart_intercom_occupancy_2`, etc.) transition from `unavailable` back to operational state.
