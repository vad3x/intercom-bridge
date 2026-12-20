# Xarxa (`embassy-net`) Migration & Matter Transport Liveness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Migrate `embedded-device-foundation`, `intercom-matter` v1 (`main`), `hvac-bridge`, and `intercom-matter` v2 (`v2`) from `smoltcp`-backed `embassy-net 0.9.1` (`rs-matter-embassy` `0bf4ca5`) to `xarxa`-backed `embassy-net` (`rs-matter-embassy` `a2dd866`), add EDF defense-in-depth (`NeighborLearningDriver` TTL + link-down reset, `TimedNetStack` 2s UDP TX guard, and `edf-diag` 120s `matter_stall` watchdog paused during OTA), and recover live Intercom v1 (`192.168.0.150:8080`) via OTA.

**Architecture:** All four workspaces pin `rs-matter-embassy` `a2dd866d0497427d7111fbfc89cd4a1812c6f7d8` and patch `embassy-net` / `embassy-time*` / `embassy-executor` to the matching upstream `embassy-rs/embassy` revision (`6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db`, which runs on `xarxa` `b13f21360587d4e021c9798a49e7a0d36468f693` and `embassy-sync 0.8.0`) without modifying upstream `rs-matter` or `rs-matter-embassy`. `edf-matter::ipv6_compat::Ipv6CompatDriver` stays on `embassy-net-driver = "0.2"` (bridged into `xarxa` by `rs_matter_embassy::enet::EnetLegacyDriver`) with 15s TTL re-learning and `LinkState::Down` cache clearing; `edf-matter::TimedNetStack` enforces a 2s timeout on `NetworkSend::send_to`; `edf-diag` migrates to `embassy_net::iface::Iface`, pauses stall reboots during `SystemState::Updating`, and triggers `"matter_stall"` recovery if `matter.transport()` RX/TX buffers remain locked across 24 consecutive 5s ticks; Intercom v1 & v2 keep `picoserve 0.20.1` via a local `picoserve_runtime.rs` (`picoserve::Server::custom`) so EDF remains `picoserve`-free.

**Tech Stack:** Rust 1.99.1 (`mise exec -- cargo ...`), `no_std`, Embassy (`embassy-executor 0.10`, `embassy-time 0.5.1`, `embassy-sync 0.8.0`), `embassy-net` (`xarxa` `b13f2136`), `rs-matter 0.4.1`, `rs-matter-embassy` (`a2dd866d`), `esp-hal 1.2.2`, `esp-radio 1.0.0-beta.1`, `picoserve 0.20.1`.

## Global Constraints

- Run all Cargo commands via `mise exec -- cargo ...`.
- Keep `rs-matter` (`4e4105a`) and `rs-matter-embassy` (`a2dd866d0497427d7111fbfc89cd4a1812c6f7d8`) 100% unpatched upstream.
- Keep `embedded-device-foundation` free of `picoserve` and free of chip/platform `#[cfg]` flags outside `edf-diag`'s existing target gate and `edf-ota` / `edf-gpio` target gates.
- Pin exact git commit SHAs in `[patch.crates-io]` (`embassy` `rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db"`, `xarxa-driver` `rev = "b13f21360587d4e021c9798a49e7a0d36468f693"`, `rs-matter-embassy` `rev = "a2dd866d0497427d7111fbfc89cd4a1812c6f7d8"`).
- Update `embassy-net` features from `smoltcp` names (`proto-ipv4`, `proto-ipv6`, `dhcpv4-hostname`) to `xarxa` names (`ipv4`, `ipv6`, `hostname`, `tcp-listener`), and remove obsolete `enet-extra-sockets-4` from `rs-matter-embassy` features.
- `StaticPool` sizing: `StaticPool<1514, 16>` (~24 KiB) on ESP32-C6 (`v1`, `hvac-bridge`, and heap-allocated via `Box::leak` on `v2` C6 so `.stack >= 48_240` bytes); `StaticPool<1514, 32>` (~48 KiB) on ESP32-S3 (`v2` S3).
- Do NOT push OTA to any live HVAC Bridge or Intercom v2 device; after all 4 workspaces pass tests and `--release` builds, OTA-deploy only Intercom v1 (`192.168.0.150:8080`).

---

## File Structure

### 1. `embedded-device-foundation` (`/Users/vadim/personal/projects/embedded-device-foundation`)
- Modify: `Cargo.toml` — add `embassy-net-driver = "=0.2.0"`, `rs-matter-stack = { version = "=0.4.1", default-features = false }`, and `[patch.crates-io]` for `embassy` (`6a9377ef...`) + `xarxa-driver` (`b13f2136...`) + `rs-matter-stack`.
- Modify: `crates/edf-matter/Cargo.toml` — replace `embassy-net` dependency with `embassy-net-driver = { workspace = true }` and add `rs-matter-stack = { workspace = true }`.
- Modify: `crates/edf-matter/src/ipv6_compat.rs` — switch driver imports from `embassy_net::driver` to `embassy_net_driver`, clear `learned` + `pending` on `LinkState::Down`, and add 15s (`DEFAULT_NEIGHBOR_RELEARN_INTERVAL`) per-peer TTL re-learning with deterministic clock-injected unit tests.
- Create: `crates/edf-matter/src/timed_net_stack.rs` — `TimedNetStack<S>` + `DEFAULT_UDP_SEND_TIMEOUT` (2s) wrapping `rs_matter_stack::net::NetStack` / `NetworkSend::send_to` so UDP sends never block indefinitely.
- Create: `crates/edf-matter/tests/timed_net_stack_tests.rs` — host async unit tests for `TimedNetStack` normal passthrough and hanging-send timeout recovery.
- Modify: `crates/edf-matter/src/readiness.rs` — add `is_matter_transport_free(&rs_matter::Matter<'_>) -> bool` probing `rx_buffer().get_immediate()` and `tx_buffer().get_immediate()`.
- Modify: `crates/edf-matter/src/lib.rs` — export `timed_net_stack::{TimedNetStack, DEFAULT_UDP_SEND_TIMEOUT}` and `readiness::is_matter_transport_free`.
- Modify: `crates/edf-diag/Cargo.toml` — update `embassy-net` features from `["proto-ipv4", "udp"]` to `["ipv4", "dhcpv4", "udp"]`.
- Modify: `crates/edf-diag/src/lib.rs` — add defaulted `is_updating(&self) -> bool` and `is_matter_healthy(&self) -> bool` to `DiagContext`, plus pure `StallTracker` (`MATTER_STALL_THRESHOLD_TICKS = 24`, `NET_STALL_THRESHOLD_PROBES = 4`) with host unit tests for `matter_stall`, `net_stall`, and `is_updating()` OTA pause.
- Modify: `crates/edf-diag/src/target.rs` — migrate `run_diag_monitor` from `Stack<'static>` to `embassy_net::iface::Iface<'static>`, wire `StallTracker`, and persist `"matter_stall"` + `software_reset()` after 24 consecutive unhealthy 5s ticks.

### 2. `intercom-matter` v1 (`/Users/vadim/personal/projects/intercom-matter`, branch `main`)
- Modify: `Cargo.toml` — pin `[patch.crates-io]` for `embassy` (`6a9377ef...`), `xarxa-driver` (`b13f2136...`), and `rs-matter-stack = { path = "../rs-matter/rs-matter-stack" }`.
- Modify: `crates/intercom-adapter-matter/Cargo.toml` — bump `rs-matter-embassy` to `a2dd866d0497427d7111fbfc89cd4a1812c6f7d8`, drop `enet-extra-sockets-4`.
- Modify: `crates/intercom-adapter-matter/src/readiness.rs` — add `pub fn is_transport_healthy(&self) -> bool` calling `edf_matter::is_matter_transport_free` when paired and `matter` pointer is attached.
- Modify: `crates/intercom-adapter-http/Cargo.toml` — update `embassy-net` features to `["tcp", "tcp-listener", "ipv4", "medium-ethernet"]`; update `picoserve` features from `["embassy", "alloc", "log"]` to `["alloc", "log"]`.
- Create: `crates/intercom-adapter-http/src/picoserve_runtime.rs` — safe `XarxaEmbassyRuntime`, `XarxaEmbassyTimer`, and `XarxaTcpSocket` (`picoserve::Timer` + `picoserve::io::Socket` over `embassy_net::tcp::TcpSocket`).
- Modify: `crates/intercom-adapter-http/src/lib.rs` & `crates/intercom-adapter-http/src/server.rs` — migrate `HttpServer` from `Stack<'static>` to `Iface<'static>`, use `TcpListener` + `picoserve::Server::custom(..., XarxaEmbassyTimer, ...)`, and implement `picoserve::io::Socket<XarxaEmbassyRuntime>` on `SocketStream`.
- Modify: `crates/intercom-firmware/Cargo.toml` — update `embassy-net` features to `["ipv4", "dhcpv4", "hostname"]`; bump `rs-matter-embassy` to `a2dd866d0497427d7111fbfc89cd4a1812c6f7d8` (drop `enet-extra-sockets-4`).
- Modify: `crates/intercom-firmware/src/platform/mod.rs`, `crates/intercom-firmware/src/platform/c6/wireless.rs`, `crates/intercom-firmware/src/platform/c6/board.rs`, `crates/intercom-firmware/src/main.rs` — replace `StackResources` + `EnetMatterUdpBuffers` with `StaticPool<1514, 16>` + `EnetPool` + `EnetStackStorage` + `EnetLegacyDriver`, set hostname via `iface.stack().set_hostname(hostname)`, wrap `EnetStack` in `edf_matter::TimedNetStack::new(...)`, and implement `is_updating()` + `is_matter_healthy()` on `IntercomDiagContext`.

