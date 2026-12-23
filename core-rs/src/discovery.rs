use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DISCOVERY_UDP_PORT: u16 = 45821;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredPeer {
    pub rotating_id: String,
    pub device_id: String,
    pub display_name: String,
    pub device_type: String,
    pub ip: String,
    pub port: u16,
    pub protocol_generation: u32,
    pub rssi_or_note: String,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiInfo {
    pub connected: bool,
    pub ssid: Option<String>,
    pub radio_type: Option<String>,
    pub band: Option<String>,
    pub signal_pct: Option<u8>,
    pub rx_mbps: Option<f64>,
    pub tx_mbps: Option<f64>,
    pub raw_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub ip: String,
    pub kind: String, // "Wi-Fi", "Ethernet", "USB/Tether", "VPN", "Loopback"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearbyHint {
    pub label: String,
    pub source: String, // "LAN ARP" | "Bluetooth"
    pub address: String,
    pub status: String, // Always "Nearby hint — not Ready"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryReport {
    pub scanned_at: String,
    pub wifi: WifiInfo,
    pub interfaces: Vec<NetworkInterfaceInfo>,
    pub oconnect_peers: Vec<DiscoveredPeer>,
    pub nearby_hints: Vec<NearbyHint>,
}

struct PeerEntry {
    peer: DiscoveredPeer,
    seen: Instant,
}

#[derive(Clone, Default)]
pub struct DiscoveryRegistry {
    peers: Arc<Mutex<HashMap<String, PeerEntry>>>,
}

impl DiscoveryRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, peer: DiscoveredPeer) {
        let mut map = self.peers.lock().unwrap();
        map.insert(
            peer.device_id.clone(),
            PeerEntry {
                peer,
                seen: Instant::now(),
            },
        );
        map.retain(|_, e| e.seen.elapsed() < Duration::from_secs(45));
    }

    pub fn list(&self) -> Vec<DiscoveredPeer> {
        let mut map = self.peers.lock().unwrap();
        map.retain(|_, e| e.seen.elapsed() < Duration::from_secs(45));
        map.values().map(|e| e.peer.clone()).collect()
    }
}

#[derive(Serialize, Deserialize)]
struct BeaconPacket {
    magic: String,
    device_id: String,
    rotating_id: String,
    display_name: String,
    device_type: String,
    port: u16,
    protocol_generation: u32,
}

/// Real UDP multicast/broadcast LAN discovery for O-Connect peers.
pub fn spawn_udp_discovery(
    registry: DiscoveryRegistry,
    local_device_id: String,
    display_name: String,
    device_type: String,
    http_port: u16,
    on_peer_cb: Arc<dyn Fn(DiscoveredPeer) + Send + Sync>,
) {
    // Listener thread
    let reg_listen = registry.clone();
    let self_id = local_device_id.clone();
    let cb = on_peer_cb.clone();
    std::thread::spawn(move || {
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DISCOVERY_UDP_PORT);
        let Ok(sock) = UdpSocket::bind(bind_addr) else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 2048];
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    if let Ok(pkt) = serde_json::from_slice::<BeaconPacket>(&buf[..n]) {
                        if pkt.magic != "OCONNECT-BEACON-V1" || pkt.device_id == self_id {
                            continue;
                        }
                        let peer = DiscoveredPeer {
                            rotating_id: pkt.rotating_id,
                            device_id: pkt.device_id,
                            display_name: pkt.display_name,
                            device_type: pkt.device_type,
                            ip: src.ip().to_string(),
                            port: pkt.port,
                            protocol_generation: pkt.protocol_generation,
                            rssi_or_note: "UDP LAN beacon".into(),
                            last_seen_at: Utc::now().to_rfc3339(),
                        };
                        reg_listen.record(peer.clone());
                        cb(peer);
                    }
                }
                Err(_) => continue,
            }
        }
    });

    // Broadcaster thread
    std::thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            return;
        };
        let _ = sock.set_broadcast(true);
        let target = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), DISCOVERY_UDP_PORT);
        let mut rotating_seed: u64 = rand::random();
        loop {
            rotating_seed = rotating_seed.wrapping_add(1);
            let pkt = BeaconPacket {
                magic: "OCONNECT-BEACON-V1".into(),
                device_id: local_device_id.clone(),
                rotating_id: format!("rot-{:08x}", (rotating_seed & 0xffff_ffff) as u32),
                display_name: display_name.clone(),
                device_type: device_type.clone(),
                port: http_port,
                protocol_generation: crate::models::CORE_PROTOCOL_GENERATION,
            };
            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                let _ = sock.send_to(&bytes, target);
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

pub fn list_network_interfaces() -> Vec<NetworkInterfaceInfo> {
    let mut out = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifaces {
            if !ip.is_ipv4() {
                continue;
            }
            let s = ip.to_string();
            let low = name.to_lowercase();
            let kind = if ip.is_loopback() {
                "Loopback"
            } else if low.contains("wi-fi") || low.contains("wifi") || low.contains("wlan") || low.contains("wireless") {
                "Wi-Fi"
            } else if low.contains("rndis") || low.contains("usb") || low.contains("ncm") || low.contains("tether") {
                "USB/Tether"
            } else if low.contains("tailscale") || low.contains("wireguard") || low.contains("vpn") || low.contains("tun") || low.contains("tap") {
                "VPN"
            } else {
                "Ethernet"
            };
            out.push(NetworkInterfaceInfo {
                name,
                ip: s,
                kind: kind.into(),
            });
        }
    }
    out
}

