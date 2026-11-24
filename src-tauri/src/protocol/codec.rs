//! Binary codec for Padly Protocol v1 and v1.1 wire frames.
//!
//! Specifications from PROTOCOL.md:
//! - All integers little-endian
//! - Inner Header (8 bytes): ver u8 (=1) | type u8 | seq u16 | ts u32 (ms, wraps)
//! - Unknown message types decode to Message::Unknown and must be ignored by callers.
//! - Wrong version, wrong length, or oversize TEXT returns CodecError.

use thiserror::Error;

pub const PROTOCOL_VERSION: u8 = 1;

// Message Types
pub const TYPE_STATE: u8 = 0x01;
pub const TYPE_PING: u8 = 0x02;
pub const TYPE_PONG: u8 = 0x03;
pub const TYPE_MOUSE: u8 = 0x04;
pub const TYPE_KEYS: u8 = 0x05;
pub const TYPE_TEXT: u8 = 0x06;
pub const TYPE_HELLO: u8 = 0x10;
pub const TYPE_HELLO_ACK: u8 = 0x11;
pub const TYPE_RUMBLE: u8 = 0x20;
pub const TYPE_PC_INFO: u8 = 0x21;
pub const TYPE_BYE: u8 = 0x30;
pub const TYPE_SYSTEM: u8 = 0x40;

/// Button bits for `buttons u32` in 0x01 STATE.
pub mod buttons {
    pub const A: u32 = 1 << 0;
    pub const B: u32 = 1 << 1;
    pub const X: u32 = 1 << 2;
    pub const Y: u32 = 1 << 3;
    pub const LB: u32 = 1 << 4;
    pub const RB: u32 = 1 << 5;
    pub const BACK: u32 = 1 << 6;
    pub const START: u32 = 1 << 7;
    pub const HOME: u32 = 1 << 8;
    pub const L3: u32 = 1 << 9;
    pub const R3: u32 = 1 << 10;
    pub const UP: u32 = 1 << 11;
    pub const DOWN: u32 = 1 << 12;
    pub const LEFT: u32 = 1 << 13;
    pub const RIGHT: u32 = 1 << 14;
    pub const SHARE: u32 = 1 << 15;
}

/// Mouse button bits for `mbuttons u8` in 0x04 MOUSE.
pub mod mouse_buttons {
    pub const LEFT: u8 = 1 << 0;
    pub const RIGHT: u8 = 1 << 1;
    pub const MIDDLE: u8 = 1 << 2;
    pub const BACK: u8 = 1 << 3;
    pub const FORWARD: u8 = 1 << 4;
}

/// Keyboard modifier bits for `modifiers u8` in 0x05 KEYS.
pub mod key_modifiers {
    pub const LCTRL: u8 = 1 << 0;
    pub const LSHIFT: u8 = 1 << 1;
    pub const LALT: u8 = 1 << 2;
    pub const LMETA: u8 = 1 << 3;
    pub const RCTRL: u8 = 1 << 4;
    pub const RSHIFT: u8 = 1 << 5;
    pub const RALT: u8 = 1 << 6;
    pub const RMETA: u8 = 1 << 7;
}

/// System action codes in 0x40 SYSTEM.
pub mod system_actions {
    pub const SET_VOLUME: u8 = 1;
    pub const TOGGLE_MUTE: u8 = 2;
    pub const PLAY_PAUSE: u8 = 3;
    pub const NEXT: u8 = 4;
    pub const PREV: u8 = 5;
    pub const PUSH_TO_TALK: u8 = 6;
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("packet too short: expected at least {expected} bytes, got {actual}")]
    TooShort { expected: usize, actual: usize },

    #[error("unsupported protocol version: expected 1, got {0}")]
    UnsupportedVersion(u8),

    #[error("invalid message length for type 0x{msg_type:02x}: expected {expected}, got {actual}")]
    InvalidLength {
        msg_type: u8,
        expected: usize,
        actual: usize,
    },

    #[error("oversize text: length {0} exceeds max 200 bytes")]
    OversizeText(usize),

    #[error("invalid utf-8 string: {0}")]
    InvalidUtf8(String),
}

/// Inner message header (8 bytes): ver u8 (=1) | type u8 | seq u16 | ts u32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub ver: u8,
    pub msg_type: u8,
    pub seq: u16,
    pub ts: u32,
}

impl Header {
    pub const SIZE: usize = 8;

    pub fn new(msg_type: u8, seq: u16, ts: u32) -> Self {
        Self {
            ver: PROTOCOL_VERSION,
            msg_type,
            seq,
            ts,
        }
    }

