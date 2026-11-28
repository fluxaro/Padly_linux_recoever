//! Session manager per PROTOCOL.md v1 and v1.1.
//!
//! Handles:
//! - Handshake verification (0x01) against registered pairing keys.
//! - Session cipher key derivation (HKDF-SHA256) and monotonic counter validation.
//! - Message dispatch: STATE, MOUSE, KEYS, TEXT, SYSTEM, PING, BYE.
//! - Watchdog enforcement (300 ms zeroing, 5 s disconnect).
//! - Rumble polling and delivery to phone.
//! - Target hot-swapping (Xbox 360 / DualShock 4).
//! - Aggregate UI telemetry events broadcast every 500 ms.

use crate::pairing::PairingRegistry;
use crate::protocol::codec::{
    encode, Header, HelloAckMessage, Message, PcInfoMessage, PongMessage,
    RumbleMessage,
};
use crate::protocol::crypto::{
    derive_session_key, open_handshake, seal_handshake, SessionCipher,
};
use crate::service::system::SystemService;
use crate::service::watchdog::{SessionWatchdog, WatchdogState};
use crate::target::keyboard::DedicatedKeyboardWriter;
use crate::target::mouse::DedicatedMouseWriter;
use crate::target::{ControllerState, ControllerTarget, TargetKind};
use crate::transport::{FrameSender, IncomingFrame, PeerEndpoint, TransportKind};
use rand::RngCore;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::interval;

/// UI telemetry and lifecycle events.
#[derive(Debug, Clone)]
pub enum UiSessionEvent {
    SessionStarted {
        phone_name: String,
        transport: TransportKind,
    },
    SessionEnded,
    Stats {
        packets_per_sec: u32,
        bytes_per_sec: u32,
        estimated_loss_rate: f32,
        last_seen_age_ms: u32,
    },
    Rumble {
        strong: u8,
        weak: u8,
        duration_ms: u16,
    },
    InputState {
        buttons: u32,
        lx: i16,
        ly: i16,
        rx: i16,
        ry: i16,
        lt: u8,
        rt: u8,
        mouse_dx: i16,
        mouse_dy: i16,
        mouse_wheel: i8,
        mouse_buttons: u8,
        keys: Vec<u8>,
    },
    Error(String),
}

/// Active session state.
pub struct ActiveSession {
    pub phone_name: String,
    pub peer: PeerEndpoint,
    pub transport: TransportKind,
    pub sender: Arc<dyn FrameSender>,
    pub cipher: SessionCipher,
    pub watchdog: SessionWatchdog,
    pub last_state_seq: Option<u16>,
    // Stats tracking
    pub packets_window: u32,
    pub bytes_window: u32,
    pub expected_packets: u32,
    pub received_packets: u32,
}

/// Commands to the session manager.
pub enum SessionCommand {
    SetTarget(TargetKind),
    Disconnect,
    SetSmoothing(bool),
}

/// Adaptive stick smoother to counteract Wi-Fi micro-jitter without adding twitch lag.
#[derive(Debug, Clone, Default)]
pub struct StickSmoother {
    pub enabled: bool,
    last_lx: f32,
    last_ly: f32,
    last_rx: f32,
    last_ry: f32,
    has_prev: bool,
}

impl StickSmoother {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.has_prev = false;
        }
    }

    pub fn reset(&mut self) {
        self.has_prev = false;
    }

    pub fn filter(&mut self, lx: i16, ly: i16, rx: i16, ry: i16) -> (i16, i16, i16, i16) {
        if !self.enabled {
            return (lx, ly, rx, ry);
        }

        if !self.has_prev {
            self.last_lx = lx as f32;
            self.last_ly = ly as f32;
            self.last_rx = rx as f32;
            self.last_ry = ry as f32;
            self.has_prev = true;
            return (lx, ly, rx, ry);
        }

        // Fast-flick threshold: if user makes a quick twitch (> 8000 units in one frame), snap immediately
        let filter_axis = |cur: i16, prev: &mut f32| -> i16 {
            let cur_f = cur as f32;
            let diff = (cur_f - *prev).abs();
            if diff > 8000.0 {
                *prev = cur_f;
                cur
            } else {
                *prev = 0.82 * cur_f + 0.18 * *prev;
                prev.round().clamp(-32768.0, 32767.0) as i16
            }
        };

        (
            filter_axis(lx, &mut self.last_lx),
            filter_axis(ly, &mut self.last_ly),
            filter_axis(rx, &mut self.last_rx),
            filter_axis(ry, &mut self.last_ry),
        )
    }
}