### 3. `hvac-bridge` (`/Users/vadim/personal/projects/hvac-bridge`, branch `main`)
- Modify: `Cargo.toml` — bump `rs-matter-embassy` to `a2dd866d0497427d7111fbfc89cd4a1812c6f7d8`, update `[patch.crates-io]` to include `rs-matter = { path = "../rs-matter/rs-matter" }`, `rs-matter-stack = { path = "../rs-matter/rs-matter-stack" }`, `embassy` (`6a9377ef...`), and `xarxa-driver` (`b13f2136...`).
- Modify: `crates/hvac-adapter-matter/Cargo.toml` & `crates/hvac-adapter-matter/src/readiness.rs` — drop `enet-extra-sockets-4`, add `is_transport_healthy(&self) -> bool`.
- Modify: `crates/hvac-adapter-http/Cargo.toml` & `crates/hvac-adapter-http/src/server.rs` — update `embassy-net` features to `["tcp", "tcp-listener", "ipv4", "medium-ethernet"]`, migrate `HttpServer` from `Stack<'static>` to `Iface<'static>` and `TcpListener::new(iface.stack())`.
- Modify: `crates/hvac-firmware/Cargo.toml`, `crates/hvac-firmware/src/platform/mod.rs`, `crates/hvac-firmware/src/platform/c6/wireless.rs`, `crates/hvac-firmware/src/platform/c6/board.rs`, `crates/hvac-firmware/src/main.rs` — migrate to `StaticPool<1514, 16>` + `EnetLegacyDriver` + `TimedNetStack` + `HvacDiagContext::{is_updating, is_matter_healthy}`.

### 4. `intercom-matter` v2 (dedicated git worktree on branch `v2`)
- Modify: `Cargo.toml`, `crates/intercom-adapter-matter/Cargo.toml`, `crates/intercom-adapter-matter/src/readiness.rs` — bump `rs-matter-embassy` to `a2dd866d...`, pin `embassy` + `xarxa-driver` patches, drop `enet-extra-sockets-4`, add `is_transport_healthy(&self)`.
- Modify: `crates/intercom-adapter-http/Cargo.toml`, `crates/intercom-adapter-http/src/lib.rs`, `crates/intercom-adapter-http/src/server.rs`, and create `crates/intercom-adapter-http/src/picoserve_runtime.rs` — drop `picoserve` `"embassy"` feature (`features = ["alloc", "log", "ws"]`), wire `XarxaEmbassyRuntime` + `TcpListener` (preserving concurrent WebSocket audio streaming in `ws_audio.rs`).
- Modify: `crates/intercom-adapter-webrtc/Cargo.toml`, `crates/intercom-adapter-webrtc/src/ice.rs`, `crates/intercom-adapter-webrtc/src/session.rs` — update `embassy-net` features to `["ipv4", "ipv6", "udp", "medium-ethernet"]`, migrate `UdpSocket::new(stack)` and `wire::{IpAddr, SocketAddr, ListenSocketAddr}`, and remove obsolete per-socket `PacketMetadata` / ring buffer fields from `WebRtcMediaResources`.
- Modify: `crates/intercom-firmware/Cargo.toml`, `crates/intercom-firmware/src/platform/mod.rs`, `crates/intercom-firmware/src/platform/c6/`, `crates/intercom-firmware/src/platform/s3/`, `crates/intercom-firmware/src/main.rs` — `StaticPool<1514, 16>` heap-allocated on C6 (preserving `.stack >= 48_240` bytes) and `StaticPool<1514, 32>` on S3, `EnetLegacyDriver` + `TimedNetStack::new(EnetStack::new_with_tcp(...))`, and `IntercomDiagContext::{is_updating, is_matter_healthy}`.

---

### Task 1: Foundation `xarxa` Patches, `NeighborLearningDriver` TTL/Reset, `TimedNetStack`, and Transport Liveness Helper (`edf-matter`)

