//! This computer on its networks: the addresses a phone can reach, and who may talk to us.
use crate::api::Address;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// An IPv4 address of this computer, with what tells whether a phone can reach it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    ip: Ipv4Addr,
    interface: String,
    /// A network card, as opposed to a VPN, a bridge, a virtual machine's network…
    hardware: bool,
    /// The interface leads to a router: how preferred that route is, the lowest first.
    gateway: Option<u32>,
}

/// The addresses a phone may reach, the most likely one first.
pub fn addresses() -> Vec<Address> {
    sorted(candidates())
}

/// Network cards with a router come first (the Wi-Fi or the cable everything goes through), then
/// the ones without (this computer's own hotspot). A virtual interface is only kept, last, when
/// it has a router: it may be the bridge a card is plugged into. WSL, Docker, most VPNs do not.
fn sorted(mut candidates: Vec<Candidate>) -> Vec<Address> {
    candidates.retain(|c| c.ip.is_private() && (c.hardware || c.gateway.is_some()));
    candidates.sort_by_key(|c| (!c.hardware, c.gateway.is_none(), c.gateway));
    let address = |c: Candidate| Address {
        ip: c.ip.into(),
        interface: c.interface,
    };
    candidates.into_iter().map(address).collect()
}

/// Only the local network may talk to us (and this computer): never the internet, were the port
/// opened on the router.
pub fn is_local(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(_) => false,
    }
}

/// The `Host` a browser sends to reach `local` by its address.
pub fn is_own_address(host: &str, local: SocketAddr) -> bool {
    match host.parse::<SocketAddr>() {
        Ok(address) => address == local,
        // Port 80 is not written.
        Err(_) => local.port() == 80 && host.parse() == Ok(local.ip()),
    }
}

/// `ip` or a name with `port`, as a browser writes it.
pub fn host(name: impl std::fmt::Display, port: u16) -> String {
    match port {
        80 => name.to_string(),
        port => format!("{name}:{port}"),
    }
}

/// Where the guests of a party go, at our address as [`host`] writes it. After the #: a browser
/// keeps it for itself, no request and no log ever holds it.
pub fn party_url(host: impl std::fmt::Display, code: &str) -> String {
    format!("http://{host}{}#{code}", crate::assets::PARTY)
}

#[cfg(windows)]
fn candidates() -> Vec<Candidate> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IF_TYPE_ETHERNET_CSMACD,
        IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    /// SAFETY: `text` is null or a null-terminated wide string.
    unsafe fn wide(text: *const u16) -> String {
        if text.is_null() {
            return String::new();
        }
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
    }

    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024_u32;
    let mut found = Vec::new();
    // The list may grow between two calls: a few tries.
    for _ in 0..4 {
        // u64s, for the alignment of the structures.
        let mut buffer = vec![0_u64; (size as usize).div_ceil(8)];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `first` points at `size` writable bytes, which outlive every use of the list.
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                flags,
                std::ptr::null_mut(),
                first,
                &mut size,
            )
        };
        if status == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if status != NO_ERROR {
            tracing::warn!(status, "cannot list the network interfaces");
            break;
        }
        let mut next = first.cast_const();
        // SAFETY: Windows filled `buffer` with linked lists that end with a null pointer, and
        // asked for IPv4 only, every address is a SOCKADDR_IN.
        while let Some(adapter) = unsafe { next.as_ref() } {
            next = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp {
                continue;
            }
            let (interface, description) =
                unsafe { (wide(adapter.FriendlyName), wide(adapter.Description)) };
            let card = matches!(adapter.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211);
            let hardware = card && !is_virtual(&description) && !is_virtual(&interface);
            let gateway = (!adapter.FirstGatewayAddress.is_null()).then_some(adapter.Ipv4Metric);
            let mut unicast = adapter.FirstUnicastAddress.cast_const();
            while let Some(address) = unsafe { unicast.as_ref() } {
                unicast = address.Next;
                let socket = address.Address.lpSockaddr.cast::<SOCKADDR_IN>();
                let Some(socket) = (unsafe { socket.as_ref() }) else {
                    continue;
                };
                if socket.sin_family != AF_INET {
                    continue;
                }
                found.push(Candidate {
                    // In network order: the bytes are in the order they are written.
                    ip: unsafe { socket.sin_addr.S_un.S_addr }.to_ne_bytes().into(),
                    interface: interface.clone(),
                    hardware,
                    gateway,
                });
            }
        }
        break;
    }
    found
}

/// Told by its name: Windows calls many of these plain Ethernet cards.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_virtual(name: &str) -> bool {
    let name = name.to_lowercase();
    // The hotspot of Windows: phones do connect to it.
    if name.contains("wi-fi direct") {
        return false;
    }
    [
        "virtual",
        "vethernet",
        "hyper-v",
        "vmware",
        "docker",
        "wsl",
        "tap-",
        "tap adapter",
        "tunnel",
        "wintun",
        "wireguard",
        "vpn",
        "nordlynx",
        "tailscale",
        "zerotier",
        "hamachi",
        "anyconnect",
        "fortinet",
        "bluetooth",
        "loopback",
    ]
    .iter()
    .any(|word| name.contains(word))
}

