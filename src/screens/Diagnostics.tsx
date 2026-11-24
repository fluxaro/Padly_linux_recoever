import React, { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DiagnosticChecks, AppSettings } from "../types";

interface DiagnosticsProps {
  onShowToast: (msg: string) => void;
}

export const Diagnostics: React.FC<DiagnosticsProps> = ({ onShowToast }) => {
  const [checks, setChecks] = useState<DiagnosticChecks | null>(null);
  const [logs, setLogs] = useState<string[]>([]);
  const [logFilter, setLogFilter] = useState<string>("ALL");
  const [searchTerm, setSearchTerm] = useState("");
  const [runningTest, setRunningTest] = useState(false);
  const [testResult, setTestResult] = useState<string | null>(null);

  const fetchDiagnostics = async () => {
    try {
      const c = await invoke<DiagnosticChecks>("get_diagnostics");
      setChecks(c);
      const l = await invoke<string[]>("get_logs");
      setLogs(l);
    } catch (e) {
      console.error(e);
    }
  };

  useEffect(() => {
    fetchDiagnostics();
    const interval = setInterval(fetchDiagnostics, 2000);
    return () => clearInterval(interval);
  }, []);

  const handleRunPadTest = async () => {
    setRunningTest(true);
    setTestResult(null);
    try {
      const res = await invoke<string>("run_pad_test");
      setTestResult(res);
      onShowToast(res);
    } catch (err: any) {
      setTestResult(`Error: ${err}`);
      onShowToast(`Test failed: ${err}`);
    } finally {
      setRunningTest(false);
      fetchDiagnostics();
    }
  };

  const handleCopyDiagnostics = async () => {
    try {
      const settings = await invoke<AppSettings>("get_settings");
      // Sanitize settings: do NOT include any private keys
      const sanitized = {
        timestamp: new Date().toISOString(),
        systemAudit: checks,
        settings: {
          pc_name: settings.pc_name,
          target: settings.target,
          mouse_sensitivity: settings.mouse_sensitivity,
          ptt_key: settings.ptt_key,
          volume_backend: settings.volume_backend,
          log_level: settings.log_level,
          udp_port: settings.udp_port,
          tcp_port: settings.tcp_port,
        },
        recentLogs: logs.slice(-50),
      };

      navigator.clipboard.writeText(JSON.stringify(sanitized, null, 2));
      onShowToast("Sanitized diagnostics copied to clipboard (no secrets)!");
    } catch (err: any) {
      onShowToast(`Failed to copy diagnostics: ${err}`);
    }
  };

  const filteredLogs = logs.filter((line) => {
    if (logFilter !== "ALL" && !line.toUpperCase().includes(`[${logFilter}]`)) {
      return false;
    }
    if (searchTerm && !line.toLowerCase().includes(searchTerm.toLowerCase())) {
      return false;
    }
    return true;
  });

  const renderBadge = (ok: boolean, okText = "OK", failText = "MISSING") => (
    <span
      style={{
        padding: "3px 8px",
        borderRadius: "var(--radius-sm)",
        fontSize: "11px",
        fontWeight: 700,
        backgroundColor: ok ? "rgba(16, 185, 129, 0.15)" : "rgba(239, 68, 68, 0.15)",
        color: ok ? "var(--success)" : "var(--danger)",
        border: `1px solid ${ok ? "rgba(16, 185, 129, 0.3)" : "rgba(239, 68, 68, 0.3)"}`,
      }}
    >
      {ok ? `✓ ${okText}` : `✗ ${failText}`}
    </span>
  );

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "24px" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <div>
          <h2 style={{ fontSize: "18px", fontWeight: "700" }}>System Diagnostics & Live Logs</h2>
          <p style={{ fontSize: "13px", color: "var(--text-muted)", marginTop: "2px" }}>
            Audit Linux kernel device nodes, input group membership, and inspect receiver logs.
          </p>
        </div>
        <div style={{ display: "flex", gap: "10px" }}>
          <button className="btn-secondary" onClick={handleCopyDiagnostics}>
            📋 Copy Diagnostics
          </button>
          <button className="btn-primary" onClick={handleRunPadTest} disabled={runningTest}>
            🧪 {runningTest ? "Running Test..." : "Run Pad Test"}
          </button>
        </div>
      </div>

      {testResult && (
        <div
          style={{
            background: testResult.includes("Error") ? "rgba(239, 68, 68, 0.15)" : "rgba(16, 185, 129, 0.15)",
            border: `1px solid ${testResult.includes("Error") ? "var(--danger)" : "var(--success)"}`,
            padding: "12px 16px",
            borderRadius: "var(--radius-sm)",
            fontSize: "13px",
            color: "#fff",
          }}
        >
          <strong>Pad Test Result:</strong> {testResult}
        </div>
      )}

      {/* Hardware & OS Audit Checklist */}
      <div className="card">
        <div className="card-title">
          <span>🔍</span>
          <span>Linux Environment & Device Audit</span>
        </div>

        <div className="grid-2" style={{ marginTop: "14px" }}>
          <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>Operating System</span>
              <span style={{ fontWeight: 600 }}>{checks?.os_name || "Linux"}</span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>Session Type</span>
              <span style={{ fontWeight: 600, textTransform: "uppercase" }}>{checks?.session_type || "Unknown"}</span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>/dev/uinput (Xbox / Mouse / Keyboard)</span>
              {renderBadge(!!checks?.uinput_writable, "WRITABLE", "NOT WRITABLE")}
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>/dev/uhid (PlayStation / DS4)</span>
              {renderBadge(!!checks?.uhid_writable, "WRITABLE", "NOT WRITABLE")}
            </div>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>User in 'input' Group</span>
              {renderBadge(!!checks?.in_input_group, "MEMBER", "NOT IN GROUP")}
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>/etc/udev/rules.d/99-padly.rules</span>
              {renderBadge(!!checks?.udev_rule_exists, "EXISTS", "MISSING")}
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>/etc/modules-load.d/padly.conf</span>
              {renderBadge(!!checks?.modules_load_exists, "EXISTS", "MISSING")}
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>Bluetooth Service</span>
              {renderBadge(!!checks?.bluetooth_active, "ACTIVE", "INACTIVE")}
            </div>
          </div>
        </div>
      </div>

      {/* Live Log Viewer */}
      <div className="card" style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <div className="card-title" style={{ margin: 0 }}>
            <span>📜</span>
            <span>Receiver Diagnostics Log</span>
          </div>

          <div style={{ display: "flex", gap: "10px", alignItems: "center" }}>
            {/* Level selector */}
            <select
              value={logFilter}
              onChange={(e) => setLogFilter(e.target.value)}
              style={{ width: "100px", padding: "4px 8px", fontSize: "12px" }}
            >
              <option value="ALL">All Levels</option>
              <option value="INFO">Info</option>
              <option value="DEBUG">Debug</option>
              <option value="WARN">Warn</option>
              <option value="ERROR">Error</option>
            </select>

            <input
              type="text"
              placeholder="Search logs..."
              value={searchTerm}
              onChange={(e) => setSearchTerm(e.target.value)}
              style={{ width: "160px", padding: "4px 8px", fontSize: "12px" }}
            />

            <button
              className="btn-secondary"
              style={{ padding: "4px 8px", fontSize: "12px" }}
              onClick={() => setLogs([])}
            >
              Clear
            </button>
          </div>
        </div>

        <div
          style={{
            height: "260px",
            background: "#030508",
            border: "1px solid var(--border-subtle)",
            borderRadius: "var(--radius-sm)",
            padding: "12px",
            overflowY: "auto",
            fontFamily: "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace",
            fontSize: "12px",
            lineHeight: 1.6,
            color: "#CBD5E1",
          }}
        >
          {filteredLogs.length === 0 ? (
            <div style={{ color: "var(--text-muted)", textAlign: "center", paddingTop: "80px" }}>
              No log messages matching filter
            </div>
          ) : (
            filteredLogs.map((log, idx) => {
              let color = "#CBD5E1";
              if (log.includes("[ERROR]")) color = "#F87171";
              else if (log.includes("[WARN]")) color = "#FBBF24";
              else if (log.includes("[DEBUG]")) color = "#93C5FD";
              return (
                <div key={idx} style={{ color, whiteSpace: "pre-wrap", wordBreak: "break-all" }}>
                  {log}
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