**Files:**
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/ipv6_compat.rs`
- Create: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/timed_net_stack.rs`
- Create: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/tests/timed_net_stack_tests.rs`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/readiness.rs`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/lib.rs`

**Interfaces:**
- Produces:
  - `edf_matter::ipv6_compat::{Ipv6CompatDriver, Mldv1ConvertingDriver, NeighborLearningDriver, wrap_ipv6_compat, DEFAULT_NEIGHBOR_RELEARN_INTERVAL}` implementing `embassy_net_driver::Driver` (`0.2`).
  - `edf_matter::{TimedNetStack, DEFAULT_UDP_SEND_TIMEOUT}` wrapping any `S: rs_matter_stack::net::NetStack`.
  - `edf_matter::is_matter_transport_free(matter: &rs_matter::Matter<'_>) -> bool`.

- [ ] **Step 1: Update `embedded-device-foundation/Cargo.toml` and `crates/edf-matter/Cargo.toml` for `xarxa` & `embassy-net-driver 0.2`**

Update `/Users/vadim/personal/projects/embedded-device-foundation/Cargo.toml`:
```toml
[workspace]
members = ["crates/*"]
resolver = "2"

[workspace.package]
version = "0.1.0"
edition = "2021"
license = "MIT OR Apache-2.0"

[workspace.dependencies]
edf-core = { path = "crates/edf-core" }
critical-section = "=1.2.0"
log = "=0.4.34"
embassy-executor = "=0.10.0"
embassy-futures = "=0.1.2"
embassy-sync = { version = "=0.8.0", default-features = false }
embassy-time = { version = "=0.5.1", default-features = false }
embassy-net = { version = "=0.9.1", default-features = false }
embassy-net-driver = "=0.2.0"
embedded-io = "=0.7.1"
embedded-io-async = "=0.7.0"
embedded-storage = "=0.3.2"
embedded-storage-async = "=0.4.2"
esp-storage = "=0.10.0"
ed25519-dalek = { version = "=3.0.0", default-features = false, features = ["hazmat"] }
sha2 = { version = "=0.11.1", default-features = false }
crc32fast = { version = "=1.5.3", default-features = false }
portable-atomic = "=1.15.0"
static_cell = "=2.1.1"
futures = "=0.3.34"
flate2 = "=1.1.10"
serde = { version = "=1.0.229", default-features = false }
serde_json = "=1.0.154"
heapless = "=0.9.3"
serde-json-core = "=0.7.0"
picoserve = { version = "=0.20.1", default-features = false }
tinyrlibc = { version = "=0.5.1", default-features = false }
rs-matter = { version = "=0.4.1", default-features = false }
rs-matter-stack = { version = "=0.4.1", default-features = false }
esp-backtrace = "=0.20.0"
esp-hal = "=1.2.2"
esp-rtos = "=0.4.0"
esp-radio = "=1.0.0-beta.1"
esp-alloc = "=0.11.0"
esp-println = { version = "=0.18.0", default-features = false }
esp-bootloader-esp-idf = "=0.6.0"
esp-metadata-generated = "=0.5.3"
esp-wifi-sys-esp32c6 = "=0.3.0"

[patch.crates-io]
rs-matter = { path = "../rs-matter/rs-matter" }
rs-matter-stack = { path = "../rs-matter/rs-matter-stack" }
embassy-net = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-net-driver-channel = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-time = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-time-driver = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-time-queue-utils = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-executor = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-hal-internal = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
embassy-embedded-hal = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
xarxa-driver = { git = "https://github.com/embassy-rs/xarxa", rev = "b13f21360587d4e021c9798a49e7a0d36468f693" }

[profile.dev]
opt-level = "z"
incremental = false
debug = 1

[profile.release]
codegen-units = 1
opt-level = "s"
debug = 1
```

Update `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/Cargo.toml`:
```toml
[package]
name = "edf-matter"
version.workspace = true
edition.workspace = true
license.workspace = true
description = "Reusable Matter identity, persistence and connection policy"

[features]
default = []
tcp = ["rs-matter-stack/tcp"]

[dependencies]
edf-core = { workspace = true }
rs-matter = { workspace = true }
rs-matter-stack = { workspace = true }
portable-atomic = { workspace = true, features = ["critical-section"] }
embassy-futures = { workspace = true }
embassy-net-driver = { workspace = true }
embassy-time = { workspace = true, features = ["generic-queue-8"] }
log = { workspace = true }

[dev-dependencies]
critical-section = { workspace = true, features = ["std"] }
embassy-executor = { workspace = true, features = ["executor-thread"] }
embassy-time = { workspace = true, features = ["std", "generic-queue-8"] }
```

- [ ] **Step 2: Write failing tests for `NeighborLearningDriver` TTL expiry + link-down reset and `TimedNetStack` timeout**

In `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/ipv6_compat.rs`, add tests inside `mod tests` asserting:
1. Within `< 15_000 ms`, a second unicast IPv6 frame from the same `(src_ipv6, src_mac)` does **not** inject a second synthetic NS.
2. Once `>= 15_000 ms` (`DEFAULT_NEIGHBOR_RELEARN_INTERVAL`) has elapsed, a unicast IPv6 frame from the same `(src_ipv6, src_mac)` **does** re-inject a synthetic NS (recovering from neighbor-cache flushes or evictions).
3. Calling `link_state()` when the inner driver reports `LinkState::Down` clears `learned` and `pending`, so the very next unicast IPv6 frame after link recovery immediately injects a synthetic NS even if `< 15_000 ms` elapsed.

Create `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/tests/timed_net_stack_tests.rs`:
```rust
use core::future::{pending, ready, Future};
use core::net::{Ipv4Addr, SocketAddr};

use edf_matter::TimedNetStack;
use embassy_time::Duration;
use rs_matter::error::{Error, ErrorCode};
use rs_matter::transport::network::{Address, NetworkMulticast, NetworkReceive, NetworkSend};
use rs_matter_stack::net::{NetSocket, NetStack};

struct MockSocket {
    hang_send: bool,
}

struct MockSend {
    hang_send: bool,
}

impl NetworkSend for MockSend {
    async fn send_to(&mut self, _data: &[u8], _addr: Address) -> Result<(), Error> {
        if self.hang_send {
            pending::<Result<(), Error>>().await
        } else {
            Ok(())
        }
    }
}

struct MockRecv;

impl NetworkReceive for MockRecv {
    async fn wait_available(&mut self) -> Result<(), Error> {
        pending::<Result<(), Error>>().await
    }

    async fn recv_from(&mut self, _buffer: &mut [u8]) -> Result<(usize, Address), Error> {
        pending::<Result<(usize, Address), Error>>().await
    }
}

struct MockMcast;

impl NetworkMulticast for MockMcast {
    fn join(&mut self, _addr: core::net::IpAddr) -> impl Future<Output = Result<(), Error>> {
        ready(Ok(()))
    }

    fn leave(&mut self, _addr: core::net::IpAddr) -> impl Future<Output = Result<(), Error>> {
        ready(Ok(()))
    }
}

impl NetSocket for MockSocket {
    type Send<'a> = MockSend where Self: 'a;
    type Receive<'a> = MockRecv where Self: 'a;
    type Multicast<'a> = MockMcast where Self: 'a;

    fn split(&mut self) -> (Self::Send<'_>, Self::Receive<'_>, Self::Multicast<'_>) {
        (
            MockSend {
                hang_send: self.hang_send,
            },
            MockRecv,
            MockMcast,
        )
    }
}

struct MockNetStack {
    hang_send: bool,
}

impl NetStack for MockNetStack {
    type Socket<'t> = MockSocket where Self: 't;

    fn bind(
        &self,
        _addr: SocketAddr,
        _ipv4_interface: Ipv4Addr,
        _ipv6_interface: u32,
    ) -> impl Future<Output = Result<Self::Socket<'_>, Error>> {
        ready(Ok(MockSocket {
            hang_send: self.hang_send,
        }))
    }
}

#[test]
fn timed_net_stack_times_out_hanging_send_without_wedging() {
    let mut executor = embassy_executor::Executor::new();
    let executor = unsafe { &mut *(&mut executor as *mut embassy_executor::Executor) };

    static DONE: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

    #[embassy_executor::task]
    async fn run_test() {
        let addr: SocketAddr = "127.0.0.1:5540".parse().unwrap();

        let ok_stack = TimedNetStack::with_send_timeout(
            MockNetStack { hang_send: false },
            Duration::from_millis(50),
        );
        let mut ok_sock = ok_stack
            .bind(addr, Ipv4Addr::UNSPECIFIED, 0)
            .await
            .unwrap();
        let (mut ok_send, _, _) = ok_sock.split();
        assert!(ok_send
            .send_to(b"hello", Address::Udp(addr))
            .await
            .is_ok());

        let hung_stack = TimedNetStack::with_send_timeout(
            MockNetStack { hang_send: true },
            Duration::from_millis(50),
        );
        let mut hung_sock = hung_stack
            .bind(addr, Ipv4Addr::UNSPECIFIED, 0)
            .await
            .unwrap();
        let (mut hung_send, _, _) = hung_sock.split();
        let err = hung_send
            .send_to(b"blocked", Address::Udp(addr))
            .await
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::NetIoError);

        DONE.store(true, portable_atomic::Ordering::Release);
    }

    executor.run(|spawner| {
        spawner.spawn(run_test()).unwrap();
        while !DONE.load(portable_atomic::Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::process::exit(0);
    });
}
```

- [ ] **Step 3: Run `edf-matter` tests to verify failure**

Run:
```bash
cd /Users/vadim/personal/projects/embedded-device-foundation && mise exec -- cargo test -p edf-matter
```
Expected: FAIL (`TimedNetStack` and updated `NeighborLearningDriver` methods not yet implemented).

- [ ] **Step 4: Implement `NeighborLearningDriver` TTL/link-down reset, `TimedNetStack`, and `is_matter_transport_free`**

1. In `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/ipv6_compat.rs`:
   - Replace `use embassy_net::driver::{...};` with `use embassy_net_driver::{Capabilities, Driver, HardwareAddress as DriverHardwareAddress, LinkState, RxToken, TxToken};`
   - Add `pub const DEFAULT_NEIGHBOR_RELEARN_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(15);`
   - Store `type LearnedPeers = [Option<([u8; 16], [u8; 6], u64)>; LEARNED_SLOTS];` where the `u64` is the monotonic timestamp in milliseconds (`now_ms: fn() -> u64`, defaulting to `|| embassy_time::Instant::now().as_millis()`, with `NeighborLearningDriver::with_clock_and_interval(inner, now_ms, relearn_ms)` for deterministic unit tests).
   - In `NeighborLearningDriver::link_state`:
     ```rust
     fn link_state(&mut self, cx: &mut Context) -> LinkState {
         let state = self.inner.link_state(cx);
         if matches!(state, LinkState::Down) {
             self.pending.set(None);
             self.learned.set([None; LEARNED_SLOTS]);
         }
         state
     }
     ```
   - In `is_learned(learned, ipv6, mac, now_ms, relearn_ms)`:
     ```rust
     fn is_learned(
         learned: &Cell<LearnedPeers>,
         ipv6: &[u8; 16],
         mac: &[u8; 6],
         now_ms: u64,
         relearn_ms: u64,
     ) -> bool {
         learned.get().iter().any(|slot| {
             matches!(
                 slot,
                 Some((ip, m, learned_at_ms))
                     if ip == ipv6
                         && m == mac
                         && now_ms.saturating_sub(*learned_at_ms) < relearn_ms
             )
         })
     }
     ```
   - When `record_learned` writes the slot, store `Some((ipv6, mac, now_ms))`.

2. Create `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/timed_net_stack.rs`:
   ```rust
   //! Bounded-timeout UDP send decorator for Matter `NetStack` implementations.

   use core::future::Future;
   use core::net::{Ipv4Addr, SocketAddr};

   use embassy_time::{with_timeout, Duration};
   use log::warn;
   use rs_matter::error::{Error, ErrorCode};
   use rs_matter::transport::network::{Address, NetworkSend};
   #[cfg(feature = "tcp")]
   use rs_matter_stack::net::NetTcpStack;
   use rs_matter_stack::net::{NetSocket, NetStack};

   /// Default timeout enforced on Matter/mDNS UDP `send_to` operations (2 seconds).
   pub const DEFAULT_UDP_SEND_TIMEOUT: Duration = Duration::from_secs(2);

   /// Decorator around a [`NetStack`] enforcing a finite timeout on `NetworkSend::send_to`.
   #[derive(Clone, Copy)]
   pub struct TimedNetStack<S> {
       inner: S,
       send_timeout: Duration,
   }

   impl<S> TimedNetStack<S> {
       /// Wrap `inner` with [`DEFAULT_UDP_SEND_TIMEOUT`] (`2s`).
       pub const fn new(inner: S) -> Self {
           Self::with_send_timeout(inner, DEFAULT_UDP_SEND_TIMEOUT)
       }

       /// Wrap `inner` with an explicit UDP `send_to` timeout.
       pub const fn with_send_timeout(inner: S, send_timeout: Duration) -> Self {
           Self {
               inner,
               send_timeout,
           }
       }
   }

   pub struct TimedNetSocket<T> {
       inner: T,
       send_timeout: Duration,
   }

   pub struct TimedNetworkSend<T> {
       inner: T,
       send_timeout: Duration,
   }

   impl<T: NetworkSend> NetworkSend for TimedNetworkSend<T> {
       async fn send_to(&mut self, data: &[u8], addr: Address) -> Result<(), Error> {
           match with_timeout(self.send_timeout, self.inner.send_to(data, addr)).await {
               Ok(res) => res,
               Err(_) => {
                   warn!(
                       "Matter UDP send_to({}) timed out after {} ms; dropping datagram",
                       addr,
                       self.send_timeout.as_millis()
                   );
                   Err(ErrorCode::NetIoError.into())
               }
           }
       }
   }

   impl<T: NetSocket> NetSocket for TimedNetSocket<T> {
       type Send<'a> = TimedNetworkSend<T::Send<'a>> where Self: 'a;
       type Receive<'a> = T::Receive<'a> where Self: 'a;
       type Multicast<'a> = T::Multicast<'a> where Self: 'a;

       fn split(&mut self) -> (Self::Send<'_>, Self::Receive<'_>, Self::Multicast<'_>) {
           let (send, recv, mcast) = self.inner.split();
           (
               TimedNetworkSend {
                   inner: send,
                   send_timeout: self.send_timeout,
               },
               recv,
               mcast,
           )
       }
   }

   impl<S: NetStack> NetStack for TimedNetStack<S> {
       type Socket<'t> = TimedNetSocket<S::Socket<'t>> where Self: 't;

       fn bind(
           &self,
           addr: SocketAddr,
           ipv4_interface: Ipv4Addr,
           ipv6_interface: u32,
       ) -> impl Future<Output = Result<Self::Socket<'_>, Error>> {
           let send_timeout = self.send_timeout;
           async move {
               let socket = self
                   .inner
                   .bind(addr, ipv4_interface, ipv6_interface)
                   .await?;
               Ok(TimedNetSocket {
                   inner: socket,
                   send_timeout,
               })
           }
       }

       #[cfg(feature = "tcp")]
       fn tcp(&self) -> Option<impl NetTcpStack + '_> {
           self.inner.tcp()
       }
   }
   ```

3. In `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/readiness.rs`, add:
   ```rust
   /// Non-blocking check returning `true` iff both singleton RX and TX transport buffers
   /// of `matter` are currently unlocked and empty.
   pub fn is_matter_transport_free(matter: &rs_matter::Matter<'_>) -> bool {
       use rs_matter::utils::storage::pooled::Buffers;
       let rx_free = matter.transport().rx_buffer().get_immediate().is_some();
       let tx_free = matter.transport().tx_buffer().get_immediate().is_some();
       rx_free && tx_free
   }
   ```

4. Export in `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-matter/src/lib.rs`:
   ```rust
   #![no_std]

   //! Reusable Matter identity, storage, readiness, and connection policy.

   pub mod connection;
   pub mod identity;
   pub mod ipv6_compat;
   pub mod readiness;
   pub mod store;
   pub mod timed_net_ctl;
   pub mod timed_net_stack;

   pub use readiness::is_matter_transport_free;
   pub use timed_net_ctl::{
       TimedNetCtl, DEFAULT_CONNECT_TIMEOUT, DEFAULT_SCAN_TIMEOUT, DEFAULT_WIFI_TX_QUEUE_SIZE,
   };
   pub use timed_net_stack::{TimedNetStack, DEFAULT_UDP_SEND_TIMEOUT};
   ```

- [ ] **Step 5: Run `edf-matter` tests to verify all pass**

Run:
```bash
cd /Users/vadim/personal/projects/embedded-device-foundation && mise exec -- cargo test -p edf-matter
```
Expected: PASS (all existing + new `NeighborLearningDriver` TTL/reset and `TimedNetStack` tests pass).

---

### Task 2: Migrate `edf-diag` to `xarxa` `Iface` and Add `matter_stall` + OTA Pause (`edf-diag`)

**Files:**
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/src/lib.rs`
- Modify: `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/src/target.rs`

**Interfaces:**
- Consumes: `embassy_net::{iface::Iface, udp::UdpSocket, wire::{IpAddr, IpCidr, ListenSocketAddr, SocketAddr}}` from `embassy` `6a9377ef...`.
- Produces:
  - `DiagContext::{is_updating(&self) -> bool, is_matter_healthy(&self) -> bool}` (defaulting to `false` and `true`).
  - `StallTracker` + `StallDecision::{Healthy, RebootNetStall, RebootMatterStall}` (`MATTER_STALL_THRESHOLD_TICKS = 24`, `STALL_THRESHOLD_PROBES = 4`).
  - `edf_diag::run_diag_monitor(wdt, iface: Iface<'static>, store, ctx, has_last_failure)`.

- [ ] **Step 1: Write failing host unit tests in `edf-diag/src/lib.rs` for `StallTracker` (`matter_stall`, `net_stall`, and `is_updating` pause)**

Add unit tests to `crates/edf-diag/src/lib.rs`:
```rust
#[test]
fn matter_stall_triggers_after_24_consecutive_unhealthy_ticks_and_resets_when_healthy() {
    let mut tracker = StallTracker::new();
    for _ in 0..23 {
        assert_eq!(tracker.observe_matter(false, false), StallDecision::Healthy);
    }
    assert_eq!(
        tracker.observe_matter(false, false),
        StallDecision::RebootMatterStall
    );

    let mut recovering = StallTracker::new();
    for _ in 0..20 {
        assert_eq!(recovering.observe_matter(false, false), StallDecision::Healthy);
    }
    assert_eq!(recovering.observe_matter(true, false), StallDecision::Healthy);
    for _ in 0..23 {
        assert_eq!(recovering.observe_matter(false, false), StallDecision::Healthy);
    }
}

#[test]
fn updating_state_pauses_and_clears_both_net_stall_and_matter_stall() {
    let mut tracker = StallTracker::new();
    for _ in 0..23 {
        assert_eq!(tracker.observe_matter(false, false), StallDecision::Healthy);
    }
    for _ in 0..3 {
        assert_eq!(tracker.observe_net_probe(false, true, false), StallDecision::Healthy);
    }
    // OTA starts: counters reset and do not fire
    assert_eq!(tracker.observe_matter(false, true), StallDecision::Healthy);
    assert_eq!(tracker.observe_net_probe(false, true, true), StallDecision::Healthy);
    // Subsequent single failure starts fresh from 1, not 24 or 4
    assert_eq!(tracker.observe_matter(false, false), StallDecision::Healthy);
    assert_eq!(tracker.observe_net_probe(false, true, false), StallDecision::Healthy);
}
```

- [ ] **Step 2: Run `edf-diag` host tests to verify failure**

Run:
```bash
cd /Users/vadim/personal/projects/embedded-device-foundation && mise exec -- cargo test -p edf-diag
```
Expected: FAIL (`StallTracker` and `StallDecision` not yet defined).

- [ ] **Step 3: Implement `DiagContext` extensions, `StallTracker`, and `xarxa` `Iface` migration in `edf-diag`**

1. Update `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/Cargo.toml` line 21:
   ```toml
   embassy-net = { workspace = true, features = ["ipv4", "dhcpv4", "udp"], optional = true }
   ```

2. In `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/src/lib.rs`:
   ```rust
   pub const STALL_THRESHOLD_PROBES: u32 = 4;
   pub const MATTER_STALL_THRESHOLD_TICKS: u32 = 24;

   pub trait DiagContext {
       /// Free heap bytes available at the time of the diagnostic sample.
       fn free_heap_bytes(&self) -> usize;

       /// Copy the newest retained log bytes into `buf`, returning bytes written.
       fn log_tail(&self, buf: &mut [u8]) -> usize;

       /// Returns `true` while an OTA firmware stream (`SystemState::Updating`) is active.
       fn is_updating(&self) -> bool {
           false
       }

       /// Returns `false` if a paired Matter transport's singleton RX or TX buffer is wedged.
       fn is_matter_healthy(&self) -> bool {
           true
       }
   }

   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum StallDecision {
       Healthy,
       RebootNetStall,
       RebootMatterStall,
   }

   #[derive(Debug, Default)]
   pub struct StallTracker {
       pub net_stall_count: u32,
       pub matter_stall_ticks: u32,
   }

   impl StallTracker {
       pub const fn new() -> Self {
           Self {
               net_stall_count: 0,
               matter_stall_ticks: 0,
           }
       }

       pub fn observe_matter(&mut self, matter_healthy: bool, is_updating: bool) -> StallDecision {
           if is_updating || matter_healthy {
               self.matter_stall_ticks = 0;
               if is_updating {
                   self.net_stall_count = 0;
               }
               return StallDecision::Healthy;
           }
           self.matter_stall_ticks = self.matter_stall_ticks.saturating_add(1);
           if self.matter_stall_ticks >= MATTER_STALL_THRESHOLD_TICKS {
               StallDecision::RebootMatterStall
           } else {
               StallDecision::Healthy
           }
       }

       pub fn observe_net_probe(
           &mut self,
           probe_ok: bool,
           link_up: bool,
           is_updating: bool,
       ) -> StallDecision {
           if is_updating || !link_up || probe_ok {
               self.net_stall_count = 0;
               return StallDecision::Healthy;
           }
           self.net_stall_count = self.net_stall_count.saturating_add(1);
           if self.net_stall_count >= STALL_THRESHOLD_PROBES {
               StallDecision::RebootNetStall
           } else {
               StallDecision::Healthy
           }
       }
   }
   ```

3. Update `/Users/vadim/personal/projects/embedded-device-foundation/crates/edf-diag/src/target.rs` to use `embassy_net::iface::Iface<'static>`:
   ```rust
   use core::cell::UnsafeCell;
   use core::net::Ipv4Addr;

   use embassy_net::iface::Iface;
   use embassy_net::udp::UdpSocket;
   use embassy_net::wire::{IpAddr, ListenSocketAddr, SocketAddr};
   use embassy_time::{Duration, Instant, Timer};
   use esp_hal::timer::timg::{MwdtStage, Wdt};
   use log::{info, warn};

   use crate::{
       build_dns_probe_query, format_failure_summary, DiagContext, FailureStore, StallDecision,
       StallTracker, MATTER_STALL_THRESHOLD_TICKS, STALL_THRESHOLD_PROBES,
   };
   ```
   Extract IPv4 + probe target from `iface`:
   ```rust
   fn iface_ipv4_and_probe_target(iface: Iface<'static>) -> (Option<[u8; 4]>, Option<Ipv4Addr>) {
       if let Some(lease) = iface.dhcpv4_lease() {
           let ip = lease.address.address();
           let target = lease.dns_servers.first().copied().or(lease.router);
           return (Some(ip.octets()), target);
       }
       let ip = iface.ip_addrs().iter().find_map(|a| match a.cidr.address() {
           IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
           _ => None,
       });
       (ip.map(|v| v.octets()), None)
   }
   ```
   In `run_diag_monitor`:
   - Signature: `pub async fn run_diag_monitor<S: FailureStore, C: DiagContext>(mut wdt: Wdt<esp_hal::peripherals::TIMG0<'static>>, iface: Iface<'static>, store: &S, ctx: &C, has_last_failure: bool)`
   - On every 5s tick:
     - Check `let updating = ctx.is_updating();`
     - Call `tracker.observe_matter(ctx.is_matter_healthy(), updating)`; if `StallDecision::RebootMatterStall`, persist `"matter_stall"` summary with `log_tail` and call `esp_hal::system::software_reset()`.
     - On `tick.is_multiple_of(PROBE_EVERY_TICKS)`: if `!updating && link_up`, probe `target_v4` via `probe_udp_dns(iface, target_v4, tx_id).await`, feed `wdt`, and evaluate `tracker.observe_net_probe(ok, link_up, updating)`; if `StallDecision::RebootNetStall`, persist `"net_stall"` summary and call `esp_hal::system::software_reset()`.
   - Update `probe_udp_dns`:
     ```rust
     async fn probe_udp_dns(iface: Iface<'static>, target: Ipv4Addr, tx_id: u16) -> bool {
         let Ok(mut sock) = UdpSocket::new(iface.stack()) else {
             return true; // Do not treat socket-table exhaustion as a network stall
         };
         if sock
             .bind(ListenSocketAddr::UNSPECIFIED, ListenSocketAddr::UNSPECIFIED)
             .is_err()
         {
             return true;
         }

         let query = build_dns_probe_query(tx_id);
         let remote = SocketAddr::new(IpAddr::V4(target), 53);
         if sock.send_to(&query, remote).await.is_err() {
             return false;
         }

         let mut resp = [0u8; 128];
         matches!(
             embassy_time::with_timeout(Duration::from_secs(3), sock.recv_from(&mut resp)).await,
             Ok(Ok(_))
         )
     }
     ```

- [ ] **Step 4: Run full `embedded-device-foundation` host test suite and commit**

Run:
```bash
cd /Users/vadim/personal/projects/embedded-device-foundation && mise exec -- cargo test
```
Expected: PASS across all workspace crates (`edf-core`, `edf-diag`, `edf-gpio`, `edf-http-diagnostics`, `edf-http-ota`, `edf-logger`, `edf-matter`, `edf-ota`, `edf-pairing-tool`).

Commit in `/Users/vadim/personal/projects/embedded-device-foundation`:
```bash
git -C /Users/vadim/personal/projects/embedded-device-foundation add Cargo.toml Cargo.lock crates/edf-matter crates/edf-diag
git -C /Users/vadim/personal/projects/embedded-device-foundation commit -m "feat(matter,diag): migrate to xarxa embassy-net and add TimedNetStack + matter_stall watchdog"
```

---

### Task 3: Migrate `intercom-matter` v1 (`main`) to `xarxa`, `picoserve_runtime`, `TimedNetStack`, and `matter_stall`

**Files:**
- Modify: `/Users/vadim/personal/projects/intercom-matter/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-matter/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-matter/src/readiness.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/Cargo.toml`
- Create: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/src/picoserve_runtime.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/src/lib.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/src/server.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/src/platform/mod.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/src/platform/c6/wireless.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/src/platform/c6/board.rs`
- Modify: `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/src/main.rs`

**Interfaces:**
- Consumes: `edf_matter::{TimedNetStack, is_matter_transport_free}`, `edf_diag::{DiagContext, run_diag_monitor}` taking `Iface<'static>`, `rs_matter_embassy` `a2dd866d...`.
- Produces: Working v1 host test suite + `target/riscv32imac-unknown-none-elf/release/intercom-bridge` ELF ready for OTA.

- [ ] **Step 1: Update workspace & crate `Cargo.toml` manifests in `intercom-matter` (`main`)**

1. In `/Users/vadim/personal/projects/intercom-matter/Cargo.toml`, update `[patch.crates-io]`:
   ```toml
   [patch.crates-io]
   rs-matter = { path = "../rs-matter/rs-matter" }
   rs-matter-stack = { path = "../rs-matter/rs-matter-stack" }
   embassy-net = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-net-driver-channel = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-time = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-time-driver = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-time-queue-utils = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-executor = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-hal-internal = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   embassy-embedded-hal = { git = "https://github.com/embassy-rs/embassy", rev = "6a9377ef61f3b06fe3fd6d8bc6beadfb00c4b4db" }
   xarxa-driver = { git = "https://github.com/embassy-rs/xarxa", rev = "b13f21360587d4e021c9798a49e7a0d36468f693" }
   ```
2. In `crates/intercom-adapter-matter/Cargo.toml` and `crates/intercom-firmware/Cargo.toml`:
   ```toml
   rs-matter-embassy = { git = "https://github.com/sysgrok/rs-matter-embassy", rev = "a2dd866d0497427d7111fbfc89cd4a1812c6f7d8", default-features = false, features = ["esp", "trouble", "embassy-net", "log", "rustcrypto", "kv-blob-store-8192", "max-im-buffers-4"] }
   ```
3. In `crates/intercom-firmware/Cargo.toml`:
   ```toml
   embassy-net = { workspace = true, features = ["ipv4", "dhcpv4", "hostname"] }
   ```
4. In `crates/intercom-adapter-http/Cargo.toml`:
   ```toml
   embassy-net = { workspace = true, features = ["tcp", "tcp-listener", "ipv4", "medium-ethernet"] }
   picoserve = { workspace = true, default-features = false, features = ["alloc", "log"] }
   ```

- [ ] **Step 2: Create `picoserve_runtime.rs` and migrate `intercom-adapter-http` to `Iface` + `TcpListener` + `picoserve::Server::custom`**

Create `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/src/picoserve_runtime.rs`:
```rust
//! Safe `picoserve` runtime and TCP socket bindings for `xarxa`-backed `embassy-net`.

use embassy_net::tcp::{Error as TcpError, TcpReader, TcpSocket, TcpWriter};

/// Marker runtime type decoupling `picoserve` from its `smoltcp`-tied `embassy` feature.
pub struct XarxaEmbassyRuntime;

/// `embassy_time`-backed timer implementing `picoserve::Timer<XarxaEmbassyRuntime>`.
#[derive(Clone, Copy, Default)]
pub struct XarxaEmbassyTimer;

impl picoserve::Timer<XarxaEmbassyRuntime> for XarxaEmbassyTimer {
    async fn delay(&self, duration: picoserve::time::Duration) {
        embassy_time::Timer::after_millis(duration.as_millis()).await;
    }

    async fn run_with_maybe_timeout<F: core::future::Future>(
        &self,
        maybe_duration: Option<picoserve::time::Duration>,
        future: F,
    ) -> Result<F::Output, picoserve::time::TimeoutError> {
        match maybe_duration {
            None => Ok(future.await),
            Some(duration) => embassy_time::with_timeout(
                embassy_time::Duration::from_millis(duration.as_millis()),
                future,
            )
            .await
            .map_err(|_| picoserve::time::TimeoutError),
        }
    }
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

pub struct XarxaTcpReadHalf<'r, 'a, 'd>(pub &'r mut TcpReader<'a, 'd>);

impl picoserve::io::ErrorType for XarxaTcpReadHalf<'_, '_, '_> {
    type Error = XarxaIoError;
}

impl picoserve::io::Read for XarxaTcpReadHalf<'_, '_, '_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        self.0.read(buf).await.map_err(XarxaIoError)
    }
}

pub struct XarxaTcpWriteHalf<'w, 'a, 'd>(pub &'w mut TcpWriter<'a, 'd>);

impl picoserve::io::ErrorType for XarxaTcpWriteHalf<'_, '_, '_> {
    type Error = XarxaIoError;
}

impl picoserve::io::BaseWrite for XarxaTcpWriteHalf<'_, '_, '_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        self.0.write(buf).await.map_err(XarxaIoError)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush().await.map_err(XarxaIoError)
    }
}

impl picoserve::io::Write for XarxaTcpWriteHalf<'_, '_, '_> {
    async fn write_with<F: FnOnce(picoserve::mem::BorrowedCursor<'_>) -> Res, Res>(
        &mut self,
        f: F,
    ) -> Result<Res, Self::Error> {
        self.0
            .write_with(|buffer| {
                let mut buffer = picoserve::mem::BorrowedBuffer::new(buffer);
                let result = f(buffer.unfilled());
                let written = buffer.filled().len();
                (written, result)
            })
            .await
            .map_err(XarxaIoError)
    }
}

pub struct XarxaPicoserveSocket<'a, 'd> {
    reader: TcpReader<'a, 'd>,
    writer: TcpWriter<'a, 'd>,
}

impl<'a, 'd> XarxaPicoserveSocket<'a, 'd> {
    pub fn new(socket: &'a mut TcpSocket<'a, 'd>) -> Self {
        // SAFETY-FREE split: `TcpSocket::split` borrows `socket` mutably for `'a`.
        // When `XarxaPicoserveSocket::from_split` is used inside a connection scope,
        // the caller retains `socket` to `close()`/`flush()` after `serve()` returns.
        let (reader, writer) = socket.split();
        Self { reader, writer }
    }
}

