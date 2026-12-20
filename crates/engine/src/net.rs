//! Netzwerk-Schnittstellen, z. B. um alle Downloads an einen VPN-Adapter zu binden
//! (wie die Option "Netzwerkschnittstelle" in qBittorrent).

use std::net::IpAddr;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Serialize;

/// Adresse, die es nie gibt (TEST-NET-1, RFC 5737): daran gebunden kommt keine Verbindung
/// zustande.
pub const BLOCKED: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

/// Namensaufloesung nur, solange es die gebundene Adresse gibt. Sonst ginge nach einem
/// VPN-Abbruch noch der Name der Seite an den DNS-Server der normalen Leitung.
#[derive(Clone, Copy, Debug)]
pub struct BoundDns(pub IpAddr);

impl BoundDns {
    pub async fn lookup(self, host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        if !present(self.0, &if_addrs::get_if_addrs()?) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrNotAvailable,
                "Netzwerkschnittstelle ist nicht verbunden",
            ));
        }
        Ok(tokio::net::lookup_host((host, 0)).await?.collect())
    }
}

impl Resolve for BoundDns {
    fn resolve(&self, name: Name) -> Resolving {
        let me = *self;
        Box::pin(async move {
            let found = me.lookup(name.as_str()).await?;
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Gibt es die Adresse gerade auf einem verbundenen Adapter? Windows listet getrennte
/// Adapter samt Adresse weiter auf.
fn present(ip: IpAddr, all: &[if_addrs::Interface]) -> bool {
    ip.is_loopback() || (ip != BLOCKED && all.iter().any(|a| a.ip() == ip && a.is_oper_up()))
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NetInterface {
    /// Anzeigename, unter Windows der Adaptername (z. B. "Ethernet", "Mullvad").
    pub name: String,
    pub ips: Vec<IpAddr>,
}

/// Alle verbundenen Schnittstellen mit Adresse, ohne Loopback. Gleichnamige werden zusammengefasst.
pub fn interfaces() -> Vec<NetInterface> {
    group(if_addrs::get_if_addrs().unwrap_or_default())
}

fn group(all: Vec<if_addrs::Interface>) -> Vec<NetInterface> {
    let mut out: Vec<NetInterface> = Vec::new();
    for a in all {
        let ip = a.ip();
        if ip.is_loopback() || !a.is_oper_up() {
            continue;
        }
        match out.iter_mut().find(|i| i.name == a.name) {
            Some(i) => {
                if !i.ips.contains(&ip) {
                    i.ips.push(ip);
                }
            }
            None => out.push(NetInterface { name: a.name.clone(), ips: vec![ip] }),
        }
    }
    out
}

/// Aktuelle Adresse einer Schnittstelle. IPv4 bevorzugt, weil die meisten Server und VPNs
/// darueber laufen. `None`, wenn es sie (gerade) nicht gibt, z. B. VPN getrennt.
pub fn resolve(name: &str) -> Option<IpAddr> {
    let i = interfaces().into_iter().find(|i| i.name == name)?;
    i.ips.iter().copied().find(IpAddr::is_ipv4).or_else(|| i.ips.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Interface};

    fn adapter(name: &str, ip: [u8; 4], oper_status: IfOperStatus) -> Interface {
        let addr = Ifv4Addr { ip: ip.into(), netmask: [255, 255, 255, 0].into(), prefixlen: 24, broadcast: None };
        Interface {
            name: name.into(),
            addr: IfAddr::V4(addr),
            index: None,
            oper_status,
            is_p2p: false,
            mac_addr: None,
            #[cfg(windows)]
            adapter_name: String::new(),
        }
    }

    /// Windows fuehrt getrennte Adapter samt Adresse weiter: VPN aus, Adapter noch gelistet.
    #[test]
    fn getrennte_adapter_gelten_als_nicht_verbunden() {
        let (up, down) = ([10, 0, 0, 2], [10, 0, 0, 3]);
        let mut all = vec![adapter("Ethernet", up, IfOperStatus::Up)];
        for s in [IfOperStatus::Down, IfOperStatus::NotPresent, IfOperStatus::LowerLayerDown, IfOperStatus::Dormant] {
            all.push(adapter("VPN", down, s));
        }
        assert_eq!(group(all.clone()), [NetInterface { name: "Ethernet".into(), ips: vec![up.into()] }]);
        assert!(present(up.into(), &all));
        assert!(!present(down.into(), &all));
        assert!(present([127, 0, 0, 1].into(), &[]));
    }

    #[test]
    fn sperradresse_gilt_nie_als_vorhanden() {
        assert!(!present(BLOCKED, &[adapter("Labor", [192, 0, 2, 1], IfOperStatus::Up)]));
    }
}
