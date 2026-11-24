import React from "react";
import { InputEventPayload } from "../types";

interface ControllerSvgProps {
  input: InputEventPayload;
  modeLabel: string; // "Xbox-compatible" | "PlayStation-compatible"
}

export const ControllerSvg: React.FC<ControllerSvgProps> = ({ input, modeLabel }) => {
  // Normalize stick values (-32768..32767 -> -1..1 -> pixels)
  const maxStickOffset = 20; // max displacement px
  const leftX = (input.lx / 32767) * maxStickOffset;
  const leftY = (input.ly / 32767) * maxStickOffset; // Up is negative in evdev & protocol
  const rightX = (input.rx / 32767) * maxStickOffset;
  const rightY = (input.ry / 32767) * maxStickOffset;

  // Triggers (0..255 -> 0..100%)
  const ltPercent = Math.min(100, Math.max(0, (input.lt / 255) * 100));
  const rtPercent = Math.min(100, Math.max(0, (input.rt / 255) * 100));

  // Button bitflags
  const btnSouth = (input.buttons & (1 << 0)) !== 0;
  const btnEast = (input.buttons & (1 << 1)) !== 0;
  const btnWest = (input.buttons & (1 << 2)) !== 0;
  const btnNorth = (input.buttons & (1 << 3)) !== 0;
  const btnLB = (input.buttons & (1 << 4)) !== 0;
  const btnRB = (input.buttons & (1 << 5)) !== 0;
  const btnSelect = (input.buttons & (1 << 8)) !== 0; // or bit 6 depending on spec
  const btnStart = (input.buttons & (1 << 9)) !== 0;  // or bit 7
  const btnMode = (input.buttons & (1 << 10)) !== 0;
  const btnL3 = (input.buttons & (1 << 11)) !== 0;
  const btnR3 = (input.buttons & (1 << 12)) !== 0;
  const dpadUp = (input.buttons & (1 << 13)) !== 0;
  const dpadDown = (input.buttons & (1 << 14)) !== 0;
  const dpadLeft = (input.buttons & (1 << 15)) !== 0;
  const dpadRight = (input.buttons & (1 << 16)) !== 0;

  // Active color helpers
  const activeColor = "#2F8BFF";
  const inactiveBtn = "#1E293B";
  const activeText = "#FFFFFF";
  const inactiveText = "#94A3B8";

  // Labels based on target mode (generic / compatible designations)
  const isXbox = modeLabel.toLowerCase().includes("xbox");
  const southLabel = isXbox ? "A" : "✕";
  const eastLabel = isXbox ? "B" : "○";
  const westLabel = isXbox ? "X" : "□";
  const northLabel = isXbox ? "Y" : "△";

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "20px" }}>
      {/* SVG Gamepad Canvas */}
      <div
        style={{
          background: "linear-gradient(180deg, #0D1118 0%, #080B10 100%)",
          borderRadius: "var(--radius-lg)",
          border: "1px solid var(--border-subtle)",
          padding: "24px",
          display: "flex",
          justifyContent: "center",
          alignItems: "center",
          position: "relative",
        }}
      >
        <svg width="480" height="300" viewBox="0 0 480 300" style={{ maxWidth: "100%", height: "auto" }}>
          <defs>
            <filter id="glow" x="-20%" y="-20%" width="140%" height="140%">
              <feGaussianBlur stdDeviation="3" result="blur" />
              <feComposite in="SourceGraphic" in2="blur" operator="over" />
            </filter>
            <linearGradient id="bodyGrad" x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#18202C" />
              <stop offset="100%" stopColor="#0E131B" />
            </linearGradient>
          </defs>

          {/* Controller Body Shell */}
          <path
            d="M 120 70 
               C 170 50, 310 50, 360 70 
               C 420 95, 460 210, 420 270 
               C 400 300, 360 280, 320 220 
               C 280 200, 200 200, 160 220 
               C 120 280, 80 300, 60 270 
               C 20 210, 60 95, 120 70 Z"
            fill="url(#bodyGrad)"
            stroke="#243042"
            strokeWidth="3"
          />

          {/* Bumpers & Triggers Area */}
          {/* LT */}
          <rect
            x="90"
            y="25"
            width="60"
            height="22"
            rx="6"
            fill="#0F1722"
            stroke={ltPercent > 5 ? activeColor : "#243042"}
            strokeWidth="2"
          />
          <rect
            x="92"
            y={25 + 20 - (20 * (ltPercent / 100))}
            width="56"
            height={20 * (ltPercent / 100)}
            rx="4"
            fill={activeColor}
            opacity="0.85"
          />
          <text x="120" y="40" textAnchor="middle" fill="#CBD5E1" fontSize="10" fontWeight="bold">
            LT {Math.round(ltPercent)}%
          </text>

          {/* RT */}
          <rect
            x="330"
            y="25"
            width="60"
            height="22"
            rx="6"
            fill="#0F1722"
            stroke={rtPercent > 5 ? activeColor : "#243042"}
            strokeWidth="2"
          />
          <rect
            x="332"
            y={25 + 20 - (20 * (rtPercent / 100))}
            width="56"
            height={20 * (rtPercent / 100)}
            rx="4"
            fill={activeColor}
            opacity="0.85"
          />
          <text x="360" y="40" textAnchor="middle" fill="#CBD5E1" fontSize="10" fontWeight="bold">
            RT {Math.round(rtPercent)}%
          </text>

          {/* LB */}
          <rect
            x="100"
            y="52"
            width="55"
            height="18"
            rx="5"
            fill={btnLB ? activeColor : "#1A2332"}
            stroke="#2F3E52"
            strokeWidth="1.5"
          />
          <text x="127" y="65" textAnchor="middle" fill={btnLB ? activeText : inactiveText} fontSize="10" fontWeight="bold">
            LB
          </text>

          {/* RB */}
          <rect
            x="325"
            y="52"
            width="55"
            height="18"
            rx="5"
            fill={btnRB ? activeColor : "#1A2332"}
            stroke="#2F3E52"
            strokeWidth="1.5"
          />
          <text x="352" y="65" textAnchor="middle" fill={btnRB ? activeText : inactiveText} fontSize="10" fontWeight="bold">
            RB
          </text>

          {/* Left Analog Stick */}
          <g transform="translate(150, 140)">
            <circle cx="0" cy="0" r="32" fill="#090D14" stroke="#243042" strokeWidth="2" />
            <circle
              cx={leftX}
              cy={leftY}
              r="20"
              fill={btnL3 ? activeColor : "#1E2A3A"}
              stroke={btnL3 ? "#60A5FA" : "#3B4D66"}
              strokeWidth="2"
              filter="url(#glow)"
            />
            <text cx={leftX} cy={leftY + 4} textAnchor="middle" fill={btnL3 ? activeText : inactiveText} fontSize="9" fontWeight="bold">
              LS
            </text>
          </g>

          {/* Right Analog Stick */}
          <g transform="translate(290, 185)">
            <circle cx="0" cy="0" r="32" fill="#090D14" stroke="#243042" strokeWidth="2" />
            <circle
              cx={rightX}
              cy={rightY}
              r="20"
              fill={btnR3 ? activeColor : "#1E2A3A"}
              stroke={btnR3 ? "#60A5FA" : "#3B4D66"}
              strokeWidth="2"
              filter="url(#glow)"
            />
            <text cx={rightX} cy={rightY + 4} textAnchor="middle" fill={btnR3 ? activeText : inactiveText} fontSize="9" fontWeight="bold">
              RS
            </text>
          </g>

          {/* D-Pad */}
          <g transform="translate(190, 195)">
            {/* Center hub */}
            <rect x="-10" y="-10" width="20" height="20" fill="#151D28" />
            {/* Up */}
            <rect
              x="-8"
              y="-28"
              width="16"
              height="18"
              rx="3"
              fill={dpadUp ? activeColor : inactiveBtn}
              stroke="#2E3C4E"
            />
            {/* Down */}
            <rect
              x="-8"
              y="10"
              width="16"
              height="18"
              rx="3"
              fill={dpadDown ? activeColor : inactiveBtn}
              stroke="#2E3C4E"
            />
            {/* Left */}
            <rect
              x="-28"
              y="-8"
              width="18"
              height="16"
              rx="3"
              fill={dpadLeft ? activeColor : inactiveBtn}
              stroke="#2E3C4E"
            />
            {/* Right */}
            <rect
              x="10"
              y="-8"
              width="18"
              height="16"
              rx="3"
              fill={dpadRight ? activeColor : inactiveBtn}
              stroke="#2E3C4E"
            />
          </g>

          {/* Action Face Buttons */}
          <g transform="translate(340, 135)">
            {/* North */}
            <circle
              cx="0"
              cy="-24"
              r="12"
              fill={btnNorth ? activeColor : inactiveBtn}
              stroke="#2F3E52"
              strokeWidth="1.5"
            />
            <text x="0" y="-20" textAnchor="middle" fill={btnNorth ? activeText : "#93C5FD"} fontSize="11" fontWeight="bold">
              {northLabel}
            </text>

            {/* South */}
            <circle
              cx="0"
              cy="24"
              r="12"
              fill={btnSouth ? activeColor : inactiveBtn}
              stroke="#2F3E52"
              strokeWidth="1.5"
            />
            <text x="0" y="28" textAnchor="middle" fill={btnSouth ? activeText : "#86EFAC"} fontSize="11" fontWeight="bold">
              {southLabel}
            </text>

            {/* West */}
            <circle
              cx="-24"
              cy="0"
              r="12"
              fill={btnWest ? activeColor : inactiveBtn}
              stroke="#2F3E52"
              strokeWidth="1.5"
            />
            <text x="-24" y="4" textAnchor="middle" fill={btnWest ? activeText : "#93C5FD"} fontSize="11" fontWeight="bold">
              {westLabel}
            </text>

            {/* East */}
            <circle
              cx="24"
              cy="0"
              r="12"
              fill={btnEast ? activeColor : inactiveBtn}
              stroke="#2F3E52"
              strokeWidth="1.5"
            />
            <text x="24" y="4" textAnchor="middle" fill={btnEast ? activeText : "#FCA5A5"} fontSize="11" fontWeight="bold">
              {eastLabel}
            </text>
          </g>

          {/* Center Navigation Buttons */}
          {/* Back / Select */}
          <rect
            x="200"
            y="110"
            width="22"
            height="12"
            rx="4"
            fill={btnSelect ? activeColor : inactiveBtn}
            stroke="#2F3E52"
          />
          {/* Home / Mode */}
          <circle
            cx="240"
            cy="116"
            r="12"
            fill={btnMode ? activeColor : "#1E2A3A"}
            stroke={btnMode ? "#60A5FA" : "#3B4D66"}
            strokeWidth="1.5"
          />
          {/* Start / Options */}
          <rect
            x="258"
            y="110"
            width="22"
            height="12"
            rx="4"
            fill={btnStart ? activeColor : inactiveBtn}
            stroke="#2F3E52"
          />
        </svg>

        <div style={{ position: "absolute", bottom: "16px", left: "24px", fontSize: "12px", color: "var(--text-muted)" }}>
          Mode: <strong style={{ color: "var(--text-primary)" }}>{modeLabel}</strong>
        </div>
      </div>

      {/* Auxiliary Input Activity: Mouse & Keyboard */}
      <div className="grid-2">
        {/* Mouse Activity Panel */}
        <div className="card">
          <div className="card-title">
            <span>🖱️</span>
            <span>Virtual Mouse Activity</span>
          </div>
          <div style={{ display: "flex", gap: "16px", alignItems: "center", marginTop: "12px" }}>
            <div>
              <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>Relative Delta (dx, dy)</div>
              <div style={{ fontSize: "16px", fontWeight: "600", fontFamily: "monospace" }}>
                dx: {input.mouse_dx}, dy: {input.mouse_dy}
              </div>
            </div>
            <div>
              <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>Wheel</div>
              <div style={{ fontSize: "16px", fontWeight: "600", fontFamily: "monospace" }}>
                {input.mouse_wheel}
              </div>
            </div>
          </div>

          <div style={{ display: "flex", gap: "8px", marginTop: "14px" }}>
            {["LMB", "RMB", "MMB", "Side", "Extra"].map((btn, idx) => {
              const active = (input.mouse_buttons & (1 << idx)) !== 0;
              return (
                <span
                  key={btn}
                  style={{
                    padding: "4px 8px",
                    borderRadius: "var(--radius-sm)",
                    fontSize: "11px",
                    fontWeight: 600,
                    backgroundColor: active ? "var(--accent)" : "var(--bg-input)",
                    color: active ? "#fff" : "var(--text-muted)",
                    border: "1px solid var(--border-subtle)",
                  }}
                >
                  {btn}
                </span>
              );
            })}
          </div>
        </div>

        {/* Keyboard Activity Panel */}
        <div className="card">
          <div className="card-title">
            <span>⌨️</span>
            <span>Virtual Keyboard Activity</span>
          </div>
          <div style={{ marginTop: "12px" }}>
            <div style={{ fontSize: "11px", color: "var(--text-muted)", marginBottom: "6px" }}>
              Active HID Key Usages
            </div>
            <div style={{ display: "flex", flexWrap: "wrap", gap: "6px", minHeight: "28px" }}>
              {input.keys && input.keys.length > 0 ? (
                input.keys.map((k, i) => (
                  <span
                    key={i}
                    style={{
                      background: "rgba(47, 139, 255, 0.2)",
                      border: "1px solid var(--accent)",
                      borderRadius: "var(--radius-sm)",
                      padding: "2px 8px",
                      fontSize: "12px",
                      fontWeight: 600,
                      fontFamily: "monospace",
                    }}
                  >
                    Usage 0x{k.toString(16).padStart(2, "0").toUpperCase()}
                  </span>
                ))
              ) : (
                <span style={{ fontSize: "12px", color: "var(--text-muted)" }}>No keys currently pressed</span>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