    pub fn encode_to(&self, buf: &mut Vec<u8>) {
        buf.push(self.ver);
        buf.push(self.msg_type);
        buf.extend_from_slice(&self.seq.to_le_bytes());
        buf.extend_from_slice(&self.ts.to_le_bytes());
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        if bytes.len() < Self::SIZE {
            return Err(CodecError::TooShort {
                expected: Self::SIZE,
                actual: bytes.len(),
            });
        }
        let ver = bytes[0];
        if ver != PROTOCOL_VERSION {
            return Err(CodecError::UnsupportedVersion(ver));
        }
        let msg_type = bytes[1];
        let seq = u16::from_le_bytes([bytes[2], bytes[3]]);
        let ts = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        Ok(Self {
            ver,
            msg_type,
            seq,
            ts,
        })
    }
}

// 0x01 STATE
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateMessage {
    pub header: Header,
    pub buttons: u32,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
    pub flags: u16,
}

// 0x02 PING
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PingMessage {
    pub header: Header,
}

// 0x03 PONG
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PongMessage {
    pub header: Header,
    pub echoed_seq: u16,
    pub echoed_ts: u32,
}

// 0x10 HELLO
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloMessage {
    pub header: Header,
    pub phone_salt: [u8; 8],
    pub name: String,
}

// 0x11 HELLO_ACK
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloAckMessage {
    pub header: Header,
    pub pc_salt: [u8; 8],
    pub accepted: u8,
    pub target: u8,
    pub pc_name: String,
}

// 0x20 RUMBLE
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RumbleMessage {
    pub header: Header,
    pub strong: u8,
    pub weak: u8,
    pub duration_ms: u16,
}

// 0x30 BYE
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByeMessage {
    pub header: Header,
}

// 0x04 MOUSE (v1.1)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseMessage {
    pub header: Header,
    pub dx: i16,
    pub dy: i16,
    pub wheel: i8,
    pub hwheel: i8,
    pub mbuttons: u8,
}

// 0x05 KEYS (v1.1)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeysMessage {
    pub header: Header,
    pub modifiers: u8,
    pub reserved: u8,
    pub keys: [u8; 6],
}

// 0x06 TEXT (v1.1)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMessage {
    pub header: Header,
    pub text: String,
}

// 0x40 SYSTEM (v1.1)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemMessage {
    pub header: Header,
    pub action: u8,
    pub value: u8,
}

// 0x21 PC_INFO (v1.1)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcInfoMessage {
    pub header: Header,
    pub volume: u8,
    pub muted: u8,
    pub target: u8,
    pub reserved: u8,
}

// Unknown message (MUST be ignored by callers)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownMessage {
    pub header: Header,
    pub raw_type: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    State(StateMessage),
    Ping(PingMessage),
    Pong(PongMessage),
    Hello(HelloMessage),
    HelloAck(HelloAckMessage),
    Rumble(RumbleMessage),
    Bye(ByeMessage),
    Mouse(MouseMessage),
    Keys(KeysMessage),
    Text(TextMessage),
    System(SystemMessage),
    PcInfo(PcInfoMessage),
    Unknown(UnknownMessage),
}

