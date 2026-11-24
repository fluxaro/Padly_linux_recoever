import React, { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { PairedPhoneRecord, NetworkInterface, QrResult } from "../types";

interface PairPhoneProps {
  onShowToast: (msg: string) => void;
}

export const PairPhone: React.FC<PairPhoneProps> = ({ onShowToast }) => {
  const [phones, setPhones] = useState<PairedPhoneRecord[]>([]);
  const [interfaces, setInterfaces] = useState<NetworkInterface[]>([]);
  const [selectedIface, setSelectedIface] = useState<string>("");
  const [loading, setLoading] = useState(false);

  // Add Phone Modal / Flow State
  const [showAddModal, setShowAddModal] = useState(false);
  const [newLabel, setNewLabel] = useState("");
  const [activeQr, setActiveQr] = useState<QrResult | null>(null);
  const [activePhoneId, setActivePhoneId] = useState<string | null>(null);
  const [countdownSeconds, setCountdownSeconds] = useState(300); // 5 minutes

  // Inline Rename State
  const [editingId, setEditingId] = useState<string | null>(null);
  const [renameText, setRenameText] = useState("");

  const refreshPhones = async () => {
    try {
      const list = await invoke<PairedPhoneRecord[]>("list_phones");
      setPhones(list);
    } catch (e) {
      console.error(e);
    }
  };

  const refreshInterfaces = async () => {
    try {
      const ifaces = await invoke<NetworkInterface[]>("list_interfaces");
      setInterfaces(ifaces);
      const def = ifaces.find((i) => i.is_default);
      if (def) setSelectedIface(def.name);
      else if (ifaces.length > 0) setSelectedIface(ifaces[0].name);
    } catch (e) {
      console.error(e);
    }
  };

  useEffect(() => {
    refreshPhones();
    refreshInterfaces();
  }, []);

  // 5-minute countdown for active pairing session
  useEffect(() => {
    if (!activeQr) return;
    const timer = setInterval(() => {
      setCountdownSeconds((prev) => {
        if (prev <= 1) {
          clearInterval(timer);
          return 0;
        }
        return prev - 1;
      });
    }, 1000);
    return () => clearInterval(timer);
  }, [activeQr]);

  const handleStartAddPhone = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newLabel.trim()) return;

    setLoading(true);
    try {
      const phone = await invoke<PairedPhoneRecord>("add_phone", { label: newLabel.trim() });
      setActivePhoneId(phone.id);
      setCountdownSeconds(300);
      const qr = await invoke<QrResult>("get_qr", { phoneId: phone.id });
      setActiveQr(qr);
      onShowToast(`Created pairing credentials for ${phone.name}`);
      await refreshPhones();
    } catch (err: any) {
      onShowToast(`Error adding phone: ${err}`);
    } finally {
      setLoading(false);
    }
  };

  const handleInterfaceChange = async (ifaceName: string) => {
    setSelectedIface(ifaceName);
    try {
      await invoke("set_interface", { name: ifaceName });
      if (activePhoneId) {
        const qr = await invoke<QrResult>("get_qr", { phoneId: activePhoneId });
        setActiveQr(qr);
      }
    } catch (err) {
      console.error(err);
    }
  };

  const handleRename = async (phoneId: string) => {
    if (!renameText.trim()) return;
    try {
      await invoke("rename_phone", { phoneId, newName: renameText.trim() });
      setEditingId(null);
      await refreshPhones();
      onShowToast("Phone renamed successfully");
    } catch (err: any) {
      onShowToast(`Failed to rename: ${err}`);
    }
  };

  const handleRevoke = async (phoneId: string, phoneName: string) => {
    if (!confirm(`Are you sure you want to revoke "${phoneName}"? The phone will be disconnected and its key permanently deleted.`)) {
      return;
    }
    try {
      await invoke("revoke_phone", { phoneId });
      if (activePhoneId === phoneId) {
        setActiveQr(null);
        setActivePhoneId(null);
      }
      await refreshPhones();
      onShowToast(`Revoked ${phoneName}`);
    } catch (err: any) {
      onShowToast(`Failed to revoke: ${err}`);
    }
  };

  const copyUrl = () => {
    if (activeQr?.url) {
      navigator.clipboard.writeText(activeQr.url);
      onShowToast("Pairing URL copied to clipboard");
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "24px" }}>
      {/* Header with Add Phone Trigger */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <div>
          <h2 style={{ fontSize: "18px", fontWeight: "700" }}>Paired Phone Devices</h2>
          <p style={{ fontSize: "13px", color: "var(--text-muted)", marginTop: "2px" }}>
            Manage authenticated mobile devices authorized to send virtual controller input.
          </p>
        </div>
        <button className="btn-primary" onClick={() => { setShowAddModal(true); setActiveQr(null); setNewLabel(""); }}>
          <span>➕</span>
          <span>Add Phone</span>
        </button>
      </div>

      {/* Paired Phones List */}
      <div className="card" style={{ padding: "0", overflow: "hidden" }}>
        {phones.length === 0 ? (
          <div style={{ padding: "40px 20px", textAlign: "center", color: "var(--text-muted)" }}>
            <div style={{ fontSize: "36px", marginBottom: "12px" }}>📱</div>
            <div style={{ fontSize: "16px", fontWeight: "600", color: "var(--text-primary)" }}>No Phones Paired</div>
            <p style={{ fontSize: "13px", marginTop: "4px" }}>
              Click "Add Phone" to generate a pairing QR code and scan it with the Padly mobile app.
            </p>
          </div>
        ) : (
          <table style={{ width: "100%", borderCollapse: "collapse", textAlign: "left", fontSize: "13.5px" }}>
            <thead>
              <tr style={{ borderBottom: "1px solid var(--border-subtle)", background: "rgba(0,0,0,0.2)", color: "var(--text-secondary)" }}>
                <th style={{ padding: "12px 18px" }}>Device Name</th>
                <th style={{ padding: "12px 18px" }}>Device ID</th>
                <th style={{ padding: "12px 18px" }}>Pairing Date</th>
                <th style={{ padding: "12px 18px" }}>Last Transport</th>
                <th style={{ padding: "12px 18px", textAlign: "right" }}>Actions</th>
              </tr>
            </thead>
            <tbody>
              {phones.map((phone) => (
                <tr key={phone.id} style={{ borderBottom: "1px solid var(--border-subtle)" }}>
                  <td style={{ padding: "14px 18px", fontWeight: "600" }}>
                    {editingId === phone.id ? (
                      <div style={{ display: "flex", gap: "6px", alignItems: "center" }}>
                        <input
                          type="text"
                          value={renameText}
                          onChange={(e) => setRenameText(e.target.value)}
                          style={{ padding: "4px 8px", fontSize: "13px", width: "160px" }}
                          autoFocus
                        />
                        <button className="btn-primary" style={{ padding: "4px 8px", fontSize: "12px" }} onClick={() => handleRename(phone.id)}>Save</button>
                        <button className="btn-secondary" style={{ padding: "4px 8px", fontSize: "12px" }} onClick={() => setEditingId(null)}>Cancel</button>
                      </div>
                    ) : (
                      <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
                        <span>📱 {phone.name}</span>
                        <button
                          style={{ background: "none", border: "none", color: "var(--text-muted)", cursor: "pointer", fontSize: "12px" }}
                          onClick={() => { setEditingId(phone.id); setRenameText(phone.name); }}
                          title="Rename phone"
                        >
                          ✏️
                        </button>
                      </div>
                    )}
                  </td>
                  <td style={{ padding: "14px 18px", fontFamily: "monospace", color: "var(--text-muted)", fontSize: "12px" }}>
                    {phone.id}
                  </td>
                  <td style={{ padding: "14px 18px", color: "var(--text-secondary)" }}>
                    {new Date(phone.created_at).toLocaleDateString()}
                  </td>
                  <td style={{ padding: "14px 18px", color: "var(--text-secondary)" }}>
                    {phone.last_transport || "Never connected"}
                  </td>
                  <td style={{ padding: "14px 18px", textAlign: "right" }}>
                    <div style={{ display: "flex", gap: "8px", justifyContent: "flex-end" }}>
                      <button
                        className="btn-secondary"
                        style={{ padding: "4px 10px", fontSize: "12px" }}
                        onClick={async () => {
                          setActivePhoneId(phone.id);
                          const qr = await invoke<QrResult>("get_qr", { phoneId: phone.id });
                          setActiveQr(qr);
                          setShowAddModal(true);
                        }}
                      >
                        Show QR
                      </button>
                      <button
                        className="btn-danger"
                        style={{ padding: "4px 10px", fontSize: "12px" }}
                        onClick={() => handleRevoke(phone.id, phone.name)}
                      >
                        Revoke
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      {/* Add Phone / Show QR Modal */}
      {showAddModal && (
        <div className="modal-overlay">
          <div className="modal-card">
            <div className="modal-header">
              <h3 className="modal-title">Pair Mobile Phone</h3>
              <button className="modal-close" onClick={() => setShowAddModal(false)}>✕</button>
            </div>

            {!activeQr ? (
              <form onSubmit={handleStartAddPhone} style={{ display: "flex", flexDirection: "column", gap: "16px" }}>
                <div className="form-group">
                  <label className="form-label">Phone Name / Label</label>
                  <input
                    type="text"
                    placeholder="e.g. Pixel 8, Galaxy S23, iPhone"
                    value={newLabel}
                    onChange={(e) => setNewLabel(e.target.value)}
                    required
                    autoFocus
                  />
                  <span className="form-hint">A label to identify this phone in logs and connection status.</span>
                </div>

                <div style={{ display: "flex", justifyContent: "flex-end", gap: "10px" }}>
                  <button type="button" className="btn-secondary" onClick={() => setShowAddModal(false)}>Cancel</button>
                  <button type="submit" className="btn-primary" disabled={loading}>
                    {loading ? "Generating..." : "Generate Pairing Code"}
                  </button>
                </div>
              </form>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "16px", alignItems: "center" }}>
                {/* Security Warning Banner */}
                <div
                  style={{
                    width: "100%",
                    background: "rgba(245, 158, 11, 0.12)",
                    border: "1px solid rgba(245, 158, 11, 0.3)",
                    borderRadius: "var(--radius-sm)",
                    padding: "10px 14px",
                    color: "#FDE68A",
                    fontSize: "12px",
                    display: "flex",
                    alignItems: "center",
                    gap: "10px",
                  }}
                >
                  <span style={{ fontSize: "18px" }}>⚠️</span>
                  <span>
                    <strong>Security Warning:</strong> This QR code contains a private pairing key. Anyone with access to this code can connect to your PC. Do not share it.
                  </span>
                </div>

                {/* Host / Interface Selector */}
                <div style={{ width: "100%", display: "flex", gap: "10px", alignItems: "center" }}>
                  <label style={{ fontSize: "12px", color: "var(--text-secondary)", whiteSpace: "nowrap" }}>
                    Network Interface:
                  </label>
                  <select
                    value={selectedIface}
                    onChange={(e) => handleInterfaceChange(e.target.value)}
                    style={{ flex: 1, padding: "6px 10px", fontSize: "13px" }}
                  >
                    {interfaces.map((iface) => (
                      <option key={iface.name} value={iface.name}>
                        {iface.name} ({iface.ip}) {iface.is_default ? "[Default Route]" : ""}
                      </option>
                    ))}
                  </select>
                </div>

                {/* QR Code SVG Render */}
                <div
                  style={{
                    background: "#ffffff",
                    padding: "16px",
                    borderRadius: "var(--radius-md)",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "center",
                    boxShadow: "0 0 20px rgba(0,0,0,0.5)",
                  }}
                  dangerouslySetInnerHTML={{ __html: activeQr.svg }}
                />

                {/* Countdown & Helper */}
                <div style={{ display: "flex", justifyContent: "space-between", width: "100%", alignItems: "center" }}>
                  <span style={{ fontSize: "12px", color: "var(--text-muted)" }}>
                    Host IP: <strong style={{ color: "var(--text-primary)" }}>{activeQr.host}</strong>
                  </span>
                  <span style={{ fontSize: "12px", color: countdownSeconds < 60 ? "var(--danger)" : "var(--accent)" }}>
                    Valid for: <strong>{Math.floor(countdownSeconds / 60)}:{(countdownSeconds % 60).toString().padStart(2, "0")}</strong>
                  </span>
                </div>

                <div style={{ display: "flex", gap: "10px", width: "100%", marginTop: "6px" }}>
                  <button className="btn-secondary" style={{ flex: 1 }} onClick={copyUrl}>
                    📋 Copy Raw URL
                  </button>
                  <button className="btn-primary" style={{ flex: 1 }} onClick={() => setShowAddModal(false)}>
                    Done
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
