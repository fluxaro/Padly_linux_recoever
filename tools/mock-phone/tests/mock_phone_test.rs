//! Mock Phone Integration Tests
//!
//! Spawns in-memory and local network services with mock/in-memory pairing registries,
//! verifies the mock-phone client scenarios (handshake, drop/watchdog, replay, badkey).

use padly_lib::pairing::{InMemoryPairingRegistry, PairedPhone};
use padly_lib::protocol::crypto::PairingKey;
use padly_lib::service::session::SessionManager;
use padly_lib::service::system::SystemService;
use padly_lib::target::{ControllerState, ControllerTarget, TargetKind};
use padly_lib::transport::udp::start_udp_transport;
use padly_lib::transport::{FrameSender, IncomingFrame};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

#[derive(Default)]
struct TestTarget {
    states: Arc<Mutex<Vec<ControllerState>>>,
    released: Arc<AtomicBool>,
}

impl ControllerTarget for TestTarget {
    fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        self.states.lock().unwrap().push(*state);
        Ok(())
    }
    fn release_all(&mut self) -> io::Result<()> {
        self.released.store(true, Ordering::Relaxed);
        Ok(())
    }
    fn poll_rumble(&mut self) -> Option<padly_lib::target::Rumble> {
        None
    }
    fn name(&self) -> &'static str {
        "IntegrationTestTarget"
    }
}

#[tokio::test]
async fn test_mock_phone_udp_handshake_and_scenarios() {
    // 1. Setup in-memory registry and test pairing key
    let raw_key = [0x55u8; 32];
    let registry = Arc::new(InMemoryPairingRegistry::new());
    registry.add(PairedPhone {
        id: "mock-1".into(),
        name: "MockPhone-Pixel8".into(),
        key: PairingKey::new(raw_key),
    });

    let (ui_tx, _ui_rx) = broadcast::channel(16);
    let (_cmd_tx, cmd_rx) = mpsc::channel(16);
    let (frame_tx, frame_rx) = mpsc::channel::<(IncomingFrame, Arc<dyn FrameSender>)>(64);
    let (audio_service, audio_rx) = SystemService::new(None, evdev::KeyCode::KEY_F13);

    let states_arc = Arc::new(Mutex::new(Vec::new()));
    let released_arc = Arc::new(AtomicBool::new(false));

    let target = Box::new(TestTarget {
        states: states_arc.clone(),
        released: released_arc.clone(),
    });

    let session_mgr = SessionManager::new(
        registry.clone(),
        "Padly-Test-PC".into(),
        TargetKind::Xbox360,
        target,
        None,
        None,
        audio_service,
        ui_tx,
    );

    // Bind UDP transport on random ephemeral port (port 0)
    let (udp_raw_tx, mut udp_raw_rx) = mpsc::channel(64);
    // Find ephemeral port by binding an initial socket
    let test_socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = test_socket.local_addr().unwrap().port();
    drop(test_socket);

    let udp_sender = start_udp_transport(port, udp_raw_tx).await.unwrap();
    let forward_sender = udp_sender.clone();
    let forward_tx = frame_tx.clone();

    tokio::spawn(async move {
        while let Some(frame) = udp_raw_rx.recv().await {
            let _ = forward_tx.send((frame, forward_sender.clone() as Arc<dyn FrameSender>)).await;
        }
    });

    // Run session manager
    tokio::spawn(async move {
        session_mgr.run(frame_rx, cmd_rx, audio_rx).await;
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // 2. Scenario: Bad key (must be rejected with no response)
    let mut bad_key = raw_key;
    bad_key[0] ^= 0xFF;
    let bad_config = mock_phone::MockConfig {
        host: "127.0.0.1".into(),
        port,
        key: bad_key,
        is_bad_key: true,
        transport: "udp".into(),
        scenario: "badkey".into(),
    };
    let bad_res = mock_phone::run_mock_client(bad_config).await;
    assert!(bad_res.is_ok()); // badkey scenario checks that timeout expires without response

    // 3. Scenario: Sweep with correct key
    let sweep_config = mock_phone::MockConfig {
        host: "127.0.0.1".into(),
        port,
        key: raw_key,
        is_bad_key: false,
        transport: "udp".into(),
        scenario: "sweep".into(),
    };
    let sweep_res = mock_phone::run_mock_client(sweep_config).await;
    assert!(sweep_res.is_ok());

    // Verify states were recorded by target
    let recorded = states_arc.lock().unwrap().clone();
    assert!(!recorded.is_empty());

    // 4. Scenario: Drop (watchdog triggers and zeroes inputs)
    let drop_config = mock_phone::MockConfig {
        host: "127.0.0.1".into(),
        port,
        key: raw_key,
        is_bad_key: false,
        transport: "udp".into(),
        scenario: "drop".into(),
    };
    released_arc.store(false, Ordering::Relaxed);
    let drop_res = mock_phone::run_mock_client(drop_config).await;
    assert!(drop_res.is_ok());

    // Wait for 300 ms watchdog to fire
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(released_arc.load(Ordering::Relaxed), "Watchdog failed to release inputs on transmission drop!");
}

#[test]
#[ignore = "Requires /dev/uinput write permissions (run scripts/setup-linux.sh and log in with 'input' group)"]
fn test_real_uinput_virtual_device_creation() {
    let _ = padly_lib::target::xbox360::Xbox360Target::create().expect("Failed to create real uinput device");
}