#[cfg(target_os = "windows")]
pub fn scan_wifi_info() -> WifiInfo {
    let out = std::process::Command::new("netsh")
        .args(["wlan", "show", "interfaces"])
        .output();
    let Ok(out) = out else {
        return WifiInfo {
            connected: false,
            ssid: None,
            radio_type: None,
            band: None,
            signal_pct: None,
            rx_mbps: None,
            tx_mbps: None,
            raw_note: Some("Unable to run netsh wlan".into()),
        };
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut ssid = None;
    let mut radio = None;
    let mut band = None;
    let mut signal = None;
    let mut rx = None;
    let mut tx = None;
    let mut connected = false;

    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_lowercase();
        let val = v.trim();
        match key.as_str() {
            "state" => connected = val.eq_ignore_ascii_case("connected"),
            "ssid" => {
                if !val.is_empty() {
                    ssid = Some(val.to_string());
                }
            }
            "radio type" => radio = Some(val.to_string()),
            "band" => band = Some(val.to_string()),
            "signal" => {
                signal = val.trim_end_matches('%').trim().parse::<u8>().ok();
            }
            "receive rate (mbps)" => rx = val.parse::<f64>().ok(),
            "transmit rate (mbps)" => tx = val.parse::<f64>().ok(),
            _ => {}
        }
    }

    WifiInfo {
        connected,
        ssid,
        radio_type: radio,
        band,
        signal_pct: signal,
        rx_mbps: rx,
        tx_mbps: tx,
        raw_note: if connected {
            None
        } else {
            Some("Wi-Fi interface disconnected or unavailable".into())
        },
    }
}

#[cfg(not(target_os = "windows"))]
pub fn scan_wifi_info() -> WifiInfo {
    WifiInfo {
        connected: false,
        ssid: None,
        radio_type: None,
        band: None,
        signal_pct: None,
        rx_mbps: None,
        tx_mbps: None,
        raw_note: Some("Wi-Fi scan supported on Windows hosts".into()),
    }
}

#[cfg(target_os = "windows")]
pub fn scan_nearby_hints() -> Vec<NearbyHint> {
    let mut hints = Vec::new();

    // 1. Real ARP neighbor table (dynamic/reachable LAN hosts)
    if let Ok(out) = std::process::Command::new("arp").args(["-a"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 && parts[2].eq_ignore_ascii_case("dynamic") {
                let ip = parts[0];
                let mac = parts[1];
                if ip.starts_with("224.") || ip.starts_with("239.") || ip.ends_with(".255") {
                    continue;
                }
                hints.push(NearbyHint {
                    label: format!("LAN Neighbor ({ip})"),
                    source: "LAN ARP".into(),
                    address: mac.to_string(),
                    status: "Nearby hint — not Ready".into(),
                });
                if hints.len() >= 12 {
                    break;
                }
            }
        }
    }

    // 2. Real Bluetooth present devices (read-only PnP query)
    let ps = "Get-PnpDevice -Class Bluetooth -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -and $_.FriendlyName -notmatch 'Enumerator|Adapter|Radio|Transport|Protocol|Service|Profile|Device Information|Generic|Battery' } | Select-Object -First 8 -ExpandProperty FriendlyName";
    if let Ok(out) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let name = line.trim();
            if !name.is_empty() {
                hints.push(NearbyHint {
                    label: name.to_string(),
                    source: "Bluetooth".into(),
                    address: "Paired/Present BT".into(),
                    status: "Nearby hint — not Ready".into(),
                });
            }
        }
    }

    hints
}

#[cfg(not(target_os = "windows"))]
pub fn scan_nearby_hints() -> Vec<NearbyHint> {
    Vec::new()
}

pub fn build_discovery_report(registry: &DiscoveryRegistry) -> DiscoveryReport {
    DiscoveryReport {
        scanned_at: Utc::now().to_rfc3339(),
        wifi: scan_wifi_info(),
        interfaces: list_network_interfaces(),
        oconnect_peers: registry.list(),
        nearby_hints: scan_nearby_hints(),
    }
}
