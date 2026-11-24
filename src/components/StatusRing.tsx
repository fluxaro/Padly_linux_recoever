import React from "react";
import { AppStatus } from "../types";

interface StatusRingProps {
  status: AppStatus;
}

export const StatusRing: React.FC<StatusRingProps> = ({ status }) => {
  const { state, connected_phone } = status;

  let color = "#64748B"; // text-muted for disconnected
  let glowColor = "rgba(100, 116, 139, 0.25)";
  let stateTitle = "DISCONNECTED";
  let stateDescription = "No active transport connection";

  if (state === "connected") {
    color = "#10B981";
    glowColor = "rgba(16, 185, 129, 0.35)";
    stateTitle = "CONNECTED";
    stateDescription = connected_phone ? `Receiving input from ${connected_phone}` : "Receiving input frames";
  } else if (state === "waiting") {
    color = "#2F8BFF";
    glowColor = "rgba(47, 139, 255, 0.35)";
    stateTitle = "WAITING";
    stateDescription = "Listening for paired phone on Wi-Fi / USB";
  } else if (state === "stalled") {
    color = "#F59E0B";
    glowColor = "rgba(245, 158, 11, 0.35)";
    stateTitle = "STALLED";
    stateDescription = "Silence > 300 ms; inputs held neutral";
  }

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        padding: "32px 20px",
        background: "radial-gradient(circle at center, rgba(13, 17, 24, 0.9) 0%, rgba(5, 7, 11, 0.95) 100%)",
        borderRadius: "var(--radius-lg)",
        border: "1px solid var(--border-subtle)",
        position: "relative",
        overflow: "hidden",
      }}
    >
      <div
        style={{
          width: "220px",
          height: "220px",
          position: "relative",
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <svg
          width="220"
          height="220"
          viewBox="0 0 220 220"
          style={{
            transform: "rotate(-90deg)",
            filter: `drop-shadow(0 0 16px ${glowColor})`,
          }}
        >
          {/* Background track circle */}
          <circle
            cx="110"
            cy="110"
            r="94"
            fill="transparent"
            stroke="#161D27"
            strokeWidth="10"
          />
          {/* Animated or indicator arc */}
          <circle
            cx="110"
            cy="110"
            r="94"
            fill="transparent"
            stroke={color}
            strokeWidth="10"
            strokeDasharray={2 * Math.PI * 94}
            strokeDashoffset={state === "connected" ? 0 : state === "waiting" ? (2 * Math.PI * 94) * 0.4 : (2 * Math.PI * 94) * 0.8}
            strokeLinecap="round"
            style={{
              transition: "stroke-dashoffset 0.8s ease, stroke 0.3s ease",
            }}
          />
        </svg>

        {/* Center label */}
        <div
          style={{
            position: "absolute",
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            justifyContent: "center",
            textAlign: "center",
            padding: "0 16px",
          }}
        >
          <div
            style={{
              fontSize: "11px",
              fontWeight: 700,
              letterSpacing: "1.2px",
              color: color,
              marginBottom: "4px",
            }}
          >
            {stateTitle}
          </div>
          <div
            style={{
              fontSize: "18px",
              fontWeight: 700,
              color: "#fff",
              maxWidth: "160px",
              whiteSpace: "nowrap",
              overflow: "hidden",
              textOverflow: "ellipsis",
            }}
            title={connected_phone || "Padly Receiver"}
          >
            {connected_phone || "Padly"}
          </div>
          <div
            style={{
              fontSize: "11px",
              color: "var(--text-muted)",
              marginTop: "4px",
            }}
          >
            {status.transport || "Idle"}
          </div>
        </div>
      </div>

      <div
        style={{
          marginTop: "16px",
          fontSize: "13px",
          color: "var(--text-secondary)",
          textAlign: "center",
        }}
      >
        {stateDescription}
      </div>
    </div>
  );
};
