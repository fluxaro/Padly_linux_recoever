import React from "react";
import { invoke } from "@tauri-apps/api/core";
import { InputEventPayload } from "../types";
import { ControllerSvg } from "../components/ControllerSvg";

interface ControllerViewerProps {
  input: InputEventPayload;
  modeLabel: string;
  onShowToast: (msg: string) => void;
}

export const ControllerViewer: React.FC<ControllerViewerProps> = ({
  input,
  modeLabel,
  onShowToast,
}) => {
  const [testing, setTesting] = React.useState(false);

  const handleRunPadTest = async () => {
    setTesting(true);
    try {
      const res = await invoke<string>("run_pad_test");
      onShowToast(res);
    } catch (err: any) {
      onShowToast(`Pad test error: ${err}`);
    } finally {
      setTesting(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "20px" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <div>
          <h2 style={{ fontSize: "18px", fontWeight: "700" }}>Live Input & Controller Visualizer</h2>
          <p style={{ fontSize: "13px", color: "var(--text-muted)", marginTop: "2px" }}>
            Real-time visualization of analog sticks, triggers, buttons, mouse deltas, and keyboard usages.
          </p>
        </div>
        <button
          className="btn-secondary"
          onClick={handleRunPadTest}
          disabled={testing}
          style={{ display: "flex", alignItems: "center", gap: "8px" }}
        >
          <span>🧪</span>
          <span>{testing ? "Testing..." : "Run Hardware Pad Test"}</span>
        </button>
      </div>

      <ControllerSvg input={input} modeLabel={modeLabel} />
    </div>
  );
};
