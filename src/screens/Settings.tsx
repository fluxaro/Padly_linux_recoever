import React, { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AppSettings } from "../types";

interface SettingsProps {
  onShowToast: (msg: string) => void;
  onTargetChanged: (target: string) => void;
}

export const Settings: React.FC<SettingsProps> = ({ onShowToast, onTargetChanged }) => {
  const [settings, setSettings] = useState<AppSettings>({
    pc_name: "Padly PC",
    target: "xbox",
    mouse_sensitivity: 1.0,
    ptt_key: "F13",
    volume_backend: "wpctl",
    start_with_login: false,
    start_minimized: false,
    log_level: "info",
    udp_port: 47820,
    tcp_port: 47821,
  });

  const [saving, setSaving] = useState(false);

  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => setSettings(s))
      .catch(console.error);
  }, []);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await invoke("set_settings", { newSettings: settings });
      await invoke("set_target", { target: settings.target });
      onTargetChanged(settings.target);
      onShowToast("Settings successfully saved");
    } catch (err: any) {
      onShowToast(`Failed to save settings: ${err}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "24px" }}>
      <div>
        <h2 style={{ fontSize: "18px", fontWeight: "700" }}>System & Emulation Settings</h2>
        <p style={{ fontSize: "13px", color: "var(--text-muted)", marginTop: "2px" }}>
          Configure gamepad emulation mode, mouse sensitivity, audio backends, and network ports.
        </p>
      </div>

      <form onSubmit={handleSave} style={{ display: "flex", flexDirection: "column", gap: "20px" }}>
        <div className="grid-2">
          {/* General PC Settings */}
          <div className="card">
            <div className="card-title">
              <span>🖥️</span>
              <span>General & Identity</span>
            </div>

            <div className="form-group" style={{ marginTop: "14px" }}>
              <label className="form-label">PC Name (Advertised via mDNS & QR)</label>
              <input
                type="text"
                value={settings.pc_name}
                onChange={(e) => setSettings({ ...settings, pc_name: e.target.value })}
                required
              />
              <span className="form-hint">Displayed on phone during discovery and connection.</span>
            </div>

            <div className="form-group">
              <label className="form-label">Default Gamepad Emulation Target</label>
              <select
                value={settings.target}
                onChange={(e) => setSettings({ ...settings, target: e.target.value })}
              >
                <option value="xbox">Xbox-compatible (evdev /dev/uinput)</option>
                <option value="ds4">PlayStation-compatible (uhid /dev/uhid)</option>
              </select>
              <span className="form-hint">
                Controls the virtual gamepad device presented to Steam, Wine, and native PC games.
              </span>
            </div>

            <div className="form-group">
              <label className="form-label">Linux Audio Volume Backend</label>
              <select
                value={settings.volume_backend}
                onChange={(e) => setSettings({ ...settings, volume_backend: e.target.value })}
              >
                <option value="wpctl">WirePlumber (wpctl)</option>
                <option value="pactl">PulseAudio / PipeWire-Pulse (pactl)</option>
              </select>
              <span className="form-hint">Backend used to read volume and execute phone volume sync commands.</span>
            </div>
          </div>

          {/* Mouse & Keyboard Settings */}
          <div className="card">
            <div className="card-title">
              <span>🖱️</span>
              <span>Mouse & Keyboard Input</span>
            </div>

            <div className="form-group" style={{ marginTop: "14px" }}>
              <div style={{ display: "flex", justifyContent: "space-between" }}>
                <label className="form-label">Mouse Sensitivity Multiplier</label>
                <strong style={{ color: "var(--accent)" }}>{settings.mouse_sensitivity.toFixed(1)}x</strong>
              </div>
              <input
                type="range"
                min="0.1"
                max="5.0"
                step="0.1"
                value={settings.mouse_sensitivity}
                onChange={(e) => setSettings({ ...settings, mouse_sensitivity: parseFloat(e.target.value) })}
                style={{ width: "100%", marginTop: "8px", cursor: "pointer" }}
              />
              <span className="form-hint">Multiplies relative touchpad delta sent from phone trackpad.</span>
            </div>

            <div className="form-group">
              <label className="form-label">Push-to-Talk (PTT) Global Key</label>
              <input
                type="text"
                value={settings.ptt_key}
                onChange={(e) => setSettings({ ...settings, ptt_key: e.target.value })}
                placeholder="e.g. F13, F14"
              />
              <span className="form-hint">Virtual key emitted when holding PTT button in phone app.</span>
            </div>

            <div className="form-group">
              <label className="form-label">Daemon Logging Level</label>
              <select
                value={settings.log_level}
                onChange={(e) => setSettings({ ...settings, log_level: e.target.value })}
              >
                <option value="error">Error</option>
                <option value="warn">Warning</option>
                <option value="info">Info</option>
                <option value="debug">Debug</option>
                <option value="trace">Trace (Raw bytes)</option>
              </select>
              <span className="form-hint">Filtering level captured in in-memory diagnostics log.</span>
            </div>
          </div>
        </div>

        {/* Startup & Networking Ports Card */}
        <div className="grid-2">
          <div className="card">
            <div className="card-title">
              <span>🚀</span>
              <span>Startup & System Tray</span>
            </div>

            <div className="toggle-switch" style={{ marginTop: "14px" }}>
              <div>
                <div style={{ fontSize: "13px", fontWeight: 600 }}>Start With Login</div>
                <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>Launch Padly PC Receiver automatically upon desktop login</div>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={settings.start_with_login}
                  onChange={(e) => setSettings({ ...settings, start_with_login: e.target.checked })}
                />
                <span className="slider" />
              </label>
            </div>

            <div className="toggle-switch">
              <div>
                <div style={{ fontSize: "13px", fontWeight: 600 }}>Start Minimized</div>
                <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>Start receiver silently in system tray without opening window</div>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={settings.start_minimized}
                  onChange={(e) => setSettings({ ...settings, start_minimized: e.target.checked })}
                />
                <span className="slider" />
              </label>
            </div>
          </div>

          <div className="card">
            <div className="card-title">
              <span>🔌</span>
              <span>Network Listening Ports</span>
            </div>

            <div className="form-group" style={{ marginTop: "14px" }}>
              <label className="form-label">UDP Wi-Fi Port (Default: 47820)</label>
              <input
                type="number"
                value={settings.udp_port}
                onChange={(e) => setSettings({ ...settings, udp_port: parseInt(e.target.value) || 47820 })}
              />
            </div>

            <div className="form-group">
              <label className="form-label">TCP USB Port (Default: 47821)</label>
              <input
                type="number"
                value={settings.tcp_port}
                onChange={(e) => setSettings({ ...settings, tcp_port: parseInt(e.target.value) || 47821 })}
              />
            </div>
          </div>
        </div>

        {/* Action bar */}
        <div style={{ display: "flex", justifyContent: "flex-end", gap: "12px", marginTop: "8px" }}>
          <button type="submit" className="btn-primary" disabled={saving}>
            <span>💾</span>
            <span>{saving ? "Saving..." : "Save Settings"}</span>
          </button>
        </div>
      </form>
    </div>
  );
};