#[cfg(not(windows))]
fn candidates() -> Vec<Candidate> {
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let interfaces = if_addrs::get_if_addrs().unwrap_or_else(|error| {
        tracing::warn!(%error, "cannot list the network interfaces");
        Vec::new()
    });
    let up = interfaces.into_iter().filter(|i| i.is_oper_up());
    up.filter_map(|i| match i.ip() {
        IpAddr::V4(ip) => Some(Candidate {
            ip,
            hardware: std::path::Path::new("/sys/class/net")
                .join(&i.name)
                .join("device")
                .exists(),
            gateway: gateway(&routes, &i.name),
            interface: i.name,
        }),
        IpAddr::V6(_) => None,
    })
    .collect()
}

/// The metric of the default route through `interface`, in the text of `/proc/net/route`. A VPN's
/// has no router: it does not count.
#[cfg_attr(windows, allow(dead_code))]
fn gateway(routes: &str, interface: &str) -> Option<u32> {
    let route = |line: &str| {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [name, "00000000", router, _, _, _, metric, "00000000", ..] = fields[..] else {
            return None;
        };
        (name == interface && router != "00000000").then(|| metric.parse().unwrap_or(u32::MAX))
    };
    routes.lines().filter_map(route).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(ip: [u8; 4], name: &str, hardware: bool, gateway: Option<u32>) -> Candidate {
        Candidate {
            ip: ip.into(),
            interface: name.into(),
            hardware,
            gateway,
        }
    }

    #[test]
    fn the_address_a_phone_can_reach_comes_first() {
        let found = sorted(vec![
            candidate([127, 0, 0, 1], "lo", false, None),
            candidate([172, 21, 80, 1], "vEthernet (WSL)", false, None),
            candidate([172, 17, 0, 1], "docker0", false, None),
            candidate([10, 8, 0, 2], "tun0", false, Some(1)),
            candidate([192, 168, 137, 1], "Hotspot", true, None),
            candidate([169, 254, 3, 4], "Ethernet 2", true, None),
            candidate([192, 168, 1, 21], "Wi-Fi", true, Some(50)),
            candidate([192, 168, 1, 20], "Ethernet", true, Some(25)),
            candidate([82, 64, 1, 2], "Internet", true, Some(5)),
        ]);
        let names: Vec<_> = found.iter().map(|a| a.interface.as_str()).collect();
        assert_eq!(names, ["Ethernet", "Wi-Fi", "Hotspot", "tun0"]);
    }

    #[test]
    fn a_bridge_is_better_than_nothing() {
        let bridge = candidate([192, 168, 1, 9], "br0", false, Some(0));
        assert_eq!(sorted(vec![bridge]).len(), 1);
        assert!(sorted(vec![candidate([172, 17, 0, 1], "docker0", false, None)]).is_empty());
    }

    #[test]
    fn virtual_interfaces_are_told_by_name() {
        for name in [
            "Hyper-V Virtual Ethernet Adapter",
            "ZeroTier Virtual Port",
            "TAP-Windows Adapter V9",
            "WireGuard Tunnel",
        ] {
            assert!(is_virtual(name), "{name}");
        }
        for name in [
            "Realtek PCIe GbE Family Controller",
            "MediaTek Wi-Fi 6E MT7922 (RZ616) 160MHz Wireless LAN Card",
            "Microsoft Wi-Fi Direct Virtual Adapter #2",
        ] {
            assert!(!is_virtual(name), "{name}");
        }
    }

    #[test]
    fn default_routes_are_read() {
        let routes = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\n\
            wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
            tun0\t00000000\t00000000\t0001\t0\t0\t50\t00000000\t0\t0\t0\n\
            wlan0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        assert_eq!(gateway(routes, "wlan0"), Some(600));
        assert_eq!(gateway(routes, "tun0"), None);
        assert_eq!(gateway("", "wlan0"), None);
    }

    #[test]
    fn only_the_local_network_is_local() {
        for ip in [
            "192.168.1.7",
            "10.0.0.3",
            "172.31.0.1",
            "169.254.9.9",
            "127.0.0.1",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "2001:db8::1",
            "::1",
        ] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn an_address_is_only_itself() {
        let local = "192.168.1.20:47800".parse().unwrap();
        assert!(is_own_address("192.168.1.20:47800", local));
        for host in [
            "evil.example:47800",
            "localhost:47800",
            "192.168.1.20",
            "192.168.1.20:80",
            "192.168.1.21:47800",
            "",
        ] {
            assert!(!is_own_address(host, local), "{host}");
        }
        assert!(is_own_address(
            "192.168.1.20",
            "192.168.1.20:80".parse().unwrap()
        ));
    }

    #[test]
    fn this_computer_can_be_asked() {
        for address in addresses() {
            assert!(matches!(address.ip, IpAddr::V4(ip) if ip.is_private()));
        }
    }
}
