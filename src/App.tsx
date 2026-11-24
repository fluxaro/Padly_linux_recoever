import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AppStatus, InputEventPayload, RumbleEvent, DiagnosticChecks } from "./types";
import { Navigation, TabId } from "./components/Navigation";
import { Dashboard } from "./screens/Dashboard";
import { PairPhone } from "./screens/PairPhone";
import { ControllerViewer } from "./screens/ControllerViewer";
import { Connections } from "./screens/Connections";
import { Settings } from "./screens/Settings";
import { Diagnostics } from "./screens/Diagnostics";
import "./App.css";

const defaultStatus: AppStatus = {
  state: "waiting",
  connected_phone: null,
  transport: null,
  packets_per_sec: 0,
  bytes_per_sec: 0,
  loss_estimate: 0,
  last_seen_age_ms: 0,
  last_rumble: null,
  target: "Xbox-compatible",
};

const defaultInput: InputEventPayload = {
  buttons: 0,
  lx: 0,
  ly: 0,
  rx: 0,
  ry: 0,
  lt: 0,
  rt: 0,
  mouse_dx: 0,
  mouse_dy: 0,
  mouse_wheel: 0,
  mouse_buttons: 0,
  keys: [],
};

export function App() {
  const [currentTab, setCurrentTab] = useState<TabId>("dashboard");
  const [status, setStatus] = useState<AppStatus>(defaultStatus);
  const [inputState, setInputState] = useState<InputEventPayload>(defaultInput);
  const [toastMessage, setToastMessage] = useState<string | null>(null);
  const [showUinputBanner, setShowUinputBanner] = useState<boolean>(false);

  const showToast = useCallback((msg: string) => {
    setToastMessage(msg);
  }, []);

  useEffect(() => {
    if (!toastMessage) return;
    const t = setTimeout(() => setToastMessage(null), 3500);
    return () => clearTimeout(t);
  }, [toastMessage]);

  // Initial status fetch & diagnostics check
  useEffect(() => {
    invoke<AppStatus>("get_status")
      .then((s) => setStatus(s))
      .catch((e) => console.error("Failed to get status:", e));

    invoke<DiagnosticChecks>("get_diagnostics")
      .then((diag) => {
        if (!diag.uinput_writable) {
          setShowUinputBanner(true);
        }
      })
      .catch((e) => console.error("Failed to run diagnostics check:", e));
  }, []);

  // Listen to Tauri backend events
  useEffect(() => {
    let unlistenSession: (() => void) | undefined;
    let unlistenStats: (() => void) | undefined;
    let unlistenRumble: (() => void) | undefined;
    let unlistenError: (() => void) | undefined;
    let unlistenInput: (() => void) | undefined;

    const setupListeners = async () => {
      try {
        unlistenSession = await listen<AppStatus>("session", (event) => {
          setStatus(event.payload);
        });

        unlistenStats = await listen<AppStatus>("stats", (event) => {
          setStatus(event.payload);
        });

        unlistenRumble = await listen<RumbleEvent>("rumble", (event) => {
          const { strong, weak, duration_ms } = event.payload;
          setStatus((prev) => ({
            ...prev,
            last_rumble: `${duration_ms}ms (S:${strong}, W:${weak})`,
          }));
        });

        unlistenError = await listen<string>("error", (event) => {
          showToast(`Error: ${event.payload}`);
        });

        unlistenInput = await listen<InputEventPayload>("input", (event) => {
          setInputState(event.payload);
        });
      } catch (err) {
        console.error("Failed to register Tauri event listeners:", err);
      }
    };

    setupListeners();

    return () => {
      if (unlistenSession) unlistenSession();
      if (unlistenStats) unlistenStats();
      if (unlistenRumble) unlistenRumble();
      if (unlistenError) unlistenError();
      if (unlistenInput) unlistenInput();
    };
  }, [showToast]);

  const handleReleaseAll = async () => {
    try {
      await invoke("release_all_inputs");
      setInputState(defaultInput);
      showToast("All inputs neutralized and active session released.");
    } catch (err: any) {
      showToast(`Failed to release inputs: ${err}`);
    }
  };

  const handleSetTarget = async (target: string) => {
    try {
      await invoke("set_target", { target });
      const pretty = target.toLowerCase().includes("xbox") ? "Xbox-compatible" : "PlayStation-compatible";
      setStatus((prev) => ({ ...prev, target: pretty }));
      showToast(`Switched target to ${pretty}`);
    } catch (err: any) {
      showToast(`Failed to set target: ${err}`);
    }
  };

  const getBadgeClass = () => {
    switch (status.state) {
      case "connected":
        return "badge-connected";
      case "waiting":
        return "badge-waiting";
      case "stalled":
        return "badge-stalled";
      default:
        return "badge-disconnected";
    }
  };

  return (
    <div className="app-layout">
      {/* Sidebar Navigation */}
      <Navigation
        currentTab={currentTab}
        onSelectTab={setCurrentTab}
        status={status}
        onReleaseAll={handleReleaseAll}
      />

      {/* Main Content Area */}
      <div className="main-wrapper">
        {/* Top Header Bar */}
        <header className="top-bar">
          <div className="top-bar-title">
            {currentTab === "dashboard" && "Dashboard"}
            {currentTab === "pair" && "Pair Phone"}
            {currentTab === "viewer" && "Controller Viewer"}
            {currentTab === "connections" && "Connections"}
            {currentTab === "settings" && "Settings"}
            {currentTab === "diagnostics" && "Diagnostics"}
          </div>

          <div className="top-bar-actions">
            <span className={`badge ${getBadgeClass()}`}>
              <span className={`status-dot ${status.state}`} />
              <span>{status.state}</span>
            </span>

            <span style={{ fontSize: "12px", color: "var(--text-muted)" }}>
              Target: <strong style={{ color: "var(--text-primary)" }}>{status.target}</strong>
            </span>
          </div>
        </header>

        {/* Screen Pane */}
        <main className="content-pane">
          {showUinputBanner && (
            <div
              style={{
                background: "rgba(239, 68, 68, 0.12)",
                border: "1px solid rgba(239, 68, 68, 0.4)",
                borderRadius: "var(--radius-sm)",
                padding: "16px 20px",
                marginBottom: "20px",
                display: "flex",
                flexDirection: "column",
                gap: "10px",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
                  <span style={{ fontSize: "18px" }}>⚠️</span>
                  <strong style={{ color: "#F87171", fontSize: "14px" }}>
                    Linux Device Permissions Required (/dev/uinput not accessible)
                  </strong>
                </div>
                <button
                  className="btn-secondary"
                  style={{ padding: "4px 8px", fontSize: "12px" }}
                  onClick={() => setShowUinputBanner(false)}
                >
                  ✕ Dismiss
                </button>
              </div>
              <div style={{ fontSize: "13px", color: "var(--text-secondary)", lineHeight: 1.5 }}>
                Padly cannot emulate virtual controllers until <code>/dev/uinput</code> and <code>/dev/uhid</code> permissions are configured. If you are running an <strong>AppImage</strong> or portable build, system udev rules must be configured once on your host:
              </div>
              <div
                style={{
                  background: "#030508",
                  border: "1px solid var(--border-subtle)",
                  borderRadius: "4px",
                  padding: "10px 14px",
                  fontFamily: "ui-monospace, monospace",
                  fontSize: "12px",
                  color: "#93C5FD",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                }}
              >
                <code>sudo ./scripts/setup-linux.sh</code>
                <button
                  className="btn-secondary"
                  style={{ padding: "4px 10px", fontSize: "11px" }}
                  onClick={() => {
                    navigator.clipboard.writeText("sudo ./scripts/setup-linux.sh");
                    showToast("Copied command to clipboard!");
                  }}
                >
                  Copy Command
                </button>
              </div>
              <div style={{ display: "flex", gap: "12px", alignItems: "center", marginTop: "2px" }}>
                <button
                  className="btn-secondary"
                  style={{ fontSize: "12px", padding: "6px 12px" }}
                  onClick={() => setCurrentTab("diagnostics")}
                >
                  View Full Environment Diagnostics →
                </button>
              </div>
            </div>
          )}

          {currentTab === "dashboard" && (
            <Dashboard
              status={status}
              onSetTarget={handleSetTarget}
              onReleaseAll={handleReleaseAll}
              onNavigateToPair={() => setCurrentTab("pair")}
            />
          )}

          {currentTab === "pair" && <PairPhone onShowToast={showToast} />}

          {currentTab === "viewer" && (
            <ControllerViewer
              input={inputState}
              modeLabel={status.target}
              onShowToast={showToast}
            />
          )}

          {currentTab === "connections" && <Connections onShowToast={showToast} />}

          {currentTab === "settings" && (
            <Settings
              onShowToast={showToast}
              onTargetChanged={(t) => {
                const pretty = t.toLowerCase().includes("xbox") ? "Xbox-compatible" : "PlayStation-compatible";
                setStatus((prev) => ({ ...prev, target: pretty }));
              }}
            />
          )}

          {currentTab === "diagnostics" && <Diagnostics onShowToast={showToast} />}
        </main>
      </div>

      {/* Toast Notification Banner */}
      {toastMessage && (
        <div className="toast">
          <span>ℹ️</span>
          <span>{toastMessage}</span>
        </div>
      )}
    </div>
  );
}

export default App;
