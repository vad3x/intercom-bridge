## ADDED Requirements

### Requirement: Bounded Wireless Connect and Scan Operations
The Matter wireless controller adapter SHALL enforce finite timeouts on wireless connect and scan operations so a stalled underlying radio driver cannot hold the controller lock indefinitely.

#### Scenario: Underlying connect hangs beyond timeout
- **WHEN** a wireless connect operation does not complete within the configured connect timeout
- **THEN** the adapter SHALL cancel the pending connect future, release any held controller lock, and return a network control error so the wireless manager can retry

#### Scenario: Underlying connect completes within timeout
- **WHEN** a wireless connect operation completes before the configured connect timeout
- **THEN** the adapter SHALL propagate the underlying result unchanged

#### Scenario: Underlying scan hangs beyond timeout
- **WHEN** a wireless scan operation does not complete within the configured scan timeout
- **THEN** the adapter SHALL cancel the pending scan future, release any held controller lock, and return a network control error

### Requirement: Wi-Fi Transmit Queue Headroom
The firmware Wi-Fi initialization SHALL configure the radio controller transmit queue size above the default minimum of 3 to tolerate transient in-flight frame losses during disconnects without wedging packet RX/TX.

#### Scenario: Radio controller initialized for station mode
- **WHEN** the firmware initializes the Wi-Fi controller
- **THEN** the controller configuration SHALL set `tx_queue_size` to at least 16

### Requirement: Commissioned Offline Recovery Watchdog
The firmware composition root SHALL monitor network readiness when commissioned and trigger a clean software reboot if the device remains without an operational IPv4 link beyond the offline recovery threshold.

#### Scenario: Commissioned device stays offline past threshold
- **WHEN** the device has at least one commissioned fabric and remains without an active link or IPv4 address for the full offline recovery threshold
- **THEN** the firmware SHALL trigger a software reboot via the system reset driver

#### Scenario: Commissioned device recovers before threshold
- **WHEN** the device regains both link-up state and an IPv4 address before the offline recovery threshold elapses
- **THEN** the offline timer SHALL reset to zero without rebooting

#### Scenario: Uncommissioned device stays offline indefinitely
- **WHEN** the device has no commissioned fabrics
- **THEN** the offline recovery watchdog SHALL NOT trigger a reboot regardless of how long the Wi-Fi link remains down