/// Checks wrapping seq: returns true if incoming `seq` is newer than `last`.
pub fn is_seq_newer(seq: u16, last: u16) -> bool {
    let diff = seq.wrapping_sub(last);
    diff > 0 && diff < 0x8000
}

/// Session manager task runner.
pub struct SessionManager<R: PairingRegistry> {
    registry: Arc<R>,
    pc_name: String,
    current_target_kind: TargetKind,
    target: Box<dyn ControllerTarget>,
    mouse: Option<Arc<DedicatedMouseWriter>>,
    keyboard: Option<Arc<DedicatedKeyboardWriter>>,
    system: SystemService,
    ui_tx: broadcast::Sender<UiSessionEvent>,
    // Rate limit handshakes: IP/Peer -> last handshake time
    handshake_rate_limit: HashMap<String, Instant>,
    pub smoother: StickSmoother,
    pub buffer_pool: crate::transport::BufferPool,
}

#[allow(clippy::too_many_arguments)]
impl<R: PairingRegistry> SessionManager<R> {
    pub fn new(
        registry: Arc<R>,
        pc_name: String,
        target_kind: TargetKind,
        target: Box<dyn ControllerTarget>,
        mouse: Option<Arc<DedicatedMouseWriter>>,
        keyboard: Option<Arc<DedicatedKeyboardWriter>>,
        system: SystemService,
        ui_tx: broadcast::Sender<UiSessionEvent>,
    ) -> Self {
        Self {
            registry,
            pc_name,
            current_target_kind: target_kind,
            target,
            mouse,
            keyboard,
            system,
            ui_tx,
            handshake_rate_limit: HashMap::new(),
            smoother: StickSmoother::new(true),
            buffer_pool: crate::transport::BufferPool::new(32),
        }
    }

    /// Releases all inputs across all targets (gamepad, mouse, keyboard).
    pub fn release_all_inputs(&mut self) {
        self.smoother.reset();
        let _ = self.target.release_all();
        if let Some(m) = &self.mouse {
            let _ = m.release_all();
        }
        if let Some(k) = &self.keyboard {
            let _ = k.release_all();
        }
    }

    /// Hot-swaps the active controller target.
    pub fn set_target(&mut self, new_kind: TargetKind, new_target: Box<dyn ControllerTarget>) {
        if self.current_target_kind != new_kind {
            tracing::info!(old = ?self.current_target_kind, new = ?new_kind, "Hot-swapping controller target");
            self.release_all_inputs();
            self.current_target_kind = new_kind;
            self.target = new_target;
        }
    }

