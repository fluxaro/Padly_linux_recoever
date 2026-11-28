// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|arg| arg == "--test-pad") {
        #[cfg(target_os = "linux")]
        {
            let is_ds4 = args
                .windows(2)
                .any(|w| w[0] == "--target" && (w[1] == "ds4" || w[1] == "dualshock4"));
            if is_ds4 {
                if let Err(e) = padly_lib::target::ds4::run_test_pad_ds4() {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            } else if let Err(e) = padly_lib::target::xbox360::run_test_pad() {
                eprintln!("{e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("--test-pad is only supported on Linux");
            std::process::exit(1);
        }
    }

    if args.iter().any(|arg| arg == "--test-mouse") {
        #[cfg(target_os = "linux")]
        {
            if let Err(e) = padly_lib::target::mouse::run_test_mouse() {
                eprintln!("{e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("--test-mouse is only supported on Linux");
            std::process::exit(1);
        }
    }

    if args.iter().any(|arg| arg == "--test-keys") {
        #[cfg(target_os = "linux")]
        {
            if let Err(e) = padly_lib::target::keyboard::run_test_keys() {
                eprintln!("{e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("--test-keys is only supported on Linux");
            std::process::exit(1);
        }
    }

    if args.iter().any(|arg| arg == "--headless") {
        #[cfg(target_os = "linux")]
        {
            run_headless();
            return;
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("--headless is currently only supported on Linux");
            std::process::exit(1);
        }
    }

    padly_lib::run()
}

#[cfg(target_os = "linux")]
fn run_headless() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("Starting Padly receiver in headless mode (no GUI)");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to initialize tokio runtime");

    rt.block_on(async {
        let registry = std::sync::Arc::new(padly_lib::pairing::InMemoryPairingRegistry::new());
        let (ui_tx, _ui_rx) = tokio::sync::broadcast::channel(32);
        let (_cmd_tx, cmd_rx) = tokio::sync::mpsc::channel(16);
        let (frame_tx, frame_rx) = tokio::sync::mpsc::channel::<(
            padly_lib::transport::IncomingFrame,
            std::sync::Arc<dyn padly_lib::transport::FrameSender>,
        )>(64);

        // System audio service
        let (audio_service, audio_rx) = padly_lib::service::system::SystemService::new(
            None,
            evdev::KeyCode::KEY_F13,
        );

        // Default to Xbox 360 controller target
        let target = match padly_lib::target::xbox360::Xbox360Target::new() {
            Ok(t) => Box::new(t) as Box<dyn padly_lib::target::ControllerTarget>,
            Err(e) => {
                tracing::error!(error = %e, "Failed to initialize Xbox 360 virtual device. Ensure /dev/uinput is accessible.");
                return;
            }
        };

        let session_manager = padly_lib::service::session::SessionManager::new(
            registry,
            "Padly-PC".into(),
            padly_lib::target::TargetKind::Xbox360,
            target,
            None,
            None,
            audio_service,
            ui_tx,
        );

        let buffer_pool = session_manager.buffer_pool.clone();

        // Start UDP and TCP transports
        let udp_frame_tx = frame_tx.clone();
        let (udp_raw_tx, mut udp_raw_rx) = tokio::sync::mpsc::channel(64);
        if let Ok(udp_sender) = padly_lib::transport::udp::start_udp_transport_with_pool(
            padly_lib::transport::udp::DEFAULT_UDP_PORT,
            udp_raw_tx,
            buffer_pool,
        ).await {
            let sender = udp_sender.clone();
            tokio::spawn(async move {
                while let Some(frame) = udp_raw_rx.recv().await {
                    let _ = udp_frame_tx.send((frame, sender.clone() as std::sync::Arc<dyn padly_lib::transport::FrameSender>)).await;
                }
            });
        }

        let tcp_frame_tx = frame_tx.clone();
        let (tcp_raw_tx, mut tcp_raw_rx) = tokio::sync::mpsc::channel(64);
        if let Ok(tcp_sender) = padly_lib::transport::tcp::start_tcp_transport(
            padly_lib::transport::tcp::DEFAULT_TCP_PORT,
            tcp_raw_tx,
        ).await {
            let sender = tcp_sender.clone();
            tokio::spawn(async move {
                while let Some(frame) = tcp_raw_rx.recv().await {
                    let _ = tcp_frame_tx.send((frame, sender.clone() as std::sync::Arc<dyn padly_lib::transport::FrameSender>)).await;
                }
            });
        }

        tracing::info!("Headless services initialized. Waiting for phone connections...");
        session_manager.run(frame_rx, cmd_rx, audio_rx).await;
    });
}
