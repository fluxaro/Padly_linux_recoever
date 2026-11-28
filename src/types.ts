// TypeScript interfaces matching Tauri backend commands, events, and Protocol definitions.

export interface AppStatus {
  state: "disconnected" | "waiting" | "connected" | "stalled";
  connected_phone: string | null;
  transport: string | null;
  packets_per_sec: number;
  bytes_per_sec: number;
  loss_estimate: number;
  last_seen_age_ms: number;
  last_rumble: string | null;
  target: string;
}

export interface NetworkInterface {
  name: string;
  ip: string;
  is_default: boolean;
}

export interface PairedPhoneRecord {
  id: string;
  name: string;
  key: string;
  created_at: string;
  last_seen: string | null;
  last_transport: string | null;
}

export interface QrResult {
  url: string;
  svg: string;
  host: string;
}

export interface AppSettings {
  pc_name: string;
  target: string; // "xbox" | "ds4"
  mouse_sensitivity: number;
  ptt_key: string;
  volume_backend: string;
  start_with_login: boolean;
  start_minimized: boolean;
  log_level: string;
  udp_port: number;
  tcp_port: number;
}

export interface DiagnosticChecks {
  uinput_writable: boolean;
  uhid_writable: boolean;
  in_input_group: boolean;
  udev_rule_exists: boolean;
  modules_load_exists: boolean;
  bluetooth_active: boolean;
  os_name: string;
  session_type: string;
}

export interface FirewallRecommendation {
  detected: string;
  commands: string[];
  description: string;
}

export interface AdbStatus {
  available: boolean;
  deviceConnected: boolean;
  deviceSerial: string | null;
  reverseActive: boolean;
  lastError: string | null;
}

export interface RumbleEvent {
  strong: number;
  weak: number;
  duration_ms: number;
}

export interface InputEventPayload {
  buttons: number;
  lx: number;
  ly: number;
  rx: number;
  ry: number;
  lt: number;
  rt: number;
  mouse_dx: number;
  mouse_dy: number;
  mouse_wheel: number;
  mouse_buttons: number;
  keys: number[];
}

// Controller button bitmasks from PROTOCOL.md
export const BUTTONS = {
  SOUTH: 1 << 0, // A
  EAST: 1 << 1,  // B
  WEST: 1 << 2,  // X
  NORTH: 1 << 3, // Y
  LB: 1 << 4,
  RB: 1 << 5,
  LT_CLICK: 1 << 6,
  RT_CLICK: 1 << 7,
  SELECT: 1 << 8, // Back / Share
  START: 1 << 9,  // Options / Menu
  MODE: 1 << 10,  // Home / Guide / PS
  THUMBL: 1 << 11, // L3
  THUMBR: 1 << 12, // R3
  DPAD_UP: 1 << 13,
  DPAD_DOWN: 1 << 14,
  DPAD_LEFT: 1 << 15,
  DPAD_RIGHT: 1 << 16, // wait, 16-bit field in protocol:
  // In PROTOCOL.md:
  // bit 0: SOUTH (A)
  // bit 1: EAST (B)
  // bit 2: WEST (X)
  // bit 3: NORTH (Y)
  // bit 4: LB
  // bit 5: RB
  // bit 6: SELECT (Back)
  // bit 7: START
  // bit 8: MODE (Home)
  // bit 9: THUMBL (L3)
  // bit 10: THUMBR (R3)
  // bit 11: DPAD_UP
  // bit 12: DPAD_DOWN
  // bit 13: DPAD_LEFT
  // bit 14: DPAD_RIGHT
  // bit 15: SHARE (DS4)
} as const;

// Mouse button bits from PROTOCOL.md
export const MOUSE_BUTTONS = {
  LEFT: 1 << 0,
  RIGHT: 1 << 1,
  MIDDLE: 1 << 2,
  SIDE: 1 << 3,
  EXTRA: 1 << 4,
} as const;
