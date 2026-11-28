import React, { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { NetworkInterface, FirewallRecommendation, DiagnosticChecks, AppSettings, AdbStatus } from "../types";

interface ConnectionsProps {
  onShowToast: (msg: string) => void;
}

export const Connections: React.FC<ConnectionsProps> = ({ onShowToast }) => {
  const [interfaces, setInterfaces] = useState<NetworkInterface[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [firewall, setFirewall] = useState<FirewallRecommendation | null>(null);
  const [diagnostics, setDiagnostics] = useState<DiagnosticChecks | null>(null);
  const [adbStatus, setAdbStatus] = useState<AdbStatus | null>(null);

  useEffect(() => {
    invoke<NetworkInterface[]>("list_interfaces").then(setInterfaces).catch(console.error);
    invoke<AppSettings>("get_settings").then(setSettings).catch(console.error);
    invoke<FirewallRecommendation>("open_firewall_help").then(setFirewall).catch(console.error);
    invoke<DiagnosticChecks>("get_diagnostics").then(setDiagnostics).catch(console.error);

    const checkAdb = () => {
      invoke<AdbStatus>("get_adb_status").then(setAdbStatus).catch(console.error);
    };
    checkAdb();
    const interval = setInterval(checkAdb, 3000);
    return () => clearInterval(interval);
  }, []);

  const handleForceReverse = async () => {
    try {
      const res = await invoke<AdbStatus>("retry_adb_reverse");
      setAdbStatus(res);
      onShowToast("ADB reverse tunnel activated successfully!");
    } catch (e) {
      onShowToast(`ADB reverse failed: ${e}`);
    }
  };

  const copyAdbCommand = () => {
    const cmd = `adb reverse tcp:${settings?.tcp_port || 47821} tcp:${settings?.tcp_port || 47821}`;
    navigator.clipboard.writeText(cmd);
    onShowToast("ADB port-forward command copied!");
  };

  const copyFirewallCmd = (cmd: string) => {
    navigator.clipboard.writeText(cmd);
    onShowToast("Firewall command copied!");
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "24px" }}>
      <div>
        <h2 style={{ fontSize: "18px", fontWeight: "700" }}>Connection Transports & Networking</h2>
        <p style={{ fontSize: "13px", color: "var(--text-muted)", marginTop: "2px" }}>
          Configure Wi-Fi UDP receiver, low-latency USB tunneling, Bluetooth RFCOMM, and firewall rules.
        </p>
      </div>

      <div className="grid-3">
        {/* Wi-Fi UDP Transport */}
        <div className="card">
          <div className="card-title">
            <span>📶</span>
            <span>Wi-Fi (UDP)</span>
          </div>
          <div style={{ marginTop: "12px", display: "flex", flexDirection: "column", gap: "10px" }}>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--text-muted)", fontSize: "12px" }}>Listening Port:</span>
              <strong style={{ fontSize: "13px" }}>{settings?.udp_port || 47820} UDP</strong>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--text-muted)", fontSize: "12px" }}>mDNS Discovery:</span>
              <span style={{ color: "var(--success)", fontSize: "12px", fontWeight: 600 }}>Active (_padly._udp)</span>
            </div>
            <div style={{ fontSize: "12px", color: "var(--text-secondary)", marginTop: "4px" }}>
              Available Network Interfaces:
            </div>
            <div style={{ maxHeight: "100px", overflowY: "auto", display: "flex", flexDirection: "column", gap: "4px" }}>
              {interfaces.map((iface) => (
                <div
                  key={iface.name}
                  style={{
                    background: "var(--bg-input)",
                    padding: "6px 10px",
                    borderRadius: "var(--radius-sm)",
                    fontSize: "12px",
                    display: "flex",
                    justifyContent: "space-between",
                  }}
                >
                  <span>{iface.name}</span>
                  <span style={{ fontFamily: "monospace", color: "var(--accent)" }}>{iface.ip}</span>
                </div>
              ))}
            </div>
          </div>
        </div>

        {/* USB Transport */}
        <div className="card">
          <div className="card-title">
            <span>🔌</span>
            <span>USB Connection (TCP)</span>
          </div>
          <div style={{ marginTop: "12px", display: "flex", flexDirection: "column", gap: "10px" }}>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--text-muted)", fontSize: "12px" }}>Listening Port:</span>
              <strong style={{ fontSize: "13px" }}>127.0.0.1:{settings?.tcp_port || 47821} TCP</strong>
            </div>

            {/* Live ADB Watcher Status */}
            <div
              style={{
                background: "var(--bg-input)",
                padding: "8px 10px",
                borderRadius: "var(--radius-sm)",
                display: "flex",
                flexDirection: "column",
                gap: "4px",
                fontSize: "12px",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ color: "var(--text-muted)" }}>Auto-ADB Status:</span>
                {adbStatus?.reverseActive ? (
                  <span style={{ color: "var(--success)", fontWeight: 600 }}>● Active (0.1ms wire)</span>
                ) : adbStatus?.deviceConnected ? (
                  <span style={{ color: "var(--accent)", fontWeight: 600 }}>● Device Connected</span>
                ) : adbStatus?.available ? (
                  <span style={{ color: "var(--text-muted)" }}>Ready (No Device)</span>
                ) : (
                  <span style={{ color: "var(--danger)" }}>ADB Not Found</span>
                )}
              </div>
              {adbStatus?.deviceSerial && (
                <div style={{ fontSize: "11px", color: "var(--text-secondary)" }}>
                  Device: <span style={{ fontFamily: "monospace", color: "var(--accent)" }}>{adbStatus.deviceSerial}</span>
                </div>
              )}
              {adbStatus?.lastError && (
                <div style={{ fontSize: "11px", color: "var(--danger)" }}>
                  Error: {adbStatus.lastError}
                </div>
              )}
            </div>

            <div style={{ fontSize: "12px", color: "var(--text-secondary)" }}>
              Wired zero-jitter gameplay via ADB reverse port forwarding:
            </div>
            <div className="code-box" style={{ fontSize: "11px", padding: "8px 10px" }}>
              <span>adb reverse tcp:{settings?.tcp_port || 47821} tcp:{settings?.tcp_port || 47821}</span>
            </div>
            <div style={{ display: "flex", gap: "8px" }}>
              <button className="btn-secondary" style={{ flex: 1, padding: "6px 12px", fontSize: "12px" }} onClick={copyAdbCommand}>
                📋 Copy Command
              </button>
              <button
                className="btn-primary"
                style={{ flex: 1, padding: "6px 12px", fontSize: "12px" }}
                onClick={handleForceReverse}
                disabled={!adbStatus?.available}
              >
                🔄 Force Reverse
              </button>
            </div>
            <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>
              Also supports Android USB Ethernet / Tethering automatically.
            </div>
          </div>
        </div>

        {/* Bluetooth Adapter */}
        <div className="card">
          <div className="card-title">
            <span>📡</span>
            <span>Bluetooth (RFCOMM)</span>
          </div>
          <div style={{ marginTop: "12px", display: "flex", flexDirection: "column", gap: "10px" }}>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--text-muted)", fontSize: "12px" }}>Bluetooth Service:</span>
              <span
                style={{
                  fontSize: "12px",
                  fontWeight: 600,
                  color: diagnostics?.bluetooth_active ? "var(--success)" : "var(--danger)",
                }}
              >
                {diagnostics?.bluetooth_active ? "Active" : "Inactive / Missing"}
              </span>
            </div>
            <div style={{ fontSize: "12px", color: "var(--text-secondary)" }}>
              RFCOMM Bluetooth SPP channel for wireless controller input without Wi-Fi router.
            </div>
            <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>
              Pair phone with PC in OS Bluetooth settings first, then select Bluetooth transport.
            </div>
          </div>
        </div>
      </div>

      {/* Firewall Helper */}
      <div className="card">
        <div className="card-title">
          <span>🛡️</span>
          <span>Firewall Rules ({firewall?.detected || "Detecting..."})</span>
        </div>
        <p style={{ fontSize: "13px", color: "var(--text-secondary)", marginTop: "4px" }}>
          {firewall?.description || "If phone cannot discover or connect over Wi-Fi, ensure UDP port 47820 is permitted in your local firewall."}
        </p>

        {firewall && firewall.commands.length > 0 && (
          <div style={{ marginTop: "14px", display: "flex", flexDirection: "column", gap: "8px" }}>
            {firewall.commands.map((cmd, i) => (
              <div key={i} className="code-box">
                <span>{cmd}</span>
                <button
                  className="btn-secondary"
                  style={{ padding: "4px 10px", fontSize: "11px" }}
                  onClick={() => copyFirewallCmd(cmd)}
                >
                  Copy
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
