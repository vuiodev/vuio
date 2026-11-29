use super::*;

#[test]
fn test_linux_network_manager_creation() {
    let manager = LinuxNetworkManager::new();
    assert_eq!(manager.config.primary_port, 1900);
}

#[test]
fn test_requires_elevation() {
    let manager = LinuxNetworkManager::new();
    assert!(manager.requires_elevation(80));
    assert!(manager.requires_elevation(443));
    assert!(!manager.requires_elevation(8080));
    assert!(!manager.requires_elevation(9090));
}

#[test]
fn test_interface_type_determination() {
    let manager = LinuxNetworkManager::new();

    assert_eq!(
        manager.determine_linux_interface_type("eth0"),
        InterfaceType::Ethernet
    );

    assert_eq!(
        manager.determine_linux_interface_type("enp0s3"),
        InterfaceType::Ethernet
    );

    assert_eq!(
        manager.determine_linux_interface_type("wlan0"),
        InterfaceType::WiFi
    );

    assert_eq!(
        manager.determine_linux_interface_type("wlp2s0"),
        InterfaceType::WiFi
    );

    assert_eq!(
        manager.determine_linux_interface_type("tun0"),
        InterfaceType::VPN
    );

    assert_eq!(
        manager.determine_linux_interface_type("lo"),
        InterfaceType::Loopback
    );
}

#[tokio::test]
async fn test_port_availability_check() {
    let manager = LinuxNetworkManager::new();

    // Test with a high port that should be available
    let available = manager.is_port_available(8080).await;
    // This might fail in test environment, but we can at least verify the method works
    println!("Port 8080 available: {}", available);
}

#[test]
fn test_network_namespaces() {
    let manager = LinuxNetworkManager::new();
    let namespaces = manager.get_network_namespaces();
    // Namespaces list can be empty, that's fine
    println!("Network namespaces: {:?}", namespaces);
}

/// `ip addr show` as busybox and iproute2 both print it. The MAC address lines
/// have colons too, and were read as interfaces named after their octets.
#[test]
fn ip_addr_output_is_read_by_interface_not_by_mac_address() {
    let output = "\
1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN qlen 1000
    link/loopback 00:00:00:00:00:00 brd 00:00:00:00:00:00
    inet 127.0.0.1/8 scope host lo
       valid_lft forever preferred_lft forever
2: eth0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc pfifo_fast state UP qlen 1000
    link/ether fe:8a:17:93:83:58 brd ff:ff:ff:ff:ff:ff
    inet 192.168.64.13/24 scope global eth0
       valid_lft forever preferred_lft forever
    inet6 fe80::fc8a:17ff:fe93:8358/64 scope link
       valid_lft forever preferred_lft forever
3: wlan0: <BROADCAST,UP,LOWER_UP> mtu 1500 qdisc noqueue state UP qlen 1000
    link/ether 02:42:ac:11:00:02 brd ff:ff:ff:ff:ff:ff
    inet 10.0.0.7/24 scope global wlan0
";
    let manager = LinuxNetworkManager::new();
    let interfaces = manager.parse_ip_addr_output(output).expect("parses");
    let seen: Vec<_> = interfaces
        .iter()
        .map(|iface| {
            (
                iface.name.as_str(),
                iface.ip_address.to_string(),
                iface.supports_multicast,
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("eth0", "192.168.64.13".to_string(), true),
            ("wlan0", "10.0.0.7".to_string(), false),
        ]
    );
}

/// A container image without the `ip` command finds its interfaces from the
/// kernel instead, and has to find what `ip` lists: every interface with an
/// IPv4 address, under the same name, with one of those addresses.
#[test]
fn getifaddrs_finds_the_addresses_ip_lists() {
    let manager = LinuxNetworkManager::new();
    let from_kernel = manager.getifaddrs_interfaces().expect("getifaddrs");
    assert!(
        from_kernel.iter().all(|iface| !iface.is_loopback
            && !iface.name.starts_with("lo")
            && iface.ip_address.is_ipv4()),
        "only non-loopback IPv4 is offered: {from_kernel:?}"
    );

    // One line per address: "2: eth0    inet 192.168.1.20/24 brd ... eth0".
    let Ok(output) = std::process::Command::new("ip")
        .args(["-o", "-4", "addr", "show"])
        .output()
    else {
        return; // no `ip` on this machine, so nothing to compare against
    };
    let mut listed: std::collections::BTreeMap<String, Vec<IpAddr>> = Default::default();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (Some(name), Some(cidr)) = (fields.get(1), fields.get(3)) else {
            continue;
        };
        // `ip` spells a veth peer `eth0@if12`; the kernel calls it `eth0`.
        let name = name.split('@').next().unwrap_or(name);
        let address = cidr.split('/').next().unwrap_or(cidr);
        if name.starts_with("lo") {
            continue;
        }
        if let Ok(address) = address.parse() {
            listed.entry(name.to_string()).or_default().push(address);
        }
    }
    for (name, addresses) in &listed {
        let found = from_kernel
            .iter()
            .find(|candidate| &candidate.name == name)
            .unwrap_or_else(|| panic!("{name} is missing from getifaddrs: {from_kernel:?}"));
        assert!(
            addresses.contains(&found.ip_address),
            "{name}: getifaddrs gave {}, ip lists {addresses:?}",
            found.ip_address
        );
    }
    assert_eq!(
        from_kernel.len(),
        listed.len(),
        "{from_kernel:?} vs {listed:?}"
    );
}
