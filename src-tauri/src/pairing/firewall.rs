//! Firewall helper commands.
//!
//! Detects active Linux firewall managers (ufw, firewalld, nftables)
//! and provides the exact commands to permit Padly UDP port (47820) and mDNS (5353/udp).
//! Never modifies firewall rules automatically.

use std::process::Command;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FirewallKind {
    Ufw,
    Firewalld,
    Nftables,
    WindowsFirewall,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRecommendation {
    pub firewall: FirewallKind,
    pub description: String,
    pub commands: Vec<String>,
}

/// Detects system firewall and generates recommendation with exact commands.
pub fn detect_firewall_commands(udp_port: u16) -> FirewallRecommendation {
    #[cfg(target_os = "windows")]
    {
        return FirewallRecommendation {
            firewall: FirewallKind::WindowsFirewall,
            description: "Windows Defender Firewall detected".into(),
            commands: vec![
                format!(
                    "netsh advfirewall firewall add rule name=\"Padly Gamepad UDP\" dir=in action=allow protocol=UDP localport={}",
                    udp_port
                ),
                format!(
                    "netsh advfirewall firewall add rule name=\"Padly Gamepad TCP\" dir=in action=allow protocol=TCP localport={}",
                    udp_port + 1
                ),
                "netsh advfirewall firewall add rule name=\"Padly mDNS Discovery\" dir=in action=allow protocol=UDP localport=5353".into(),
            ],
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        // 1. Check ufw
        if which_cmd("ufw") && is_systemd_or_cmd_active("ufw") {
            return FirewallRecommendation {
                firewall: FirewallKind::Ufw,
                description: "UFW (Uncomplicated Firewall) detected".into(),
                commands: vec![
                    format!("sudo ufw allow {}/udp comment 'Padly Gamepad UDP'", udp_port),
                    "sudo ufw allow 5353/udp comment 'mDNS Discovery'".into(),
                    "sudo ufw reload".into(),
                ],
            };
        }

        // 2. Check firewalld
        if which_cmd("firewall-cmd") && is_systemd_or_cmd_active("firewalld") {
            return FirewallRecommendation {
                firewall: FirewallKind::Firewalld,
                description: "firewalld detected".into(),
                commands: vec![
                    format!("sudo firewall-cmd --permanent --add-port={}/udp", udp_port),
                    "sudo firewall-cmd --permanent --add-service=mdns".into(),
                    "sudo firewall-cmd --reload".into(),
                ],
            };
        }

        // 3. Check nftables
        if which_cmd("nft") {
            return FirewallRecommendation {
                firewall: FirewallKind::Nftables,
                description: "nftables detected".into(),
                commands: vec![
                    format!("sudo nft add rule inet filter input udp dport {} accept", udp_port),
                    "sudo nft add rule inet filter input udp dport 5353 accept".into(),
                ],
            };
        }

        FirewallRecommendation {
            firewall: FirewallKind::None,
            description: "No active firewall detected or rules manage manually".into(),
            commands: vec![
                format!("# Ensure inbound UDP {} and UDP 5353 are allowed through your network firewall.", udp_port),
            ],
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn which_cmd(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn is_systemd_or_cmd_active(service: &str) -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", service])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_firewall_detection_not_empty() {
        let rec = detect_firewall_commands(47820);
        assert!(!rec.commands.is_empty());
        assert!(rec.commands[0].contains("47820"));
    }
}
