import React from "react";
import { AppStatus } from "../types";
import { StatusRing } from "../components/StatusRing";

interface DashboardProps {
  status: AppStatus;
  onSetTarget: (target: string) => void;
  onReleaseAll: () => void;
  onNavigateToPair: () => void;
}

export const Dashboard: React.FC<DashboardProps> = ({
  status,
  onSetTarget,
  onReleaseAll,
  onNavigateToPair,
}) => {
  const isXbox = status.target.toLowerCase().includes("xbox");

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "24px" }}>
      {/* Hero Section: Status Ring & Connection Banner */}
      <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr", gap: "20px" }}>
        <StatusRing status={status} />

        <div style={{ display: "flex", flexDirection: "column", gap: "16px" }}>
          {/* Target Mode Quick Switch Card */}
          <div className="card" style={{ flex: 1, display: "flex", flexDirection: "column", justifyContent: "space-between" }}>
            <div>
              <div className="card-title">
                <span>🎮</span>
                <span>Active Target Emulation</span>
              </div>
              <div style={{ fontSize: "12.5px", color: "var(--text-secondary)", marginBottom: "16px" }}>
                Select virtual gamepad controller mode exposed to PC games and apps.
              </div>

              <div style={{ display: "flex", gap: "10px" }}>
                <button
                  className={`btn-secondary ${isXbox ? "active" : ""}`}
                  style={{
                    flex: 1,
                    padding: "12px",
                    borderColor: isXbox ? "var(--accent)" : "var(--border-subtle)",
                    backgroundColor: isXbox ? "rgba(47, 139, 255, 0.15)" : "var(--bg-input)",
                    color: isXbox ? "#fff" : "var(--text-secondary)",
                    fontWeight: 600,
                  }}
                  onClick={() => onSetTarget("xbox")}
                >
                  Xbox-compatible
                </button>

                <button
                  className={`btn-secondary ${!isXbox ? "active" : ""}`}
                  style={{
                    flex: 1,
                    padding: "12px",
                    borderColor: !isXbox ? "var(--accent)" : "var(--border-subtle)",
                    backgroundColor: !isXbox ? "rgba(47, 139, 255, 0.15)" : "var(--bg-input)",
                    color: !isXbox ? "#fff" : "var(--text-secondary)",
                    fontWeight: 600,
                  }}
                  onClick={() => onSetTarget("ds4")}
                >
                  PlayStation-compatible
                </button>
              </div>
            </div>

            <div style={{ marginTop: "16px", display: "flex", gap: "10px" }}>
              <button
                className="btn-danger"
                style={{ flex: 1, padding: "10px" }}
                onClick={onReleaseAll}
              >
                Release All Inputs
              </button>
              {status.state === "disconnected" && (
                <button
                  className="btn-primary"
                  style={{ flex: 1, padding: "10px" }}
                  onClick={onNavigateToPair}
                >
                  + Pair Phone
                </button>
              )}
            </div>
          </div>

          {/* Last Rumble Feedback Card */}
          <div className="card">
            <div className="card-title">
              <span>📳</span>
              <span>Haptic Rumble Telemetry</span>
            </div>
            <div className="card-value" style={{ fontSize: "16px" }}>
              {status.last_rumble || "No haptic rumble activity yet"}
            </div>
            <div className="card-subtitle">
              Game force-feedback events forwarded to phone in real time
            </div>
          </div>
        </div>
      </div>

      {/* Real-time Telemetry Metrics Grid */}
      <div className="grid-4">
        <div className="card">
          <div className="card-title">
            <span>📦</span>
            <span>Packet Rate</span>
          </div>
          <div className="card-value">{status.packets_per_sec} <span style={{ fontSize: "13px", fontWeight: "normal", color: "var(--text-muted)" }}>pps</span></div>
          <div className="card-subtitle">Incoming frames per second</div>
        </div>

        <div className="card">
          <div className="card-title">
            <span>⚡</span>
            <span>Throughput</span>
          </div>
          <div className="card-value">
            {(status.bytes_per_sec / 1024).toFixed(1)} <span style={{ fontSize: "13px", fontWeight: "normal", color: "var(--text-muted)" }}>KB/s</span>
          </div>
          <div className="card-subtitle">Wire ingress bitrate</div>
        </div>

        <div className="card">
          <div className="card-title">
            <span>📉</span>
            <span>Estimated Loss</span>
          </div>
          <div className="card-value" style={{ color: status.loss_estimate > 0.05 ? "var(--warning)" : "var(--success)" }}>
            {(status.loss_estimate * 100).toFixed(1)}%
          </div>
          <div className="card-subtitle">Rolling packet sequence loss</div>
        </div>

        <div className="card">
          <div className="card-title">
            <span>⏱️</span>
            <span>Last Seen Age</span>
          </div>
          <div className="card-value">
            {status.last_seen_age_ms} <span style={{ fontSize: "13px", fontWeight: "normal", color: "var(--text-muted)" }}>ms</span>
          </div>
          <div className="card-subtitle">
            {status.last_seen_age_ms > 300 ? "Watchdog zeroed inputs" : "Active heartbeat"}
          </div>
        </div>
      </div>
    </div>
  );
};
