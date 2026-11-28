//! flood_bench: Measures end-to-end latency from UDP frame reception to evdev write
//! during the mock phone `flood` scenario.

use padly_lib::pairing::{InMemoryPairingRegistry, PairedPhone};
use padly_lib::protocol::crypto::PairingKey;
use padly_lib::service::session::SessionManager;
use padly_lib::service::system::SystemService;
use padly_lib::target::xbox360::Xbox360Target;
use padly_lib::target::{ControllerState, ControllerTarget, TargetKind};
use padly_lib::transport::{FrameSender, IncomingFrame, PeerEndpoint, TransportKind};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("=== Padly Flood Benchmark: Frame-to-evdev Latency Measurement ===");

    let raw_key = [0x77u8; 32];
    let registry = Arc::new(InMemoryPairingRegistry::new());
    registry.add(PairedPhone {
        id: "bench-phone".into(),
        name: "Benchmark Phone".into(),
        key: PairingKey::new(raw_key),
    });

    let (ui_tx, _ui_rx) = broadcast::channel(32);
    let (_cmd_tx, cmd_rx) = mpsc::channel(32);
    let (frame_tx, frame_rx) = mpsc::channel::<(IncomingFrame, Arc<dyn FrameSender>)>(2048);

    #[cfg(target_os = "linux")]
    let (audio_service, audio_rx) = SystemService::new(None, evdev::KeyCode::KEY_F13);
    #[cfg(not(target_os = "linux"))]
    let (audio_service, audio_rx) = SystemService::new(None, 0x64);

    let inner_target: Box<dyn ControllerTarget> = match Xbox360Target::create() {
        Ok(t) => {
            println!("Created real uinput Xbox360 device: {}", t.name());
            Box::new(t)
        }
        Err(e) => {
            println!("uinput device not available ({}), using in-memory target", e);
            struct DummyTarget;
            impl ControllerTarget for DummyTarget {
                fn apply(&mut self, _s: &ControllerState) -> io::Result<()> { Ok(()) }
                fn release_all(&mut self) -> io::Result<()> { Ok(()) }
                fn poll_rumble(&mut self) -> Option<padly_lib::target::Rumble> { None }
                fn name(&self) -> &'static str { "DummyTarget" }
            }
            Box::new(DummyTarget)
        }
    };

    let _latencies_arc: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::with_capacity(5000)));
    let _timestamps_arc: Arc<Mutex<std::collections::HashMap<u16, Instant>>> = Arc::new(Mutex::new(std::collections::HashMap::new()));

    // Create instrumented transport that tracks exact packet arrival time
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let port = socket.local_addr()?.port();
    println!("Bench UDP server bound to 127.0.0.1:{}", port);

    let sender = Arc::new(UdpSender { socket: socket.clone() });

    // Track total ingress-to-evdev latency
    let ingress_latencies: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::with_capacity(5000)));
    let ingress_latencies_clone = ingress_latencies.clone();

    // Custom Target that records total duration from ingress to evdev emit
    struct TotalLatencyTarget {
        inner: Box<dyn ControllerTarget>,
        packet_times: Arc<Mutex<std::collections::VecDeque<Instant>>>,
        ingress_latencies: Arc<Mutex<Vec<Duration>>>,
    }

    impl ControllerTarget for TotalLatencyTarget {
        fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
            let res = self.inner.apply(state);
            let now = Instant::now();
            let mut times = self.packet_times.lock().unwrap();
            if let Some(t_ingress) = times.pop_front() {
                let mut lats = self.ingress_latencies.lock().unwrap();
                lats.push(now.duration_since(t_ingress));
            }
            res
        }
        fn release_all(&mut self) -> io::Result<()> { self.inner.release_all() }
        fn poll_rumble(&mut self) -> Option<padly_lib::target::Rumble> { self.inner.poll_rumble() }
        fn name(&self) -> &'static str { self.inner.name() }
    }

    let packet_times = Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let packet_times_clone = packet_times.clone();

    let target = Box::new(TotalLatencyTarget {
        inner: inner_target,
        packet_times,
        ingress_latencies: ingress_latencies_clone,
    });

    let session_mgr = SessionManager::new(
        registry.clone(),
        "BenchPC".into(),
        TargetKind::Xbox360,
        target,
        None,
        None,
        audio_service,
        ui_tx,
    );

    // Spawn UDP listener
    let reader_socket = socket.clone();
    let forward_sender = sender.clone();
    let forward_tx = frame_tx.clone();

    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, src)) = reader_socket.recv_from(&mut buf).await {
            let ingress_time = Instant::now();
            packet_times_clone.lock().unwrap().push_back(ingress_time);

            let frame = IncomingFrame {
                transport_kind: TransportKind::Udp,
                peer: PeerEndpoint::Socket(src),
                bytes: buf[..n].to_vec(),
            };
            let _ = forward_tx.send((frame, forward_sender.clone())).await;
        }
    });

    // Spawn session manager
    tokio::spawn(async move {
        session_mgr.run(frame_rx, cmd_rx, audio_rx).await;
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Run mock-phone flood scenario
    println!("Launching mock phone with 'flood' scenario (1000 packets/s)...");
    let config = mock_phone::MockConfig {
        host: "127.0.0.1".into(),
        port,
        key: raw_key,
        is_bad_key: false,
        transport: "udp".into(),
        scenario: "flood".into(),
    };

    mock_phone::run_mock_client(config).await?;

    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut lats = ingress_latencies.lock().unwrap().clone();
    if lats.is_empty() {
        eprintln!("No latency measurements recorded!");
        return Ok(());
    }

    lats.sort();
    let count = lats.len();
    let min = lats[0];
    let max = lats[count - 1];
    let p50 = lats[count * 50 / 100];
    let p90 = lats[count * 90 / 100];
    let p95 = lats[count * 95 / 100];
    let p99 = lats[count * 99 / 100];

    println!("\n=== Latency Results (Frame Recv -> Evdev Write) ===");
    println!("Total state frames measured: {}", count);
    println!("Min latency:   {:>8.2?}", min);
    println!("p50 (Median):  {:>8.2?}", p50);
    println!("p90:           {:>8.2?}", p90);
    println!("p95:           {:>8.2?}", p95);
    println!("p99:           {:>8.2?}", p99);
    println!("Max latency:   {:>8.2?}", max);

    Ok(())
}

struct UdpSender {
    socket: Arc<UdpSocket>,
}

impl FrameSender for UdpSender {
    fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()> {
        if let PeerEndpoint::Socket(addr) = peer {
            let socket = self.socket.clone();
            let target = *addr;
            let payload = frame.to_vec();
            tokio::spawn(async move {
                let _ = socket.send_to(&payload, target).await;
            });
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidInput, "expected socket peer"))
        }
    }
}