impl Message {
    pub fn header(&self) -> &Header {
        match self {
            Message::State(m) => &m.header,
            Message::Ping(m) => &m.header,
            Message::Pong(m) => &m.header,
            Message::Hello(m) => &m.header,
            Message::HelloAck(m) => &m.header,
            Message::Rumble(m) => &m.header,
            Message::Bye(m) => &m.header,
            Message::Mouse(m) => &m.header,
            Message::Keys(m) => &m.header,
            Message::Text(m) => &m.header,
            Message::System(m) => &m.header,
            Message::PcInfo(m) => &m.header,
            Message::Unknown(m) => &m.header,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        self.header().encode_to(&mut buf);
        match self {
            Message::State(m) => {
                buf.extend_from_slice(&m.buttons.to_le_bytes());
                buf.extend_from_slice(&m.lx.to_le_bytes());
                buf.extend_from_slice(&m.ly.to_le_bytes());
                buf.extend_from_slice(&m.rx.to_le_bytes());
                buf.extend_from_slice(&m.ry.to_le_bytes());
                buf.push(m.lt);
                buf.push(m.rt);
                buf.extend_from_slice(&m.flags.to_le_bytes());
            }
            Message::Ping(_) => {}
            Message::Pong(m) => {
                buf.extend_from_slice(&m.echoed_seq.to_le_bytes());
                buf.extend_from_slice(&m.echoed_ts.to_le_bytes());
            }
            Message::Hello(m) => {
                buf.extend_from_slice(&m.phone_salt);
                let name_bytes = m.name.as_bytes();
                buf.push(name_bytes.len() as u8);
                buf.extend_from_slice(name_bytes);
            }
            Message::HelloAck(m) => {
                buf.extend_from_slice(&m.pc_salt);
                buf.push(m.accepted);
                buf.push(m.target);
                let name_bytes = m.pc_name.as_bytes();
                buf.push(name_bytes.len() as u8);
                buf.extend_from_slice(name_bytes);
            }
            Message::Rumble(m) => {
                buf.push(m.strong);
                buf.push(m.weak);
                buf.extend_from_slice(&m.duration_ms.to_le_bytes());
            }
            Message::Bye(_) => {}
            Message::Mouse(m) => {
                buf.extend_from_slice(&m.dx.to_le_bytes());
                buf.extend_from_slice(&m.dy.to_le_bytes());
                buf.push(m.wheel as u8);
                buf.push(m.hwheel as u8);
                buf.push(m.mbuttons);
            }
            Message::Keys(m) => {
                buf.push(m.modifiers);
                buf.push(m.reserved);
                buf.extend_from_slice(&m.keys);
            }
            Message::Text(m) => {
                let bytes = m.text.as_bytes();
                buf.push(bytes.len() as u8);
                buf.extend_from_slice(bytes);
            }
            Message::System(m) => {
                buf.push(m.action);
                buf.push(m.value);
            }
            Message::PcInfo(m) => {
                buf.push(m.volume);
                buf.push(m.muted);
                buf.push(m.target);
                buf.push(m.reserved);
            }
            Message::Unknown(m) => {
                buf.extend_from_slice(&m.payload);
            }
        }
        buf
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let header = Header::decode(bytes)?;
        let payload = &bytes[Header::SIZE..];

        match header.msg_type {
            TYPE_STATE => {
                if payload.len() != 16 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_STATE,
                        expected: Header::SIZE + 16,
                        actual: bytes.len(),
                    });
                }
                let buttons = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let lx = i16::from_le_bytes([payload[4], payload[5]]);
                let ly = i16::from_le_bytes([payload[6], payload[7]]);
                let rx = i16::from_le_bytes([payload[8], payload[9]]);
                let ry = i16::from_le_bytes([payload[10], payload[11]]);
                let lt = payload[12];
                let rt = payload[13];
                let flags = u16::from_le_bytes([payload[14], payload[15]]);
                Ok(Message::State(StateMessage {
                    header,
                    buttons,
                    lx,
                    ly,
                    rx,
                    ry,
                    lt,
                    rt,
                    flags,
                }))
            }
            TYPE_PING => {
                if !payload.is_empty() {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_PING,
                        expected: Header::SIZE,
                        actual: bytes.len(),
                    });
                }
                Ok(Message::Ping(PingMessage { header }))
            }
            TYPE_PONG => {
                if payload.len() != 6 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_PONG,
                        expected: Header::SIZE + 6,
                        actual: bytes.len(),
                    });
                }
                let echoed_seq = u16::from_le_bytes([payload[0], payload[1]]);
                let echoed_ts =
                    u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]);
                Ok(Message::Pong(PongMessage {
                    header,
                    echoed_seq,
                    echoed_ts,
                }))
            }
            TYPE_HELLO => {
                if payload.len() < 9 {
                    return Err(CodecError::TooShort {
                        expected: Header::SIZE + 9,
                        actual: bytes.len(),
                    });
                }
                let mut phone_salt = [0u8; 8];
                phone_salt.copy_from_slice(&payload[0..8]);
                let name_len = payload[8] as usize;
                if payload.len() != 9 + name_len {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_HELLO,
                        expected: Header::SIZE + 9 + name_len,
                        actual: bytes.len(),
                    });
                }
                let name = std::str::from_utf8(&payload[9..9 + name_len])
                    .map_err(|e| CodecError::InvalidUtf8(e.to_string()))?
                    .to_string();
                Ok(Message::Hello(HelloMessage {
                    header,
                    phone_salt,
                    name,
                }))
            }
            TYPE_HELLO_ACK => {
                if payload.len() < 11 {
                    return Err(CodecError::TooShort {
                        expected: Header::SIZE + 11,
                        actual: bytes.len(),
                    });
                }
                let mut pc_salt = [0u8; 8];
                pc_salt.copy_from_slice(&payload[0..8]);
                let accepted = payload[8];
                let target = payload[9];
                let pc_name_len = payload[10] as usize;
                if payload.len() != 11 + pc_name_len {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_HELLO_ACK,
                        expected: Header::SIZE + 11 + pc_name_len,
                        actual: bytes.len(),
                    });
                }
                let pc_name = std::str::from_utf8(&payload[11..11 + pc_name_len])
                    .map_err(|e| CodecError::InvalidUtf8(e.to_string()))?
                    .to_string();
                Ok(Message::HelloAck(HelloAckMessage {
                    header,
                    pc_salt,
                    accepted,
                    target,
                    pc_name,
                }))
            }
            TYPE_RUMBLE => {
                if payload.len() != 4 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_RUMBLE,
                        expected: Header::SIZE + 4,
                        actual: bytes.len(),
                    });
                }
                let strong = payload[0];
                let weak = payload[1];
                let duration_ms = u16::from_le_bytes([payload[2], payload[3]]);
                Ok(Message::Rumble(RumbleMessage {
                    header,
                    strong,
                    weak,
                    duration_ms,
                }))
            }
            TYPE_BYE => {
                if !payload.is_empty() {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_BYE,
                        expected: Header::SIZE,
                        actual: bytes.len(),
                    });
                }
                Ok(Message::Bye(ByeMessage { header }))
            }
            TYPE_MOUSE => {
                if payload.len() != 7 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_MOUSE,
                        expected: Header::SIZE + 7,
                        actual: bytes.len(),
                    });
                }
                let dx = i16::from_le_bytes([payload[0], payload[1]]);
                let dy = i16::from_le_bytes([payload[2], payload[3]]);
                let wheel = payload[4] as i8;
                let hwheel = payload[5] as i8;
                let mbuttons = payload[6];
                Ok(Message::Mouse(MouseMessage {
                    header,
                    dx,
                    dy,
                    wheel,
                    hwheel,
                    mbuttons,
                }))
            }
            TYPE_KEYS => {
                if payload.len() != 8 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_KEYS,
                        expected: Header::SIZE + 8,
                        actual: bytes.len(),
                    });
                }
                let modifiers = payload[0];
                let reserved = payload[1];
                let mut keys = [0u8; 6];
                keys.copy_from_slice(&payload[2..8]);
                Ok(Message::Keys(KeysMessage {
                    header,
                    modifiers,
                    reserved,
                    keys,
                }))
            }
            TYPE_TEXT => {
                if payload.is_empty() {
                    return Err(CodecError::TooShort {
                        expected: Header::SIZE + 1,
                        actual: bytes.len(),
                    });
                }
                let text_len = payload[0] as usize;
                if text_len > 200 {
                    return Err(CodecError::OversizeText(text_len));
                }
                if payload.len() != 1 + text_len {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_TEXT,
                        expected: Header::SIZE + 1 + text_len,
                        actual: bytes.len(),
                    });
                }
                let text = std::str::from_utf8(&payload[1..1 + text_len])
                    .map_err(|e| CodecError::InvalidUtf8(e.to_string()))?
                    .to_string();
                Ok(Message::Text(TextMessage { header, text }))
            }
            TYPE_SYSTEM => {
                if payload.len() != 2 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_SYSTEM,
                        expected: Header::SIZE + 2,
                        actual: bytes.len(),
                    });
                }
                let action = payload[0];
                let value = payload[1];
                Ok(Message::System(SystemMessage {
                    header,
                    action,
                    value,
                }))
            }
            TYPE_PC_INFO => {
                if payload.len() != 4 {
                    return Err(CodecError::InvalidLength {
                        msg_type: TYPE_PC_INFO,
                        expected: Header::SIZE + 4,
                        actual: bytes.len(),
                    });
                }
                let volume = payload[0];
                let muted = payload[1];
                let target = payload[2];
                let reserved = payload[3];
                Ok(Message::PcInfo(PcInfoMessage {
                    header,
                    volume,
                    muted,
                    target,
                    reserved,
                }))
            }
            unknown_type => Ok(Message::Unknown(UnknownMessage {
                header,
                raw_type: unknown_type,
                payload: payload.to_vec(),
            })),
        }
    }
}

pub fn encode(msg: &Message) -> Vec<u8> {
    msg.encode()
}

pub fn decode(bytes: &[u8]) -> Result<Message, CodecError> {
    Message::decode(bytes)
}