impl<'s, 'd> picoserve::io::Socket<XarxaEmbassyRuntime> for XarxaPicoserveSocket<'s, 'd> {
    type Error = XarxaIoError;
    type ReadHalf<'a> = XarxaTcpReadHalf<'a, 's, 'd> where Self: 'a;
    type WriteHalf<'a> = XarxaTcpWriteHalf<'a, 's, 'd> where Self: 'a;

    fn split(&mut self) -> (Self::ReadHalf<'_>, Self::WriteHalf<'_>) {
        (
            XarxaTcpReadHalf(&mut self.reader),
            XarxaTcpWriteHalf(&mut self.writer),
        )
    }

    async fn abort<T: picoserve::Timer<XarxaEmbassyRuntime>>(
        mut self,
        _timeouts: &picoserve::Timeouts,
        _timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        let _ = self.writer.flush().await;
        Ok(())
    }

    async fn shutdown<T: picoserve::Timer<XarxaEmbassyRuntime>>(
        mut self,
        timeouts: &picoserve::Timeouts,
        timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        timer
            .run_with_maybe_timeout(Some(timeouts.write), self.writer.flush())
            .await
            .map_err(picoserve::Error::WriteTimeout)?
            .map_err(|e| picoserve::Error::Write(XarxaIoError(e)))
    }
}
```

In `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-http/src/server.rs`:
- Replace `use embassy_net::Stack;` with `use embassy_net::iface::Iface; use embassy_net::tcp::TcpListener; use embassy_net::wire::ListenSocketAddr;` and `use crate::picoserve_runtime::{XarxaEmbassyRuntime, XarxaEmbassyTimer, XarxaPicoserveSocket};`.
- Convert `picoserve::Timeouts` durations from `self.config.*_timeout` (`embassy_time::Duration`) using `Some(picoserve::time::Duration::from_millis(d.as_millis()))` (matching `picoserve::Timeouts<Option<picoserve::time::Duration>>` when the `embassy` feature is off; check exact `picoserve::Timeouts` field type `picoserve::time::Duration` = `Option` or `Duration` via `picoserve::time::Duration::from_millis(...)`).
- Change `stack: Option<Stack<'static>>` to `iface: Option<Iface<'static>>`.
- In `HttpServer::run`:
  ```rust
  let iface = self
      .iface
      .expect("HttpServer requires a network interface to run");
  let stack = iface.stack();
  let mut listener = TcpListener::new(stack).expect("HTTP TcpListener slot available");
  listener
      .listen(ListenSocketAddr {
          addr: None,
          port: self.config.port,
      })
      .expect("HTTP TcpListener bind");
  ```
  Inside the `loop`:
  ```rust
  let token = match listener.accept().await {
      Ok(token) => token,
      Err(e) => {
          warn!("HTTP listener accept error: {:?}", e);
          Timer::after(self.config.accept_retry_delay).await;
          continue;
      }
  };
  let mut socket = match TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer) {
      Ok(sock) => sock,
      Err(e) => {
          warn!("HTTP TcpSocket alloc error: {:?}", e);
          Timer::after(self.config.accept_retry_delay).await;
          continue;
      }
  };
  socket.set_timeout(Some(self.config.socket_timeout));
  if let Err(e) = socket.accept(token).await {
      warn!("HTTP socket handshake error: {:?}", e);
      Timer::after(self.config.accept_retry_delay).await;
      continue;
  }

  had_error.set(false);
  {
      let pico_sock = XarxaPicoserveSocket::new(&mut socket);
      let _ = picoserve::Server::custom(&router, XarxaEmbassyTimer, &picoserve_config, &mut http_buffer)
          .serve(pico_sock)
          .await;
  }
  socket.close();
  let _ = embassy_time::with_timeout(Duration::from_secs(1), socket.flush()).await;
  ```
- Update `SocketStream<'s, S>` at the bottom of `server.rs` to implement `picoserve::io::Socket<XarxaEmbassyRuntime>` instead of `picoserve::io::Socket<picoserve::EmbassyRuntime>`, and use `picoserve::Server::custom(&router, XarxaEmbassyTimer, &picoserve_config, &mut http_buffer)` in `handle_request`.