    /// Main event loop.
    pub async fn run(
        mut self,
        mut frame_rx: mpsc::Receiver<(IncomingFrame, Arc<dyn FrameSender>)>,
        mut cmd_rx: mpsc::Receiver<SessionCommand>,
        mut audio_rx: watch::Receiver<crate::service::system::AudioStatus>,
    ) {
        let mut active_session: Option<ActiveSession> = None;
        let mut ticker = interval(Duration::from_millis(10));
        let mut stats_ticker = interval(Duration::from_millis(500));

        loop {
            tokio::select! {
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        SessionCommand::SetTarget(kind) => {
                            tracing::info!(target = ?kind, "Target switch requested");
                            #[cfg(target_os = "linux")]
                            {
                                match kind {
                                    TargetKind::Xbox360 => {
                                        if let Ok(t) = crate::target::xbox360::Xbox360Target::new() {
                                            self.set_target(kind, Box::new(t));
                                        }
                                    }
                                    TargetKind::DualShock4 => {
                                        if let Ok(t) = crate::target::ds4::DualShock4Target::new() {
                                            self.set_target(kind, Box::new(t));
                                        }
                                    }
                                }
                            }
                            #[cfg(target_os = "windows")]
                            {
                                match kind {
                                    TargetKind::Xbox360 => {
                                        if let Ok(t) = crate::target::windows_vigem::WindowsXbox360Target::new() {
                                            self.set_target(kind, Box::new(t));
                                        }
                                    }
                                    TargetKind::DualShock4 => {
                                        if let Ok(t) = crate::target::windows_vigem::WindowsDualShock4Target::new() {
                                            self.set_target(kind, Box::new(t));
                                        }
                                    }
                                }
                            }
                        }
                        SessionCommand::Disconnect => {
                            if active_session.take().is_some() {
                                self.release_all_inputs();
                                let _ = self.ui_tx.send(UiSessionEvent::SessionEnded);
                            }
                        }
                        SessionCommand::SetSmoothing(enabled) => {
                            self.smoother.set_enabled(enabled);
                        }
                    }
                }

                Some((incoming, sender)) = frame_rx.recv() => {
                    self.handle_incoming_frame(incoming, sender, &mut active_session).await;
                }

                Ok(()) = audio_rx.changed() => {
                    let status = *audio_rx.borrow_and_update();
                    if let Some(session) = &mut active_session {
                        send_pc_info(session, status.volume, status.muted, self.current_target_kind);
                    }
                }

                _ = ticker.tick() => {
                    // 1. Poll rumble
                    if let Some(rumble) = self.target.poll_rumble()
                        && let Some(session) = &mut active_session
                    {
                        send_rumble(session, rumble.strong, rumble.weak, rumble.duration_ms);
                        let _ = self.ui_tx.send(UiSessionEvent::Rumble {
                            strong: rumble.strong,
                            weak: rumble.weak,
                            duration_ms: rumble.duration_ms,
                        });
                    }

                    // 2. Enforce watchdog
                    if let Some(session) = &mut active_session {
                        match session.watchdog.check() {
                            WatchdogState::Active => {}
                            WatchdogState::Stalled => {
                                self.release_all_inputs();
                            }
                            WatchdogState::Dead => {
                                tracing::warn!("Session watchdog expired after 5s silence; ending session");
                                self.release_all_inputs();
                                active_session = None;
                                let _ = self.ui_tx.send(UiSessionEvent::SessionEnded);
                            }
                        }
                    }
                }

                _ = stats_ticker.tick() => {
                    if let Some(session) = &mut active_session {
                        let pps = session.packets_window * 2;
                        let bps = session.bytes_window * 2;
                        let loss = if session.expected_packets > 0 {
                            let lost = session.expected_packets.saturating_sub(session.received_packets);
                            (lost as f32) / (session.expected_packets as f32)
                        } else {
                            0.0
                        };
                        let age_ms = session.watchdog.last_seen_age().as_millis() as u32;

                        let _ = self.ui_tx.send(UiSessionEvent::Stats {
                            packets_per_sec: pps,
                            bytes_per_sec: bps,
                            estimated_loss_rate: loss,
                            last_seen_age_ms: age_ms,
                        });

                        session.packets_window = 0;
                        session.bytes_window = 0;
                        session.expected_packets = 0;
                        session.received_packets = 0;
                    }
                }
            }
        }
    }

    /// Handles a single incoming frame.
    pub async fn handle_incoming_frame(
        &mut self,
        frame: IncomingFrame,
        sender: Arc<dyn FrameSender>,
        active_session: &mut Option<ActiveSession>,
    ) {
        if frame.bytes.is_empty() {
            self.buffer_pool.release(frame.bytes);
            return;
        }

        let first_byte = frame.bytes[0];
        match first_byte {
            0x01 => {
                self.handle_handshake(frame, sender, active_session).await;
            }
            0x02 => {
                self.handle_session_frame(frame, active_session).await;
            }
            _ => {
                self.buffer_pool.release(frame.bytes);
            }
        }
    }

    async fn handle_handshake(
        &mut self,
        frame: IncomingFrame,
        sender: Arc<dyn FrameSender>,
        active_session: &mut Option<ActiveSession>,
    ) {
        let peer_str = frame.peer.to_string();
        let now = Instant::now();
        if let Some(last_time) = self.handshake_rate_limit.get(&peer_str)
            && now.duration_since(*last_time) < Duration::from_millis(100)
        {
            tracing::debug!(peer = %peer_str, "Rate-limiting excessive handshake attempts");
            return;
        }
        self.handshake_rate_limit.insert(peer_str, now);

        let paired_phones = self.registry.list_paired();
        let mut matched_phone = None;
        let mut matched_hello = None;
        let mut matched_key = None;

        for phone in &paired_phones {
            if let Ok(plaintext) = open_handshake(phone.key.as_bytes(), &frame.bytes)
                && let Ok(Message::Hello(hello)) = Message::decode(&plaintext)
            {
                matched_phone = Some(phone.clone());
                matched_hello = Some(hello);
                matched_key = Some(phone.key.clone());
                break;
            }
        }

        let (phone, hello, key) = match (matched_phone, matched_hello, matched_key) {
            (Some(p), Some(h), Some(k)) => (p, h, k),
            _ => {
                tracing::debug!("Handshake failed: no matching registered pairing key");
                return;
            }
        };

        tracing::info!(phone = %phone.name, peer = %frame.peer, "Successful handshake from phone");

        self.release_all_inputs();

        let mut pc_salt = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut pc_salt);

        let session_key = derive_session_key(key.as_bytes(), &hello.phone_salt, &pc_salt);
        let session_cipher = SessionCipher::new(session_key);

        let ack = HelloAckMessage {
            header: Header::new(
                crate::protocol::codec::TYPE_HELLO_ACK,
                0,
                0,
            ),
            pc_salt,
            accepted: 1,
            target: match self.current_target_kind {
                TargetKind::Xbox360 => 0,
                TargetKind::DualShock4 => 1,
            },
            pc_name: self.pc_name.clone(),
        };

        let ack_plain = encode(&Message::HelloAck(ack));
        if let Ok(ack_wire) = seal_handshake(key.as_bytes(), &ack_plain) {
            let _ = sender.send_frame(&frame.peer, &ack_wire);
        }

        let mut new_session = ActiveSession {
            phone_name: phone.name.clone(),
            peer: frame.peer.clone(),
            transport: frame.transport_kind,
            sender: Arc::clone(&sender),
            cipher: session_cipher,
            watchdog: SessionWatchdog::new(),
            last_state_seq: None,
            packets_window: 1,
            bytes_window: frame.bytes.len() as u32,
            expected_packets: 1,
            received_packets: 1,
        };

        let audio_status = self.system.audio_status();
        send_pc_info(
            &mut new_session,
            audio_status.volume,
            audio_status.muted,
            self.current_target_kind,
        );

        let _ = self.ui_tx.send(UiSessionEvent::SessionStarted {
            phone_name: phone.name,
            transport: frame.transport_kind,
        });

        *active_session = Some(new_session);
    }

    async fn handle_session_frame(
        &mut self,
        mut frame: IncomingFrame,
        active_session: &mut Option<ActiveSession>,
    ) {
        let session = match active_session {
            Some(s) => s,
            None => {
                self.buffer_pool.release(frame.bytes);
                return;
            }
        };

        if session.peer != frame.peer {
            self.buffer_pool.release(frame.bytes);
            return;
        }

        let plain = match session.cipher.open_in_place(&mut frame.bytes) {
            Some(p) => p,
            None => {
                tracing::debug!("Failed to decrypt or authenticate session frame");
                self.buffer_pool.release(frame.bytes);
                return;
            }
        };

        let message = match Message::decode(plain) {
            Ok(res) => res,
            Err(e) => {
                tracing::debug!(error = %e, "Failed to decode session message");
                self.buffer_pool.release(frame.bytes);
                return;
            }
        };

        session.watchdog.touch();
        session.packets_window += 1;
        session.bytes_window += frame.bytes.len() as u32;
        session.received_packets += 1;

        match message {
            Message::State(state) => {
                let seq = state.header.seq;
                let accept = match session.last_state_seq {
                    Some(last) => is_seq_newer(seq, last),
                    None => true,
                };
                if accept {
                    session.last_state_seq = Some(seq);
                    let (slx, sly, srx, sry) = self.smoother.filter(state.lx, state.ly, state.rx, state.ry);
                    let mut ctrl_state = ControllerState::from(&state);
                    ctrl_state.lx = slx;
                    ctrl_state.ly = sly;
                    ctrl_state.rx = srx;
                    ctrl_state.ry = sry;
                    let _ = self.target.apply(&ctrl_state);
                    let _ = self.ui_tx.send(UiSessionEvent::InputState {
                        buttons: state.buttons,
                        lx: slx,
                        ly: sly,
                        rx: srx,
                        ry: sry,
                        lt: state.lt,
                        rt: state.rt,
                        mouse_dx: 0,
                        mouse_dy: 0,
                        mouse_wheel: 0,
                        mouse_buttons: 0,
                        keys: vec![],
                    });
                } else {
                    tracing::trace!(seq = seq, "Dropping stale STATE frame");
                }
            }
            Message::Mouse(mouse) => {
                let _ = self.ui_tx.send(UiSessionEvent::InputState {
                    buttons: 0,
                    lx: 0,
                    ly: 0,
                    rx: 0,
                    ry: 0,
                    lt: 0,
                    rt: 0,
                    mouse_dx: mouse.dx,
                    mouse_dy: mouse.dy,
                    mouse_wheel: mouse.wheel,
                    mouse_buttons: mouse.mbuttons,
                    keys: vec![],
                });
                if let Some(m) = &self.mouse {
                    let _ = m.send_mouse(
                        mouse.dx,
                        mouse.dy,
                        mouse.wheel,
                        mouse.hwheel,
                        mouse.mbuttons,
                    );
                }
            }
            Message::Keys(keys) => {
                let _ = self.ui_tx.send(UiSessionEvent::InputState {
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
                    keys: keys.keys.to_vec(),
                });
                if let Some(k) = &self.keyboard {
                    let _ = k.send_keys(keys.modifiers, keys.keys);
                }
            }
            Message::Text(text) => {
                if let Some(k) = &self.keyboard {
                    let _ = k.type_text(text.text);
                }
            }
            Message::System(sys) => {
                self.system.handle_action(
                    sys.action,
                    sys.value,
                    self.keyboard.as_deref(),
                );
            }
            Message::Ping(ping) => {
                let pong = PongMessage {
                    header: Header::new(
                        crate::protocol::codec::TYPE_PONG,
                        0,
                        0,
                    ),
                    echoed_seq: ping.header.seq,
                    echoed_ts: ping.header.ts,
                };
                let pong_plain = encode(&Message::Pong(pong));
                if let Ok(wire) = session.cipher.seal(&pong_plain) {
                    let _ = session.sender.send_frame(&session.peer, &wire);
                }
            }
            Message::Bye(_) => {
                tracing::info!("Received BYE from phone; closing session");
                self.release_all_inputs();
                *active_session = None;
                let _ = self.ui_tx.send(UiSessionEvent::SessionEnded);
            }
            Message::Unknown(t) => {
                tracing::trace!(msg_type = t.raw_type, "Ignoring unknown message type");
            }
            _ => {}
        }

        self.buffer_pool.release(frame.bytes);
    }
}

