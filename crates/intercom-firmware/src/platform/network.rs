//! Wi-Fi, `embassy-net` and Matter transport setup shared by all chips.

/// Pre-allocated `embassy-net` and Matter transport buffers owned by the application.
pub struct EnetMatterBuffers {
    pub tcp_buffers: &'static rs_matter_embassy::enet::EnetMatterTcpBuffers,
    pub matter_tcp_buffers: &'static rs_matter_embassy::enet::EnetMatterTcpTransportBuffers,
    pub tcp_config: &'static rs_matter::transport::network::tcp::TcpConfig,
    pub btp_gatt: &'static rs_matter_embassy::ble::BtpGattContext,
}

pub type EnetPacketPool = rs_matter_embassy::enet::net::StaticPool<1514, 16>;

pub struct EnetResources {
    pub pool: &'static mut rs_matter_embassy::enet::EnetPool<EnetPacketPool>,
    pub storage: &'static mut rs_matter_embassy::enet::EnetStackStorage,
    pub legacy_driver: &'static mut rs_matter_embassy::enet::EnetLegacyDriver<EspWifiDriver>,
    pub buffers: EnetMatterBuffers,
}

pub type EspWifiDriver = edf_matter::ipv6_compat::Ipv6CompatDriver<esp_radio::wifi::Interface>;

/// Initialize the `esp-radio` Wi-Fi controller and `xarxa`-backed `embassy-net` stack once for the application.
pub fn init_esp_network(
    wifi: esp_hal::peripherals::WIFI<'static>,
    hostname: &str,
    seed: u64,
    pool: &'static mut rs_matter_embassy::enet::EnetPool<EnetPacketPool>,
    storage: &'static mut rs_matter_embassy::enet::EnetStackStorage,
    legacy_driver: &'static mut rs_matter_embassy::enet::EnetLegacyDriver<EspWifiDriver>,
) -> (
    esp_radio::wifi::WifiController<'static>,
    rs_matter_embassy::enet::net::iface::Iface<'static>,
    rs_matter_embassy::enet::EnetRunner<'static>,
) {
    let mut controller = esp_radio::wifi::WifiController::new(
        wifi,
        esp_radio::wifi::ControllerConfig::default()
            .with_tx_queue_size(crate::config::WIFI_TX_QUEUE_SIZE)
            .with_sta_disconnected_pm(false),
    )
    .expect("Failed to create Wi-Fi controller");
    controller
        .set_power_saving(esp_radio::wifi::PowerSaveMode::None)
        .expect("Failed to disable Wi-Fi power saving");
    controller
        .set_max_tx_power(80)
        .expect("Failed to set Wi-Fi transmit power");

    let (iface, runner) =
        rs_matter_embassy::enet::create_enet_stack(legacy_driver, pool, storage, seed)
            .expect("Failed to create embassy-net stack");
    if let Some(valid_hostname) = edf_matter::sanitize_dhcp_hostname(hostname) {
        let _ = iface.stack().set_hostname(valid_hostname);
    }

    (controller, iface, runner)
}

#[allow(clippy::too_many_arguments)]
pub async fn run_esp_preexisting_stack<'a, const BUMP_SIZE: usize, C, H, S, const KB: usize, M>(
    wifi_controller: esp_radio::wifi::WifiController<'static>,
    bt: esp_hal::peripherals::BT<'static>,
    enet_iface: rs_matter_embassy::enet::net::iface::Iface<'static>,
    enet_buffers: EnetMatterBuffers,
    stack: &'a intercom_adapter_matter::MatterStackStorage<BUMP_SIZE>,
    weak_rand: C::WeakRand<'a>,
    is_commissioned: bool,
    crypto: &'a C,
    handler: (rs_matter::dm::Node<'a>, H),
    kv: rs_matter::dm::persist::SharedKvBlobStore<'a, S, KB>,
    monitor: M,
) where
    C: rs_matter::crypto::Crypto,
    H: rs_matter::dm::AsyncHandler,
    S: rs_matter::persist::KvBlobStore,
    M: rs_matter_embassy::stack::UserTask,
{
    let net_stack =
        edf_matter::TimedNetStack::new(rs_matter_embassy::enet::EnetStack::new_with_tcp(
            enet_iface,
            enet_buffers.tcp_buffers,
            enet_buffers.matter_tcp_buffers,
            enet_buffers.tcp_config,
        ));
    let netif = rs_matter_embassy::enet::EnetNetif::new(
        enet_iface,
        rs_matter_embassy::matter::dm::clusters::gen_diag::InterfaceTypeEnum::WiFi,
    );
    let net_ctl = rs_matter_embassy::wifi::esp::EspWifiController::new(wifi_controller);
    // Join the strongest access point. The default takes the first one that answers.
    let net_ctl = net_ctl.with_wifi_config(
        rs_matter_embassy::wireless::esp::WifiConfig::new()
            .with_scan_method(rs_matter_embassy::wireless::esp::ScanMethod::AllChannels)
            .with_failure_retry_cnt(3),
    );
    let net_ctl = intercom_adapter_matter::TimedNetCtl::new(net_ctl);
    let mdns = rs_matter_embassy::matter::transport::network::mdns::builtin::BuiltinMdns::new();
    let gatt = rs_matter_embassy::wireless::esp::EspGattPeripheral::new(
        bt,
        Some(weak_rand),
        enet_buffers.btp_gatt,
    );
    let wireless = rs_matter_embassy::stack::wireless::PreexistingWireless::new(
        net_stack, netif, net_ctl, mdns, gatt,
    );

    match intercom_adapter_matter::commissioning::select_wireless_boot_mode(is_commissioned) {
        intercom_adapter_matter::commissioning::WirelessBootMode::OperationalWifiOnly => {
            log::info!("Commissioned fabric present -> starting Wi-Fi-only operational stack");
            stack
                .run_wifi_oper(wireless, crypto, handler, kv, monitor)
                .await
                .expect("Matter operational Wi-Fi stack fatal error");
        }
        intercom_adapter_matter::commissioning::WirelessBootMode::BleWifiCoex => {
            log::info!("Uncommissioned -> starting concurrent BLE + Wi-Fi commissioning");
            stack
                .run_wifi(wireless, crypto, handler, kv, monitor)
                .await
                .expect("Matter coex stack fatal error");
        }
    }
}
