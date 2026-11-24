import React from "react";
import { AppStatus } from "../types";

export type TabId = "dashboard" | "pair" | "viewer" | "connections" | "settings" | "diagnostics";

interface NavigationProps {
  currentTab: TabId;
  onSelectTab: (tab: TabId) => void;
  status: AppStatus;
  onReleaseAll: () => void;
}

export const Navigation: React.FC<NavigationProps> = ({
  currentTab,
  onSelectTab,
  status,
  onReleaseAll,
}) => {
  const navItems: { id: TabId; label: string; icon: string }[] = [
    { id: "dashboard", label: "Dashboard", icon: "📊" },
    { id: "pair", label: "Pair Phone", icon: "📱" },
    { id: "viewer", label: "Controller Viewer", icon: "🎮" },
    { id: "connections", label: "Connections", icon: "🌐" },
    { id: "settings", label: "Settings", icon: "⚙️" },
    { id: "diagnostics", label: "Diagnostics", icon: "🛠️" },
  ];

  const stateClass = status.state;

  return (
    <aside className="sidebar">
      <div className="brand">
        <div className="brand-icon">P</div>
        <div>
          <h1 className="brand-title">Padly Desktop</h1>
        </div>
      </div>

      <nav className="nav-links">
        {navItems.map((item) => (
          <button
            key={item.id}
            className={`nav-item ${currentTab === item.id ? "active" : ""}`}
            onClick={() => onSelectTab(item.id)}
          >
            <span className="nav-icon">{item.icon}</span>
            <span>{item.label}</span>
          </button>
        ))}
      </nav>

      <div className="sidebar-footer">
        <button
          className="quick-release-btn"
          onClick={onReleaseAll}
          title="Instantly neutralizes all active virtual device inputs"
        >
          <span>🛑</span>
          <span>Release All Inputs</span>
        </button>

        <div className="sidebar-status">
          <span style={{ display: "flex", alignItems: "center", gap: "8px" }}>
            <span className={`status-dot ${stateClass}`} />
            <span style={{ textTransform: "capitalize", fontWeight: 500 }}>
              {status.state}
            </span>
          </span>
          <span style={{ fontSize: "11px" }}>{status.packets_per_sec} pps</span>
        </div>
      </div>
    </aside>
  );
};
