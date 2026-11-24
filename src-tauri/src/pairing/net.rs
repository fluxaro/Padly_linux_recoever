//! Network interface enumeration and default route detection.
//!
//! Identifies Wi-Fi, Ethernet, and USB tethering interfaces (e.g. `usb0`, `rndis*`, `enx*`),
//! finding the default IPv4 route to recommend to the user for QR code generation.

use std::fs;
use std::net::Ipv4Addr;
use std::process::Command;
use serde::{Deserialize, Serialize};

/// Information about an active network interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub name: String,
    pub ip: Ipv4Addr,
    pub is_default: bool,
    pub kind: InterfaceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterfaceKind {
    WiFi,
    Ethernet,
    UsbTethering,
    Loopback,
    Other,
}

impl InterfaceKind {
    pub fn from_name(name: &str) -> Self {
        if name == "lo" {
            Self::Loopback
        } else if name.starts_with("wl") {
            Self::WiFi
        } else if name.starts_with("usb") || name.starts_with("rndis") || name.starts_with("enx") {
            Self::UsbTethering
        } else if name.starts_with("eth") || name.starts_with("en") {
            Self::Ethernet
        } else {
            Self::Other
        }
    }
}

/// Enumerate all active IPv4 interfaces and mark the default route interface.
pub fn get_network_interfaces() -> Vec<NetworkInterface> {
    let default_dev = get_default_route_device();
    let mut interfaces = Vec::new();

    // Query `ip -4 addr show`
    if let Ok(output) = Command::new("ip").args(["-4", "addr", "show"]).output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        interfaces = parse_ip_addr_show(&text, default_dev.as_deref());
    }

    // Fallback: check localhost if empty
    if interfaces.is_empty() {
        interfaces.push(NetworkInterface {
            name: "lo".to_string(),
            ip: Ipv4Addr::new(127, 0, 0, 1),
            is_default: true,
            kind: InterfaceKind::Loopback,
        });
    }

    interfaces
}

/// Parses output from `ip -4 addr show`.
pub fn parse_ip_addr_show(output: &str, default_dev: Option<&str>) -> Vec<NetworkInterface> {
    let mut results = Vec::new();
    let mut current_name = String::new();

    for line in output.lines() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && line.contains(':') {
            // Header line e.g.: "2: wlp0s20f3: <BROADCAST,...> ..."
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 2 {
                current_name = parts[1].trim().to_string();
            }
        } else if trimmed.starts_with("inet ") {
            // Inet line e.g.: "inet 192.168.100.129/24 brd ... scope global dynamic wlp0s20f3"
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            if tokens.len() >= 2 {
                let cidr = tokens[1];
                let ip_str = cidr.split('/').next().unwrap_or("");
                if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
                    let dev_name = if tokens.len() >= 7 && !tokens.last().unwrap().is_empty() {
                        *tokens.last().unwrap()
                    } else {
                        current_name.as_str()
                    };

                    let is_default = default_dev.is_some_and(|d| d == dev_name);
                    let kind = InterfaceKind::from_name(dev_name);

                    results.push(NetworkInterface {
                        name: dev_name.to_string(),
                        ip,
                        is_default,
                        kind,
                    });
                }
            }
        }
    }

    results
}

/// Determines the network interface name used for the default gateway route.
pub fn get_default_route_device() -> Option<String> {
    // 1. Try reading /proc/net/route
    if let Ok(content) = fs::read_to_string("/proc/net/route") {
        for line in content.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 2 && fields[1] == "00000000" {
                return Some(fields[0].to_string());
            }
        }
    }

    // 2. Fallback: run `ip -4 route show default`
    if let Ok(output) = Command::new("ip").args(["-4", "route", "show", "default"]).output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        let tokens: Vec<&str> = text.split_whitespace().collect();
        for i in 0..tokens.len() {
            if tokens[i] == "dev" && i + 1 < tokens.len() {
                return Some(tokens[i + 1].to_string());
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ip_addr_output() {
        let sample = r#"
1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN group default qlen 1000
    inet 127.0.0.1/8 scope host lo
       valid_lft forever preferred_lft forever
2: wlp0s20f3: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc noqueue state UP group default qlen 1000
    inet 192.168.100.129/24 brd 192.168.100.255 scope global dynamic noprefixroute wlp0s20f3
       valid_lft 41926sec preferred_lft 41926sec
3: usb0: <BROADCAST,MULTICAST> mtu 1500 qdisc noop state DOWN group default qlen 1000
    inet 192.168.42.10/24 brd 192.168.42.255 scope global usb0
"#;

        let interfaces = parse_ip_addr_show(sample, Some("wlp0s20f3"));
        assert_eq!(interfaces.len(), 3);

        assert_eq!(interfaces[0].name, "lo");
        assert_eq!(interfaces[0].ip, Ipv4Addr::new(127, 0, 0, 1));
        assert!(!interfaces[0].is_default);

        assert_eq!(interfaces[1].name, "wlp0s20f3");
        assert_eq!(interfaces[1].ip, Ipv4Addr::new(192, 168, 100, 129));
        assert!(interfaces[1].is_default);
        assert_eq!(interfaces[1].kind, InterfaceKind::WiFi);

        assert_eq!(interfaces[2].name, "usb0");
        assert_eq!(interfaces[2].kind, InterfaceKind::UsbTethering);
    }
}
