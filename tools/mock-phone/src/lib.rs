//! Padly Mock Phone Library
//!
//! Emulates a phone client running the Padly Protocol (v1 & v1.1).
//! Connects via UDP or TCP, performs handshake, runs heartbeats and pings,
//! prints RTT and received PC_INFO/RUMBLE, and executes specified test scenarios.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use padly_lib::protocol::codec::{
    encode, mouse_buttons, system_actions, Header, HelloMessage, Message,
    MouseMessage, PingMessage, StateMessage, SystemMessage, TextMessage, TYPE_HELLO,
    TYPE_MOUSE, TYPE_PING, TYPE_STATE, TYPE_SYSTEM, TYPE_TEXT,
};
use padly_lib::protocol::crypto::{
    derive_session_key, open_handshake, seal_handshake, PhoneSessionCipher,
};
use padly_lib::protocol::framing::StreamDeframer;
use rand::RngCore;
use std::env;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Mutex;
use tokio::time::sleep;

#[derive(Debug, Clone)]
pub struct MockConfig {
    pub host: String,
    pub port: u16,
    pub key: [u8; 32],
    pub is_bad_key: bool,
    pub transport: String,
    pub scenario: String,
}

impl MockConfig {
    pub fn parse_from_args() -> Result<Self, String> {
        let args: Vec<String> = env::args().collect();
        let mut host = "127.0.0.1".to_string();
        let mut port = 47820;
        let mut port_explicit = false;
        let mut key = [0u8; 32];
        let mut is_bad_key = false;
        let mut transport = "udp".to_string();
        let mut scenario = "sweep".to_string();

        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--host" => {
                    if i + 1 < args.len() {
                        host = args[i + 1].clone();
                        i += 1;
                    }
                }
                "--port" => {
                    if i + 1 < args.len() {
                        port = args[i + 1].parse().map_err(|e| format!("Invalid port: {e}"))?;
                        port_explicit = true;
                        i += 1;
                    }
                }
                "--key" => {
                    if i + 1 < args.len() {
                        let key_str = &args[i + 1];
                        let decoded = URL_SAFE_NO_PAD
                            .decode(key_str)
                            .map_err(|e| format!("Invalid base64url key: {e}"))?;
                        if decoded.len() != 32 {
                            return Err(format!("Key must be 32 bytes, got {}", decoded.len()));
                        }
                        key.copy_from_slice(&decoded);
                        i += 1;
                    }
                }
                "--transport" => {
                    if i + 1 < args.len() {
                        transport = args[i + 1].to_lowercase();
                        if transport != "udp" && transport != "tcp" {
                            return Err(format!("Unsupported transport '{}': must be 'udp' or 'tcp'", transport));
                        }
                        if !port_explicit && transport == "tcp" {
                            port = 47821;
                        }
                        i += 1;
                    }
                }
                "--scenario" => {
                    if i + 1 < args.len() {
                        scenario = args[i + 1].to_lowercase();
                        i += 1;
                    }
                }
                "--help" | "-h" => {
                    println!("Usage: mock-phone [OPTIONS]");
                    println!("Options:");
                    println!("  --host <IP>           PC Receiver host (default 127.0.0.1)");
                    println!("  --port <PORT>         Port (default 47820 for UDP, 47821 for TCP)");
                    println!("  --key <BASE64URL>     Pairing key (32 bytes base64url)");
                    println!("  --transport <udp|tcp> Transport protocol (default udp)");
                    println!("  --scenario <NAME>     Scenario to run: sweep|mouse|keys|volume|flood|drop|replay|badkey (default sweep)");
                    std::process::exit(0);
                }
                _ => {}
            }
            i += 1;
        }

        if scenario == "badkey" {
            is_bad_key = true;
            // Corrupt the key intentionally
            key[0] ^= 0xFF;
        }

        Ok(Self {
            host,
            port,
            key,
            is_bad_key,
            transport,
            scenario,
        })
    }
}

pub async fn run_mock_client(config: MockConfig) -> Result<(), Box<dyn std::error::Error>> {
    println!("=== Padly Mock Phone Client ===");
    println!("Target:        {}:{}", config.host, config.port);
    println!("Transport:     {}", config.transport.to_uppercase());
    println!("Scenario:      {}", config.scenario);

    let mut phone_salt = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut phone_salt);

    let hello_msg = HelloMessage {
        header: Header::new(TYPE_HELLO, 1, 0),
        phone_salt,
        name: "MockPhone-Pixel8".to_string(),
    };
    let hello_plain = encode(&Message::Hello(hello_msg));
    let handshake_wire = seal_handshake(&config.key, &hello_plain)?;

    if config.transport == "udp" {
        run_udp_client(config, handshake_wire, phone_salt).await
    } else {
        run_tcp_client(config, handshake_wire, phone_salt).await
    }
}