- [ ] **Step 3: Add `is_transport_healthy` to `intercom-adapter-matter` and migrate `intercom-firmware` (`wireless.rs`, `board.rs`, `main.rs`)**

1. In `/Users/vadim/personal/projects/intercom-matter/crates/intercom-adapter-matter/src/readiness.rs`:
   ```rust
   /// Non-blocking check returning `false` if paired and a singleton Matter transport buffer is locked.
   pub fn is_transport_healthy(&self) -> bool {
       if !self.is_paired() {
           return true;
       }
       let ptr = self.matter.load(Ordering::Acquire);
       if ptr.is_null() {
           return true;
       }
       // SAFETY: `attach_matter` stores a `'static` reference to the initialized Matter stack.
       let matter = unsafe { &*ptr };
       edf_matter::is_matter_transport_free(matter)
   }
   ```

2. In `/Users/vadim/personal/projects/intercom-matter/crates/intercom-firmware/src/platform/c6/wireless.rs`:
   - Replace `StackResources` + `EnetMatterUdpBuffers` with:
     ```rust
     use rs_matter_embassy::enet::net::iface::Iface;
     use rs_matter_embassy::enet::net::StaticPool;
     use rs_matter_embassy::enet::{
         create_enet_stack, EnetLegacyDriver, EnetNetif, EnetPool, EnetStack, EnetStackStorage,
     };
     use static_cell::{ConstStaticCell, StaticCell};

     static NET_POOL: ConstStaticCell<StaticPool<1514, 16>> =
         ConstStaticCell::new(StaticPool::new());
     static ENET_POOL: StaticCell<EnetPool<StaticPool<1514, 16>>> = StaticCell::new();
     static ENET_STORAGE: StaticCell<EnetStackStorage> = StaticCell::new();
     static WIFI_LEGACY_DRIVER: StaticCell<EnetLegacyDriver<EspWifiDriver>> = StaticCell::new();
     ```
   - Initialize `(iface, runner)` via `create_enet_stack(legacy_driver, enet_pool, enet_storage, seed).expect("Failed to create embassy-net stack");`
   - Set hostname via `if !hostname.is_empty() { let _ = iface.stack().set_hostname(hostname); }`.
   - Store `ENET_IFACE` (`Iface<'static>`) instead of `ENET_STACK`, and in `BoardWireless::run_stack`, wrap `EnetStack::new(self.enet_iface)` with `edf_matter::TimedNetStack::new(EnetStack::new(self.enet_iface))`!
   - In `board.rs`, update `ip_address()` to read `iface.dhcpv4_lease().map(|l| l.address.address())` (falling back to `iface.ip_addrs()`), and store `pub enet_iface: Iface<'static>` + `pub enet_runner: Runner<'static>` in `BoardHardware`.
   - In `platform/mod.rs`, remove `dhcp_config_with_hostname` (or replace with a pure `sanitize_dhcp_hostname(hostname: &str) -> Option<&str>` returning `(!hostname.is_empty() && hostname.len() <= 63).then_some(hostname)` and update unit tests).
   - In `crates/intercom-firmware/src/main.rs`:
     - Pass `hw.enet_iface` to `HttpServer::new` and `edf_diag::run_diag_monitor`.
     - Update `OfflineWatchdog` predicate to `|| hw.enet_iface.is_link_up() && hw.enet_iface.is_config_v4_up()`.
     - Wire `IntercomDiagContext` (holding references to `STATE_WATCH` and `readiness`, or reading static `STATE_WATCH` + `READINESS` pointer) to implement:
       ```rust
       fn is_updating(&self) -> bool {
           matches!(self.state_watch.try_get(), Some(SystemState::Updating))
       }

       fn is_matter_healthy(&self) -> bool {
           self.readiness.is_transport_healthy()
       }
       ```