fn send_pc_info(
    session: &mut ActiveSession,
    volume: u8,
    muted: bool,
    target: TargetKind,
) {
    let msg = PcInfoMessage {
        header: Header::new(
            crate::protocol::codec::TYPE_PC_INFO,
            0,
            0,
        ),
        volume,
        muted: if muted { 1 } else { 0 },
        target: match target {
            TargetKind::Xbox360 => 0,
            TargetKind::DualShock4 => 1,
        },
        reserved: 0,
    };
    let plain = encode(&Message::PcInfo(msg));
    if let Ok(wire) = session.cipher.seal(&plain) {
        let _ = session.sender.send_frame(&session.peer, &wire);
    }
}

fn send_rumble(
    session: &mut ActiveSession,
    strong: u8,
    weak: u8,
    duration_ms: u16,
) {
    let msg = RumbleMessage {
        header: Header::new(
            crate::protocol::codec::TYPE_RUMBLE,
            0,
            0,
        ),
        strong,
        weak,
        duration_ms,
    };
    let plain = encode(&Message::Rumble(msg));
    if let Ok(wire) = session.cipher.seal(&plain) {
        let _ = session.sender.send_frame(&session.peer, &wire);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing::{InMemoryPairingRegistry, PairedPhone};
    use crate::protocol::codec::{ByeMessage, HelloMessage, PingMessage, StateMessage};
    use crate::protocol::crypto::{open_handshake, seal_handshake, PairingKey, PhoneSessionCipher};
    use std::io;
    use std::sync::Mutex;

    type SentFrameList = Arc<Mutex<Vec<(PeerEndpoint, Vec<u8>)>>>;

    #[derive(Default)]
    struct MockTarget {
        states: Arc<Mutex<Vec<ControllerState>>>,
        released: Arc<Mutex<bool>>,
    }

    impl ControllerTarget for MockTarget {
        fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
            self.states.lock().unwrap().push(*state);
            Ok(())
        }
        fn release_all(&mut self) -> io::Result<()> {
            *self.released.lock().unwrap() = true;
            Ok(())
        }
        fn poll_rumble(&mut self) -> Option<crate::target::Rumble> {
            None
        }
        fn name(&self) -> &'static str {
            "MockTarget"
        }
    }

    #[derive(Clone, Default)]
    struct MockSender {
        sent: SentFrameList,
    }

    impl FrameSender for MockSender {
        fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()> {
            self.sent.lock().unwrap().push((peer.clone(), frame.to_vec()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn test_handshake_success_and_wrong_key() {
        let registry = Arc::new(InMemoryPairingRegistry::new());
        let phone_key = PairingKey::new([0xAA; 32]);
        registry.add(PairedPhone {
            id: "phone-1".into(),
            name: "Test Phone".into(),
            key: phone_key.clone(),
        });

        let (ui_tx, _ui_rx) = broadcast::channel(16);
        #[cfg(target_os = "linux")]
        let (audio_service, _audio_rx) = SystemService::new(None, evdev::KeyCode::KEY_F13);
        #[cfg(not(target_os = "linux"))]
        let (audio_service, _audio_rx) = SystemService::new(None, 0x64);

        let target = Box::new(MockTarget::default());
        let mut mgr = SessionManager::new(
            registry,
            "Padly-PC".into(),
            TargetKind::Xbox360,
            target,
            None,
            None,
            audio_service,
            ui_tx,
        );

        let sender = Arc::new(MockSender::default());
        let mut active_session = None;

        // 1. Handshake with wrong key: should produce no reply
        let wrong_key = [0xBB; 32];
        let hello = HelloMessage {
            header: Header::new(crate::protocol::codec::TYPE_HELLO, 1, 100),
            phone_salt: [1u8; 8],
            name: "Evil Phone".into(),
        };
        let hello_bytes = encode(&Message::Hello(hello));
        let wrong_wire = seal_handshake(&wrong_key, &hello_bytes).unwrap();

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: wrong_wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        assert!(active_session.is_none());
        assert!(sender.sent.lock().unwrap().is_empty());

        // 2. Handshake with correct key from peer 2: should succeed, reply HELLO_ACK and PC_INFO
        let correct_hello = HelloMessage {
            header: Header::new(crate::protocol::codec::TYPE_HELLO, 2, 101),
            phone_salt: [2u8; 8],
            name: "Test Phone".into(),
        };
        let correct_bytes = encode(&Message::Hello(correct_hello));
        let correct_wire = seal_handshake(phone_key.as_bytes(), &correct_bytes).unwrap();

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(2),
                bytes: correct_wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        assert!(active_session.is_some());
        let sent = sender.sent.lock().unwrap().clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].1[0], 0x01); // Handshake frame
        assert_eq!(sent[1].1[0], 0x02); // Session frame
    }

    #[tokio::test]
    async fn test_session_state_and_ping_pong() {
        let registry = Arc::new(InMemoryPairingRegistry::new());
        let phone_key = PairingKey::new([0x33; 32]);
        registry.add(PairedPhone {
            id: "phone-1".into(),
            name: "Test Phone".into(),
            key: phone_key.clone(),
        });

        let (ui_tx, _ui_rx) = broadcast::channel(16);
        #[cfg(target_os = "linux")]
        let (audio_service, _audio_rx) = SystemService::new(None, evdev::KeyCode::KEY_F13);
        #[cfg(not(target_os = "linux"))]
        let (audio_service, _audio_rx) = SystemService::new(None, 0x64);

        let states_arc = Arc::new(Mutex::new(Vec::new()));
        let mock_target = MockTarget {
            states: states_arc.clone(),
            ..Default::default()
        };

        let mut mgr = SessionManager::new(
            registry,
            "Padly-PC".into(),
            TargetKind::Xbox360,
            Box::new(mock_target),
            None,
            None,
            audio_service,
            ui_tx,
        );

        let sender = Arc::new(MockSender::default());
        let mut active_session = None;

        // Perform Handshake
        let phone_salt = [7u8; 8];
        let hello = HelloMessage {
            header: Header::new(crate::protocol::codec::TYPE_HELLO, 1, 100),
            phone_salt,
            name: "Test Phone".into(),
        };
        let hello_bytes = encode(&Message::Hello(hello));
        let wire = seal_handshake(phone_key.as_bytes(), &hello_bytes).unwrap();

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        // 1. Send STATE
        let state_msg = StateMessage {
            header: Header::new(crate::protocol::codec::TYPE_STATE, 10, 200),
            buttons: 0x01,
            lx: 1000,
            ly: -2000,
            rx: 0,
            ry: 0,
            lt: 128,
            rt: 0,
            flags: 0,
        };
        let state_bytes = encode(&Message::State(state_msg));

        // Decode HELLO_ACK from sent frames to get actual pc_salt
        let sent_frames = sender.sent.lock().unwrap().clone();
        let ack_wire = &sent_frames[0].1;
        let ack_plain = open_handshake(phone_key.as_bytes(), ack_wire).unwrap();
        let ack_msg = match Message::decode(&ack_plain).unwrap() {
            Message::HelloAck(ack) => ack,
            _ => panic!("Expected HelloAck"),
        };

        // Client derives session key using phone_salt and pc_salt from HELLO_ACK
        let client_key = derive_session_key(phone_key.as_bytes(), &phone_salt, &ack_msg.pc_salt);
        let mut client_cipher = PhoneSessionCipher::new(client_key);

        let state_wire = client_cipher.seal(&state_bytes);

        // Feed to manager
        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: state_wire.clone(),
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        // Verify state was applied to target
        let recorded = states_arc.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].buttons, 0x01);
        assert_eq!(recorded[0].lx, 1000);
        assert_eq!(recorded[0].ly, -2000);

        // Test stale/replayed frame: should be rejected
        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: state_wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;
        // Still 1 recorded state (replayed frame dropped)
        assert_eq!(states_arc.lock().unwrap().len(), 1);

        // 2. Test Ping -> Pong
        let ping = PingMessage {
            header: Header::new(crate::protocol::codec::TYPE_PING, 42, 500),
        };
        let ping_bytes = encode(&Message::Ping(ping));
        let ping_wire = client_cipher.seal(&ping_bytes);

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: ping_wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        let sent_frames = sender.sent.lock().unwrap().clone();
        // Index 0: HELLO_ACK, Index 1: PC_INFO, Index 2: PONG
        assert_eq!(sent_frames.len(), 3);
        let pong_wire = &sent_frames[2].1;
        let pong_plain = client_cipher.open(pong_wire).unwrap();
        let pong_msg = Message::decode(&pong_plain).unwrap();
        if let Message::Pong(p) = pong_msg {
            assert_eq!(p.echoed_seq, 42);
            assert_eq!(p.echoed_ts, 500);
        } else {
            panic!("Expected Pong message");
        }

        // 3. Test BYE message ends session cleanly
        let bye = ByeMessage {
            header: Header::new(crate::protocol::codec::TYPE_BYE, 43, 600),
        };
        let bye_bytes = encode(&Message::Bye(bye));
        let bye_wire = client_cipher.seal(&bye_bytes);

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: bye_wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        assert!(active_session.is_none());

        // Verify is_seq_newer logic
        assert!(is_seq_newer(11, 10));
        assert!(!is_seq_newer(10, 10));
        assert!(!is_seq_newer(9, 10));
        assert!(is_seq_newer(1, 65535)); // wrapping check
    }

    #[tokio::test]
    async fn test_watchdog_neutralization_and_session_replacement() {
        let registry = Arc::new(InMemoryPairingRegistry::new());
        let phone_key = PairingKey::new([0x77; 32]);
        registry.add(PairedPhone {
            id: "phone-1".into(),
            name: "Phone 1".into(),
            key: phone_key.clone(),
        });
        let phone_key_2 = PairingKey::new([0x88; 32]);
        registry.add(PairedPhone {
            id: "phone-2".into(),
            name: "Phone 2".into(),
            key: phone_key_2.clone(),
        });

        let (ui_tx, _ui_rx) = broadcast::channel(16);
        #[cfg(target_os = "linux")]
        let (audio_service, _audio_rx) = SystemService::new(None, evdev::KeyCode::KEY_F13);
        #[cfg(not(target_os = "linux"))]
        let (audio_service, _audio_rx) = SystemService::new(None, 0x64);

        let released_arc = Arc::new(Mutex::new(false));
        let mock_target = MockTarget {
            released: released_arc.clone(),
            ..Default::default()
        };

        let mut mgr = SessionManager::new(
            registry,
            "Padly-PC".into(),
            TargetKind::Xbox360,
            Box::new(mock_target),
            None,
            None,
            audio_service,
            ui_tx,
        );

        let sender = Arc::new(MockSender::default());
        let mut active_session = None;

        // Connect Phone 1
        let hello = HelloMessage {
            header: Header::new(crate::protocol::codec::TYPE_HELLO, 1, 100),
            phone_salt: [1u8; 8],
            name: "Phone 1".into(),
        };
        let wire = seal_handshake(phone_key.as_bytes(), &encode(&Message::Hello(hello))).unwrap();

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(1),
                bytes: wire,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        assert_eq!(active_session.as_ref().unwrap().phone_name, "Phone 1");
        *released_arc.lock().unwrap() = false;

        // Connect Phone 2 while Phone 1 is active: must release all inputs and replace session
        let hello_2 = HelloMessage {
            header: Header::new(crate::protocol::codec::TYPE_HELLO, 2, 200),
            phone_salt: [2u8; 8],
            name: "Phone 2".into(),
        };
        let wire_2 = seal_handshake(phone_key_2.as_bytes(), &encode(&Message::Hello(hello_2))).unwrap();

        mgr.handle_incoming_frame(
            IncomingFrame {
                transport_kind: TransportKind::InMemory,
                peer: PeerEndpoint::InMemory(2),
                bytes: wire_2,
            },
            sender.clone(),
            &mut active_session,
        )
        .await;

        assert_eq!(active_session.as_ref().unwrap().phone_name, "Phone 2");
        assert!(*released_arc.lock().unwrap()); // Verified all inputs were released on session replacement!
    }

    #[test]
    fn test_stick_smoother_behavior() {
        let mut smoother = StickSmoother::new(true);

        // First sample passes through
        let (lx, ly, rx, ry) = smoother.filter(1000, -1000, 500, -500);
        assert_eq!((lx, ly, rx, ry), (1000, -1000, 500, -500));

        // Small jitter variation is smoothed via EMA (0.82 * cur + 0.18 * prev)
        let (lx2, _, _, _) = smoother.filter(1100, -1000, 500, -500);
        assert!(lx2 < 1100 && lx2 > 1000, "Smoothed lx: {}", lx2);

        // Fast flick (> 8000 delta) snaps immediately without EMA lag
        let (lx3, _, _, _) = smoother.filter(15000, -1000, 500, -500);
        assert_eq!(lx3, 15000, "Fast flick snapped immediately");

        // Disabling smoothing returns exact raw input
        smoother.set_enabled(false);
        let (lx4, _, _, _) = smoother.filter(15050, 0, 0, 0);
        assert_eq!(lx4, 15050);
    }

    #[test]
    fn test_crypto_open_in_place() {
        let key = [42u8; 32];
        let mut tx_cipher = SessionCipher::new(key);
        let mut rx_cipher = PhoneSessionCipher::new(key);

        let payload = b"zero-allocation-in-place-test-frame";
        let mut wire = tx_cipher.seal(payload).expect("seal frame");

        let plain = rx_cipher.open_in_place(&mut wire).expect("open in place");
        assert_eq!(plain, payload);
    }
}
