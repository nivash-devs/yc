//! If the internet costs money by the gigabyte, so that nothing big is loaded without asking.
use std::net::{IpAddr, UdpSocket};

/// Mobile data, or the hotspot of a phone. If that can't be told it counts as normal internet.
pub fn is_metered() -> bool {
    says_system() || own_address().is_some_and(is_hotspot)
}

/// Nothing is sent, the system only picks the way it would go.
fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// The addresses an iPhone and older Android phones always give out.
fn is_hotspot(address: IpAddr) -> bool {
    let IpAddr::V4(address) = address else { return false };
    matches!(address.octets(), [172, 20, 10, 0..16] | [192, 168, 43, _])
}

#[cfg(windows)]
fn says_system() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let cost = || NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost();
    cost().is_ok_and(|c| {
        let kind = c.NetworkCostType().unwrap_or(NetworkCostType::Unknown);
        [NetworkCostType::Fixed, NetworkCostType::Variable].contains(&kind) || c.Roaming().unwrap_or(false)
    })
}

#[cfg(not(windows))]
fn says_system() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_is_known_by_its_address() {
        for (address, is_phone) in
            [("172.20.10.4", true), ("192.168.43.17", true), ("192.168.1.17", false), ("172.20.11.4", false), ("::1", false)]
        {
            assert_eq!(is_hotspot(address.parse().unwrap()), is_phone, "{address}");
        }
    }
}