- [ ] **Step 4: Run all v1 host tests and build v1 `--release` firmware**

Run:
```bash
cd /Users/vadim/personal/projects/intercom-matter && \
mise exec -- cargo test -p intercom-core -p intercom-adapter-http -p intercom-pairing-tool --target x86_64-apple-darwin && \
mise exec -- cargo test -p intercom-firmware --lib --target x86_64-apple-darwin && \
mise exec -- cargo test -p intercom-firmware --test partitioned_kv_tests --target x86_64-apple-darwin && \
mise exec -- cargo build -p intercom-firmware --release
```
Expected: All host tests PASS and `target/riscv32imac-unknown-none-elf/release/intercom-bridge` builds cleanly with zero warnings/errors.

- [ ] **Step 5: Commit v1 migration**

```bash
git -C /Users/vadim/personal/projects/intercom-matter add Cargo.toml Cargo.lock crates/
git -C /Users/vadim/personal/projects/intercom-matter commit -m "feat(net,matter,diag): migrate intercom v1 to xarxa embassy-net with TimedNetStack and matter_stall watchdog"
```

---

### Task 4: Migrate `hvac-bridge` to `xarxa`, `TimedNetStack`, and `matter_stall`

**Files:**
- Modify: `/Users/vadim/personal/projects/hvac-bridge/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-adapter-matter/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-adapter-matter/src/readiness.rs`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-adapter-http/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-adapter-http/src/server.rs`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-firmware/Cargo.toml`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-firmware/src/platform/mod.rs`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-firmware/src/platform/c6/wireless.rs`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-firmware/src/platform/c6/board.rs`
- Modify: `/Users/vadim/personal/projects/hvac-bridge/crates/hvac-firmware/src/main.rs`

**Interfaces:**
- Consumes: Task 1 & Task 2 EDF APIs (`edf-matter`, `edf-diag`).
- Produces: Passing `hvac-bridge` host test suite + `riscv32imac-unknown-none-elf` `--release` firmware binary.

- [ ] **Step 1: Update `hvac-bridge` manifests for `xarxa` & `rs-matter-embassy` `a2dd866d`**

1. In `/Users/vadim/personal/projects/hvac-bridge/Cargo.toml`:
   - Set `rs-matter-embassy = { git = "https://github.com/sysgrok/rs-matter-embassy", rev = "a2dd866d0497427d7111fbfc89cd4a1812c6f7d8", default-features = false }`.
   - Set `[patch.crates-io]` to the exact same local `rs-matter` / `rs-matter-stack` + pinned `embassy` (`6a9377ef...`) + `xarxa-driver` (`b13f2136...`) table as `intercom-matter`.
2. In `crates/hvac-adapter-matter/Cargo.toml` and `crates/hvac-firmware/Cargo.toml`: remove `"enet-extra-sockets-4"` from `rs-matter-embassy` features; update `hvac-firmware`'s `embassy-net` features to `["ipv4", "dhcpv4", "hostname"]`.
3. In `crates/hvac-adapter-http/Cargo.toml`: update `embassy-net` features to `["tcp", "tcp-listener", "ipv4", "medium-ethernet"]`.

- [ ] **Step 2: Migrate `hvac-adapter-http`, `hvac-adapter-matter`, and `hvac-firmware` to `Iface` + `TcpListener` + `TimedNetStack` + `matter_stall`**

1. In `crates/hvac-adapter-matter/src/readiness.rs`, add `pub fn is_transport_healthy(&self) -> bool` using `edf_matter::is_matter_transport_free(matter)`.
2. In `crates/hvac-adapter-http/src/server.rs`:
   - Replace `stack: Option<Stack<'static>>` with `iface: Option<Iface<'static>>`.
   - Bind `let mut listener = TcpListener::new(iface.stack()).expect("HTTP TcpListener"); listener.listen(ListenSocketAddr { addr: None, port: self.config.port }).expect("HTTP listen");`.
   - In the accept loop: `let token = listener.accept().await?; let mut socket = TcpSocket::new(iface.stack(), &mut rx_buffer, &mut tx_buffer)?; socket.set_timeout(Some(self.config.socket_timeout)); socket.accept(token).await?;` and call `self.handle_request(&mut TcpOtaStream(&mut socket)).await` followed by `socket.close(); let _ = socket.flush().await;`.
3. In `crates/hvac-firmware/src/platform/c6/wireless.rs`, `board.rs`, `platform/mod.rs`, and `main.rs`:
   - Replace `StackResources` + `EnetMatterUdpBuffers` with `StaticPool<1514, 16>` + `EnetPool` + `EnetStackStorage` + `EnetLegacyDriver`.
   - Set hostname via `iface.stack().set_hostname(hostname)`.
   - Wrap `EnetStack::new(self.enet_iface)` in `edf_matter::TimedNetStack::new(...)`.
   - Update `OfflineWatchdog` to `|| hw.enet_iface.is_link_up() && hw.enet_iface.is_config_v4_up()`.
   - Implement `is_updating(&self)` and `is_matter_healthy(&self)` on `HvacDiagContext`.

- [ ] **Step 3: Run `hvac-bridge` host tests, build `--release` firmware, and commit**

Run:
```bash
cd /Users/vadim/personal/projects/hvac-bridge && \
mise exec -- cargo test -p hvac-core -p hvac-adapter-cn105 -p hvac-adapter-http -p hvac-pairing-tool --target x86_64-apple-darwin && \
mise exec -- cargo test -p hvac-firmware --lib --target x86_64-apple-darwin && \
mise exec -- cargo build -p hvac-firmware --release
```
Expected: All host tests PASS and `hvac-firmware --release` builds cleanly.

Commit:
```bash
git -C /Users/vadim/personal/projects/hvac-bridge add Cargo.toml Cargo.lock crates/
git -C /Users/vadim/personal/projects/hvac-bridge commit -m "feat(net,matter,diag): migrate hvac-bridge to xarxa embassy-net with TimedNetStack and matter_stall watchdog"
```

---

### Task 5: Migrate `intercom-matter` v2 (`v2` branch) to `xarxa` (`StaticPool` 16/32, WebRTC, WebSockets, Matter-over-TCP, `TimedNetStack`, `matter_stall`)

**Files (in a dedicated `v2` worktree `/Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa` checked out on branch `v2`):**
- Modify: `Cargo.toml`
- Modify: `crates/intercom-adapter-matter/Cargo.toml`
- Modify: `crates/intercom-adapter-matter/src/readiness.rs`
- Modify: `crates/intercom-adapter-http/Cargo.toml`
- Create: `crates/intercom-adapter-http/src/picoserve_runtime.rs`
- Modify: `crates/intercom-adapter-http/src/lib.rs`
- Modify: `crates/intercom-adapter-http/src/server.rs`
- Modify: `crates/intercom-adapter-webrtc/Cargo.toml`
- Modify: `crates/intercom-adapter-webrtc/src/ice.rs`
- Modify: `crates/intercom-adapter-webrtc/src/session.rs`
- Modify: `crates/intercom-firmware/Cargo.toml`
- Modify: `crates/intercom-firmware/src/platform/mod.rs`
- Modify: `crates/intercom-firmware/src/platform/c6/` & `crates/intercom-firmware/src/platform/s3/`
- Modify: `crates/intercom-firmware/src/main.rs`

**Interfaces:**
- Consumes: Task 1 & Task 2 EDF APIs (`edf-matter` with `features = ["tcp"]`, `edf-diag`).
- Produces: Passing `v2` host test suite + ESP32-S3 and ESP32-C6 `--release` firmware builds (preserving C6 `.stack >= 48_240` bytes).

- [ ] **Step 1: Prepare `v2` worktree and update manifests**

Create or check out `v2` worktree:
```bash
git -C /Users/vadim/personal/projects/intercom-matter worktree add /Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa v2
```
*(Note: if `v2` is currently checked out in `/Users/vadim/.gemini/antigravity/worktrees/intercom-matter/ha-matter-audio-doorbell-ui` on `feat/ha-matter-audio-doorbell-ui` only, `worktree add ... v2` succeeds directly; verify `git status -sb` is clean.)*

Update `Cargo.toml` in the `v2` worktree:
- `picoserve = { version = "=0.20.1", default-features = false, features = ["ws"] }` (drop `"embassy"`!).
- `edf-matter = { path = "../embedded-device-foundation/crates/edf-matter", features = ["tcp"] }` (note: verify relative path from worktree or symlink `/Users/vadim/.gemini/antigravity/worktrees/intercom-matter/embedded-device-foundation` resolves to `/Users/vadim/personal/projects/embedded-device-foundation`!).
- Add the exact `[patch.crates-io]` block (`rs-matter`, `rs-matter-stack`, `embassy` `6a9377ef...`, `xarxa-driver` `b13f2136...`).
- Update `rs-matter-embassy` rev to `a2dd866d0497427d7111fbfc89cd4a1812c6f7d8` (drop `"enet-extra-sockets-4"`), update `embassy-net` features (`proto-ipv4` → `ipv4`, `proto-ipv6` → `ipv6`, `dhcpv4-hostname` → `hostname`, add `tcp-listener` to `intercom-adapter-http`).

- [ ] **Step 2: Migrate `v2` `intercom-adapter-webrtc` to `xarxa` `UdpSocket` & `wire` types**

In `crates/intercom-adapter-webrtc/src/ice.rs` and `src/session.rs`:
- Replace `embassy_net::{IpAddress, IpEndpoint, IpListenEndpoint, udp::PacketMetadata}` with `embassy_net::wire::{IpAddr, Ipv4Addr, Ipv6Addr, ListenSocketAddr, SocketAddr}`.
- Remove `rx_metadata`, `tx_metadata`, `rx_buffer`, `tx_buffer` from `WebRtcMediaResources` (packets now allocate zero-copy from `xarxa`'s shared `StaticPool`!).
- Bind the WebRTC media UDP socket via:
  ```rust
  let mut socket = embassy_net::udp::UdpSocket::new(stack)
      .map_err(|_| WebRtcMediaError::UdpBind)?;
  socket
      .bind(
          ListenSocketAddr {
              addr: None,
              port: config.local_port,
          },
          ListenSocketAddr::UNSPECIFIED,
      )
      .map_err(|_| WebRtcMediaError::UdpBind)?;
  ```
- Update `recv_from` (`meta.remote_addr`) and `send_to(&packet, peer_socket_addr)` calls accordingly.

- [ ] **Step 3: Migrate `v2` `intercom-adapter-http`, `intercom-adapter-matter`, and `intercom-firmware` (16-packet heap pool on C6, 32-packet pool on S3)**

1. Add `picoserve_runtime.rs` to `crates/intercom-adapter-http/src/` and migrate `HttpServer` (including dual concurrent worker tasks / WebSocket upgrade in `ws_audio.rs`) to `Iface<'static>`, `TcpListener` (shared via `embassy_sync::mutex::Mutex<NoopRawMutex, TcpListener<'static>>` across worker slots if `v2` runs 2 concurrent HTTP/WS workers!), and `picoserve::Server::custom(..., XarxaEmbassyTimer, ...)`.
2. Add `is_transport_healthy(&self) -> bool` to `crates/intercom-adapter-matter/src/readiness.rs`.
3. In `crates/intercom-firmware/src/platform/`:
   - On **ESP32-S3 (`feature = "esp32s3"`)**: allocate `StaticPool<1514, 32>` (~48 KiB).
   - On **ESP32-C6 (`feature = "esp32c6"`)**: allocate `StaticPool<1514, 16>` (~24 KiB) on the heap (`Box::leak(Box::new(StaticPool::<1514, 16>::new()))`) so static `.bss` does not grow and `.stack` stays `>= 48,240` bytes for Opus Silk!
   - Wire `EnetLegacyDriver` + `create_enet_stack` + `iface.stack().set_hostname(hostname)` + `TimedNetStack::new(EnetStack::new_with_tcp(enet_iface, tcp_buffers, matter_tcp_buffers, tcp_config))`.
   - Update `OfflineWatchdog` and `IntercomDiagContext::{is_updating, is_matter_healthy}`.

- [ ] **Step 4: Run `v2` host test suite, build `v2` S3 & C6 `--release` binaries, and commit**

Run in `/Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa`:
```bash
cd /Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa && \
mise exec -- cargo test -p intercom-core -p intercom-media -p intercom-adapter-webrtc -p intercom-adapter-http -p intercom-pairing-tool --target x86_64-apple-darwin && \
mise exec -- cargo test -p intercom-firmware --lib --target x86_64-apple-darwin && \
mise exec -- cargo build -p intercom-firmware --release
```
*(Also verify the C6 feature build / linker stack-size check on `v2` if configured in `Cargo.toml`.)*
Expected: All `v2` host tests and firmware `--release` builds PASS.

Commit on `v2` and clean up temporary worktree after branch update:
```bash
git -C /Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa add Cargo.toml Cargo.lock crates/
git -C /Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa commit -m "feat(net,matter,webrtc,diag): migrate intercom v2 to xarxa embassy-net with TimedNetStack and matter_stall watchdog"
git -C /Users/vadim/personal/projects/intercom-matter worktree remove /Users/vadim/.gemini/antigravity/worktrees/intercom-matter/v2-xarxa
```

---

### Task 6: Live OTA Deployment & End-to-End Verification on Intercom v1 (`192.168.0.150`)

**Files:**
- Artifact binary: `/Users/vadim/personal/projects/intercom-matter/target/riscv32imac-unknown-none-elf/release/intercom-bridge`

**Interfaces:**
- Consumes: Task 3 v1 `--release` ELF binary (`intercom-bridge`).
- Produces: Recovered Intercom v1 (`98:A3:16:A6:78:44`) online over HTTP, mDNS (`98a316a678440000.local:8080`), and Home Assistant Matter.

- [ ] **Step 1: Verify `ota_public_key.bin` & signing key exist and rebuild v1 `--release` cleanly**

Run:
```bash
cd /Users/vadim/personal/projects/intercom-matter && \
test -f ~/.intercom/ota_key.pem && \
test -f crates/intercom-firmware/ota_public_key.bin && \
mise exec -- cargo build -p intercom-firmware --release
```
Expected: Both key files exist and `--release` binary is up to date.

- [ ] **Step 2: Push OTA update to live Intercom v1 at `192.168.0.150:8080`**

Run:
```bash
cd /Users/vadim/personal/projects/intercom-matter && \
python3 scripts/ota.py --target 192.168.0.150 target/riscv32imac-unknown-none-elf/release/intercom-bridge
```
Expected: Signed binary streams to `192.168.0.150:8080`, HTTP 200 OK received, `deploy/98a316a67844` git tag updated automatically, and device reboots into new slot.

- [ ] **Step 3: Verify mDNS (`98a316a678440000.local`), `/api/status` (`slot_valid: true`), and Home Assistant Matter recovery**

Wait ~15 seconds for boot + Wi-Fi + Matter CASE reconnection, then run:
```bash
curl -sS --connect-timeout 5 http://98a316a678440000.local:8080/api/status
```
Expected:
- `http://98a316a678440000.local:8080/api/status` resolves via mDNS and returns HTTP 200 JSON with new `git_commit`, `"slot_valid": true`, and `"status": "Operational"`.
- Query Home Assistant (`lock.smart_intercom`, `binary_sensor.smart_intercom_occupancy_2`, `binary_sensor.smart_intercom_actuator_2`, `number.smart_intercom_auto_relock_time_2`, `select.smart_intercom_operating_mode_2`) via `homeassistant__render_template` and confirm all 5 entities have transitioned out of `unavailable` back to active states (`locked`, `off`, etc.).