async fn run_udp_client(
    config: MockConfig,
    handshake_wire: Vec<u8>,
    phone_salt: [u8; 8],
) -> Result<(), Box<dyn std::error::Error>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    let target_addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    socket.connect(target_addr).await?;

    println!("Sending handshake frame to {}...", target_addr);
    socket.send(&handshake_wire).await?;

    let mut buf = [0u8; 2048];

    if config.scenario == "badkey" {
        println!("Scenario 'badkey': expecting no response...");
        let res = tokio::time::timeout(Duration::from_millis(1000), socket.recv(&mut buf)).await;
        if res.is_err() {
            println!("SUCCESS: No reply received for bad key as expected by PROTOCOL.md.");
            return Ok(());
        } else {
            return Err("FAIL: Received unexpected response for bad key!".into());
        }
    }

    println!("Waiting for HELLO_ACK...");
    let ack_wire = loop {
        let n = tokio::time::timeout(Duration::from_secs(3), socket.recv(&mut buf))
            .await
            .map_err(|_| "Handshake timed out waiting for HELLO_ACK")??;
        if n > 0 && buf[0] == 0x01 {
            break &buf[..n];
        }
    };

    let ack_plain = open_handshake(&config.key, ack_wire)
        .map_err(|_| "Failed to decrypt HELLO_ACK with pairing key")?;

    let ack = match Message::decode(&ack_plain)? {
        Message::HelloAck(a) => a,
        other => return Err(format!("Expected HELLO_ACK, got {:?}", other).into()),
    };

    println!(
        "HANDSHAKE ACCEPTED! PC Name: '{}', Target: {}, Accepted: {}",
        ack.pc_name,
        if ack.target == 0 { "Xbox 360" } else { "DualShock 4" },
        ack.accepted
    );

    let session_key = derive_session_key(&config.key, &phone_salt, &ack.pc_salt);
    let cipher = Arc::new(Mutex::new(PhoneSessionCipher::new(session_key)));

    let socket = Arc::new(socket);

    let socket_rx = Arc::clone(&socket);
    let cipher_rx = Arc::clone(&cipher);
    let running = Arc::new(AtomicBool::new(true));
    let running_rx = Arc::clone(&running);

    let start_instant = Instant::now();

    tokio::spawn(async move {
        let mut rx_buf = [0u8; 2048];
        while running_rx.load(Ordering::Relaxed) {
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(100), socket_rx.recv(&mut rx_buf)).await {
                let mut c = cipher_rx.lock().await;
                if let Some(plain) = c.open(&rx_buf[..n])
                    && let Ok(msg) = Message::decode(&plain)
                {
                    match msg {
                        Message::PcInfo(info) => {
                            println!(
                                " [PC_INFO] Volume: {}%, Muted: {}, Target: {}",
                                info.volume,
                                info.muted != 0,
                                if info.target == 0 { "Xbox360" } else { "DS4" }
                            );
                        }
                        Message::Rumble(r) => {
                            println!(
                                " [RUMBLE] Strong: {}, Weak: {}, Duration: {}ms",
                                r.strong, r.weak, r.duration_ms
                            );
                        }
                        Message::Pong(pong) => {
                            let now_ms = start_instant.elapsed().as_millis() as u32;
                            let rtt = now_ms.saturating_sub(pong.echoed_ts);
                            println!(" [PONG] Echoed seq: {}, Echoed ts: {}, RTT: {}ms", pong.echoed_seq, pong.echoed_ts, rtt);
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    execute_scenario(&config.scenario, socket, cipher, start_instant).await?;

    running.store(false, Ordering::Relaxed);
    sleep(Duration::from_millis(200)).await;
    println!("Scenario '{}' finished.", config.scenario);
    Ok(())
}

async fn run_tcp_client(
    config: MockConfig,
    handshake_wire: Vec<u8>,
    phone_salt: [u8; 8],
) -> Result<(), Box<dyn std::error::Error>> {
    let target_addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    println!("Connecting TCP to {}...", target_addr);
    let mut stream = TcpStream::connect(target_addr).await?;

    let len = handshake_wire.len() as u16;
    stream.write_all(&len.to_le_bytes()).await?;
    stream.write_all(&handshake_wire).await?;

    let mut deframer = StreamDeframer::new();
    let mut buf = [0u8; 2048];

    if config.scenario == "badkey" {
        println!("Scenario 'badkey': expecting no response / disconnect...");
        let res = tokio::time::timeout(Duration::from_millis(1000), stream.read(&mut buf)).await;
        if res.is_err() || res.unwrap().unwrap_or(0) == 0 {
            println!("SUCCESS: No reply / connection closed for bad key as expected.");
            return Ok(());
        } else {
            return Err("FAIL: Received unexpected response for bad key!".into());
        }
    }

    println!("Waiting for HELLO_ACK...");
    let ack_wire = loop {
        let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
            .await
            .map_err(|_| "TCP read timed out waiting for HELLO_ACK")??;
        if n == 0 {
            return Err("TCP connection closed by PC receiver".into());
        }
        deframer.feed(&buf[..n]);
        if let Some(frame) = deframer.next_frame()? {
            break frame;
        }
    };

    let ack_plain = open_handshake(&config.key, &ack_wire)
        .map_err(|_| "Failed to decrypt HELLO_ACK with pairing key")?;

    let ack = match Message::decode(&ack_plain)? {
        Message::HelloAck(a) => a,
        other => return Err(format!("Expected HELLO_ACK, got {:?}", other).into()),
    };

    println!(
        "HANDSHAKE ACCEPTED! PC Name: '{}', Target: {}, Accepted: {}",
        ack.pc_name,
        if ack.target == 0 { "Xbox 360" } else { "DualShock 4" },
        ack.accepted
    );

    let session_key = derive_session_key(&config.key, &phone_salt, &ack.pc_salt);
    let cipher = Arc::new(Mutex::new(PhoneSessionCipher::new(session_key)));

    let (mut reader, writer) = stream.into_split();
    let writer = Arc::new(Mutex::new(writer));

    let cipher_rx = Arc::clone(&cipher);
    let running = Arc::new(AtomicBool::new(true));
    let running_rx = Arc::clone(&running);
    let start_instant = Instant::now();

    tokio::spawn(async move {
        let mut deframer = StreamDeframer::new();
        let mut rx_buf = [0u8; 2048];
        while running_rx.load(Ordering::Relaxed) {
            match reader.read(&mut rx_buf).await {
                Ok(0) => break,
                Ok(n) => {
                    deframer.feed(&rx_buf[..n]);
                    while let Ok(Some(frame)) = deframer.next_frame() {
                        let mut c = cipher_rx.lock().await;
                        if let Some(plain) = c.open(&frame)
                            && let Ok(msg) = Message::decode(&plain)
                        {
                            match msg {
                                Message::PcInfo(info) => {
                                    println!(
                                        " [PC_INFO] Volume: {}%, Muted: {}, Target: {}",
                                        info.volume,
                                        info.muted != 0,
                                        if info.target == 0 { "Xbox360" } else { "DS4" }
                                    );
                                }
                                Message::Rumble(r) => {
                                    println!(
                                        " [RUMBLE] Strong: {}, Weak: {}, Duration: {}ms",
                                        r.strong, r.weak, r.duration_ms
                                    );
                                }
                                Message::Pong(pong) => {
                                    let now_ms = start_instant.elapsed().as_millis() as u32;
                                    let rtt = now_ms.saturating_sub(pong.echoed_ts);
                                    println!(" [PONG] Echoed seq: {}, Echoed ts: {}, RTT: {}ms", pong.echoed_seq, pong.echoed_ts, rtt);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Err(_) => break,
            }
        }
    });

    execute_tcp_scenario(&config.scenario, writer, cipher, start_instant).await?;

    running.store(false, Ordering::Relaxed);
    sleep(Duration::from_millis(200)).await;
    println!("Scenario '{}' finished.", config.scenario);
    Ok(())
}

async fn execute_scenario(
    scenario: &str,
    socket: Arc<UdpSocket>,
    cipher: Arc<Mutex<PhoneSessionCipher>>,
    start: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut seq: u16 = 2;

    match scenario {
        "sweep" => {
            println!("Running scenario: SWEEP (buttons, sticks, triggers)...");
            let button_masks = [
                padly_lib::protocol::codec::buttons::A,
                padly_lib::protocol::codec::buttons::B,
                padly_lib::protocol::codec::buttons::X,
                padly_lib::protocol::codec::buttons::Y,
                padly_lib::protocol::codec::buttons::LB,
                padly_lib::protocol::codec::buttons::RB,
                padly_lib::protocol::codec::buttons::UP,
                padly_lib::protocol::codec::buttons::DOWN,
                padly_lib::protocol::codec::buttons::LEFT,
                padly_lib::protocol::codec::buttons::RIGHT,
            ];

            for &mask in &button_masks {
                let ts = start.elapsed().as_millis() as u32;
                let state = StateMessage {
                    header: Header::new(TYPE_STATE, seq, ts),
                    buttons: mask,
                    lx: 0,
                    ly: 0,
                    rx: 0,
                    ry: 0,
                    lt: 0,
                    rt: 0,
                    flags: 0,
                };
                seq = seq.wrapping_add(1);
                send_udp_frame(&socket, &cipher, &Message::State(state)).await?;
                sleep(Duration::from_millis(50)).await;
            }

            for angle_deg in (0..360).step_by(30) {
                let rad = (angle_deg as f32).to_radians();
                let lx = (rad.cos() * 32767.0) as i16;
                let ly = (-rad.sin() * 32767.0) as i16;
                let ts = start.elapsed().as_millis() as u32;
                let state = StateMessage {
                    header: Header::new(TYPE_STATE, seq, ts),
                    buttons: 0,
                    lx,
                    ly,
                    rx: -lx,
                    ry: -ly,
                    lt: 0,
                    rt: 0,
                    flags: 0,
                };
                seq = seq.wrapping_add(1);
                send_udp_frame(&socket, &cipher, &Message::State(state)).await?;
                sleep(Duration::from_millis(30)).await;
            }

            let ts = start.elapsed().as_millis() as u32;
            let neutral = StateMessage {
                header: Header::new(TYPE_STATE, seq, ts),
                buttons: 0,
                lx: 0,
                ly: 0,
                rx: 0,
                ry: 0,
                lt: 0,
                rt: 0,
                flags: 0,
            };
            send_udp_frame(&socket, &cipher, &Message::State(neutral)).await?;
        }

        "mouse" => {
            println!("Running scenario: MOUSE (square, clicks, scroll)...");
            for _ in 0..10 {
                let m = MouseMessage {
                    header: Header::new(TYPE_MOUSE, seq, 0),
                    dx: 15,
                    dy: 0,
                    wheel: 0,
                    hwheel: 0,
                    mbuttons: 0,
                };
                seq = seq.wrapping_add(1);
                send_udp_frame(&socket, &cipher, &Message::Mouse(m)).await?;
                sleep(Duration::from_millis(20)).await;
            }
            let m_down = MouseMessage {
                header: Header::new(TYPE_MOUSE, seq, 0),
                dx: 0,
                dy: 0,
                wheel: 0,
                hwheel: 0,
                mbuttons: mouse_buttons::LEFT,
            };
            seq = seq.wrapping_add(1);
            send_udp_frame(&socket, &cipher, &Message::Mouse(m_down)).await?;
            sleep(Duration::from_millis(50)).await;

            let m_up = MouseMessage {
                header: Header::new(TYPE_MOUSE, seq, 0),
                dx: 0,
                dy: 0,
                wheel: 1,
                hwheel: 0,
                mbuttons: 0,
            };
            send_udp_frame(&socket, &cipher, &Message::Mouse(m_up)).await?;
        }

        "keys" => {
            println!("Running scenario: KEYS (typing 'hello' and Enter)...");
            let text = TextMessage {
                header: Header::new(TYPE_TEXT, seq, 0),
                text: "hello\n".to_string(),
            };
            send_udp_frame(&socket, &cipher, &Message::Text(text)).await?;
        }

        "volume" => {
            println!("Running scenario: VOLUME (ramping 0..100 then mute)...");
            for vol in (0..=100).step_by(20) {
                let sys = SystemMessage {
                    header: Header::new(TYPE_SYSTEM, seq, 0),
                    action: system_actions::SET_VOLUME,
                    value: vol,
                };
                seq = seq.wrapping_add(1);
                send_udp_frame(&socket, &cipher, &Message::System(sys)).await?;
                sleep(Duration::from_millis(30)).await;
            }
            let mute = SystemMessage {
                header: Header::new(TYPE_SYSTEM, seq, 0),
                action: system_actions::TOGGLE_MUTE,
                value: 0,
            };
            send_udp_frame(&socket, &cipher, &Message::System(mute)).await?;
        }

        "flood" => {
            println!("Running scenario: FLOOD (1000 STATE packets/s for 2 s)...");
            let flood_start = Instant::now();
            let mut sent_count = 0;
            while flood_start.elapsed() < Duration::from_secs(2) {
                let ts = start.elapsed().as_millis() as u32;
                let state = StateMessage {
                    header: Header::new(TYPE_STATE, seq, ts),
                    buttons: if sent_count % 2 == 0 { 1 } else { 0 },
                    lx: 100,
                    ly: 100,
                    rx: 0,
                    ry: 0,
                    lt: 0,
                    rt: 0,
                    flags: 0,
                };
                seq = seq.wrapping_add(1);
                send_udp_frame(&socket, &cipher, &Message::State(state)).await?;
                sent_count += 1;
                sleep(Duration::from_millis(1)).await;
            }
            println!("Flood complete: sent {} packets.", sent_count);
        }

        "drop" => {
            println!("Running scenario: DROP (holding button A, then stopping to trigger watchdog)...");
            let state = StateMessage {
                header: Header::new(TYPE_STATE, seq, 0),
                buttons: padly_lib::protocol::codec::buttons::A,
                lx: 0,
                ly: 0,
                rx: 0,
                ry: 0,
                lt: 0,
                rt: 0,
                flags: 0,
            };
            send_udp_frame(&socket, &cipher, &Message::State(state)).await?;
            println!("Held Button A sent. Ceasing transmission for 450 ms (watchdog should neutralize inputs)...");
            sleep(Duration::from_millis(450)).await;
        }

        "replay" => {
            println!("Running scenario: REPLAY (resending old sequence frame)...");
            let state = StateMessage {
                header: Header::new(TYPE_STATE, 5, 0),
                buttons: padly_lib::protocol::codec::buttons::B,
                lx: 0,
                ly: 0,
                rx: 0,
                ry: 0,
                lt: 0,
                rt: 0,
                flags: 0,
            };
            let wire = {
                let mut c = cipher.lock().await;
                c.seal(&encode(&Message::State(state)))
            };
            socket.send(&wire).await?;
            println!("Replayed frame sent once.");
            socket.send(&wire).await?;
            println!("Replayed frame sent twice (PC receiver must drop the second one).");
        }

        _ => {
            let ts = start.elapsed().as_millis() as u32;
            let ping = PingMessage {
                header: Header::new(TYPE_PING, seq, ts),
            };
            send_udp_frame(&socket, &cipher, &Message::Ping(ping)).await?;
        }
    }

    Ok(())
}

async fn send_udp_frame(
    socket: &UdpSocket,
    cipher: &Mutex<PhoneSessionCipher>,
    msg: &Message,
) -> io::Result<()> {
    let plain = encode(msg);
    let wire = {
        let mut c = cipher.lock().await;
        c.seal(&plain)
    };
    socket.send(&wire).await?;
    Ok(())
}

async fn execute_tcp_scenario(
    scenario: &str,
    writer: Arc<Mutex<tokio::net::tcp::OwnedWriteHalf>>,
    cipher: Arc<Mutex<PhoneSessionCipher>>,
    start: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    let seq: u16 = 2;

    match scenario {
        "sweep" => {
            println!("Running scenario on TCP: SWEEP...");
            let ts = start.elapsed().as_millis() as u32;
            let state = StateMessage {
                header: Header::new(TYPE_STATE, seq, ts),
                buttons: padly_lib::protocol::codec::buttons::A,
                lx: 1000,
                ly: -1000,
                rx: 0,
                ry: 0,
                lt: 128,
                rt: 128,
                flags: 0,
            };
            send_tcp_frame(&writer, &cipher, &Message::State(state)).await?;
        }
        "keys" => {
            println!("Running scenario on TCP: KEYS...");
            let text = TextMessage {
                header: Header::new(TYPE_TEXT, seq, 0),
                text: "tcp-hello\n".to_string(),
            };
            send_tcp_frame(&writer, &cipher, &Message::Text(text)).await?;
        }
        _ => {
            let ts = start.elapsed().as_millis() as u32;
            let ping = PingMessage {
                header: Header::new(TYPE_PING, seq, ts),
            };
            send_tcp_frame(&writer, &cipher, &Message::Ping(ping)).await?;
        }
    }
    Ok(())
}

async fn send_tcp_frame(
    writer: &Mutex<tokio::net::tcp::OwnedWriteHalf>,
    cipher: &Mutex<PhoneSessionCipher>,
    msg: &Message,
) -> io::Result<()> {
    let plain = encode(msg);
    let wire = {
        let mut c = cipher.lock().await;
        c.seal(&plain)
    };
    let len = wire.len() as u16;
    let mut w = writer.lock().await;
    w.write_all(&len.to_le_bytes()).await?;
    w.write_all(&wire).await?;
    Ok(())
}
