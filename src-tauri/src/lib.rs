pub mod commands;
pub mod pairing;
pub mod protocol;
pub mod service;
pub mod target;
pub mod transport;

use commands::*;
use pairing::mdns::MdnsService;
use pairing::store::PairingStore;
use service::session::{SessionCommand, UiSessionEvent};
use std::sync::Arc;
use tauri::{
    menu::{Menu, MenuItem, Submenu},
    tray::TrayIconBuilder,
    Emitter, Manager, WindowEvent,
};
use tokio::sync::{broadcast, mpsc, RwLock};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

struct LogBufferLayer {
    buffer: Arc<std::sync::Mutex<Vec<String>>>,
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for LogBufferLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        struct FieldVisitor(String);
        impl tracing::field::Visit for FieldVisitor {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if !self.0.is_empty() {
                    self.0.push(' ');
                }
                if field.name() == "message" {
                    use std::fmt::Write;
                    let _ = write!(self.0, "{:?}", value);
                } else {
                    use std::fmt::Write;
                    let _ = write!(self.0, "{}={:?}", field.name(), value);
                }
            }
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if !self.0.is_empty() {
                    self.0.push(' ');
                }
                if field.name() == "message" {
                    self.0.push_str(value);
                } else {
                    self.0.push_str(field.name());
                    self.0.push('=');
                    self.0.push_str(value);
                }
            }
        }

        let mut visitor = FieldVisitor(String::new());
        event.record(&mut visitor);
        let level = event.metadata().level().as_str();
        let target = event.metadata().target();
        let line = format!("[{}] [{}] {}", level, target, visitor.0);
        if let Ok(mut buf) = self.buffer.lock() {
            if buf.len() >= 500 {
                buf.remove(0);
            }
            buf.push(line);
        }
    }
}

fn init_logging(log_buffer: Arc<std::sync::Mutex<Vec<String>>>) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,padly=debug"));
    let layer = LogBufferLayer { buffer: log_buffer };
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .with(layer)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let log_buffer = Arc::new(std::sync::Mutex::new(Vec::new()));
    init_logging(log_buffer.clone());
    tracing::info!("Starting Padly Desktop PC Receiver");

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let store = PairingStore::load_default().unwrap_or_else(|_| {
                let temp = std::env::temp_dir().join("padly_fallback/pairings.json");
                PairingStore::load_or_create(&temp).unwrap()
            });

            let mdns = Arc::new(MdnsService::new().unwrap());
            let (cmd_tx, _cmd_rx) = mpsc::channel::<SessionCommand>(16);
            let (_ui_tx, mut ui_rx) = broadcast::channel::<UiSessionEvent>(64);

            let initial_settings = AppSettings {
                pc_name: store.pc_name(),
                target: "xbox".into(),
                mouse_sensitivity: 1.0,
                ptt_key: "F13".into(),
                volume_backend: "wpctl".into(),
                start_with_login: false,
                start_minimized: false,
                log_level: "info".into(),
                udp_port: transport::udp::DEFAULT_UDP_PORT,
                tcp_port: transport::tcp::DEFAULT_TCP_PORT,
            };

            let initial_status = AppStatus {
                state: "waiting".into(),
                connected_phone: None,
                transport: None,
                packets_per_sec: 0,
                bytes_per_sec: 0,
                loss_estimate: 0.0,
                last_seen_age_ms: 0,
                last_rumble: None,
                target: "Xbox-compatible".into(),
            };

            let status_lock = Arc::new(RwLock::new(initial_status));
            let status_clone = Arc::clone(&status_lock);

            // Forward session telemetry events to Tauri frontend
            let app_handle = app.handle().clone();
            tokio::spawn(async move {
                while let Ok(evt) = ui_rx.recv().await {
                    match &evt {
                        UiSessionEvent::SessionStarted { phone_name, transport } => {
                            let mut s = status_clone.write().await;
                            s.state = "connected".into();
                            s.connected_phone = Some(phone_name.clone());
                            s.transport = Some(transport.to_string());
                            let _ = app_handle.emit("session", s.clone());
                        }
                        UiSessionEvent::SessionEnded => {
                            let mut s = status_clone.write().await;
                            s.state = "waiting".into();
                            s.connected_phone = None;
                            s.transport = None;
                            let _ = app_handle.emit("session", s.clone());
                        }
                        UiSessionEvent::Stats {
                            packets_per_sec,
                            bytes_per_sec,
                            estimated_loss_rate,
                            last_seen_age_ms,
                        } => {
                            let mut s = status_clone.write().await;
                            s.packets_per_sec = *packets_per_sec;
                            s.bytes_per_sec = *bytes_per_sec;
                            s.loss_estimate = *estimated_loss_rate;
                            s.last_seen_age_ms = *last_seen_age_ms;
                            if *last_seen_age_ms >= 300 && s.state == "connected" {
                                s.state = "stalled".into();
                            } else if *last_seen_age_ms < 300 && s.state == "stalled" {
                                s.state = "connected".into();
                            }
                            let _ = app_handle.emit("stats", s.clone());
                        }
                        UiSessionEvent::Rumble {
                            strong,
                            weak,
                            duration_ms,
                        } => {
                            let mut s = status_clone.write().await;
                            s.last_rumble = Some(format!("{}ms (S:{}, W:{})", duration_ms, strong, weak));
                            let _ = app_handle.emit("rumble", serde_json::json!({
                                "strong": strong,
                                "weak": weak,
                                "duration_ms": duration_ms
                            }));
                        }
                        UiSessionEvent::InputState {
                            buttons,
                            lx,
                            ly,
                            rx,
                            ry,
                            lt,
                            rt,
                            mouse_dx,
                            mouse_dy,
                            mouse_wheel,
                            mouse_buttons,
                            keys,
                        } => {
                            let _ = app_handle.emit("input", serde_json::json!({
                                "buttons": buttons,
                                "lx": lx,
                                "ly": ly,
                                "rx": rx,
                                "ry": ry,
                                "lt": lt,
                                "rt": rt,
                                "mouse_dx": mouse_dx,
                                "mouse_dy": mouse_dy,
                                "mouse_wheel": mouse_wheel,
                                "mouse_buttons": mouse_buttons,
                                "keys": keys,
                            }));
                        }
                        UiSessionEvent::Error(err) => {
                            let _ = app_handle.emit("error", err);
                        }
                    }
                }
            });

            let adb_watcher = Arc::new(service::adb::AdbWatcher::new(transport::tcp::DEFAULT_TCP_PORT));
            adb_watcher.clone().start_watcher();

            // AppState registration
            app.manage(AppState {
                store: store.clone(),
                mdns,
                selected_interface: Arc::new(RwLock::new(None)),
                settings: Arc::new(RwLock::new(initial_settings)),
                status: status_lock,
                cmd_tx: cmd_tx.clone(),
                log_buffer,
                adb_watcher,
            });

            // Tray menu: Show, Release all inputs, Target Submenu, Quit
            let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
            let release = MenuItem::with_id(app, "release", "Release all inputs", true, None::<&str>)?;
            let target_xbox = MenuItem::with_id(app, "target_xbox", "Xbox-compatible", true, None::<&str>)?;
            let target_ds4 = MenuItem::with_id(app, "target_ds4", "PlayStation-compatible", true, None::<&str>)?;
            let target_sub = Submenu::with_items(app, "Mode", true, &[&target_xbox, &target_ds4])?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

            let menu = Menu::with_items(app, &[&show, &release, &target_sub, &quit])?;

            let mut builder = TrayIconBuilder::new().menu(&menu);
            if let Some(icon) = app.default_window_icon() {
                builder = builder.icon(icon.clone());
            }

            let cmd_tx_tray = cmd_tx.clone();
            builder
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "release" => {
                        let tx = cmd_tx_tray.clone();
                        tokio::spawn(async move {
                            let _ = tx.send(SessionCommand::Disconnect).await;
                        });
                    }
                    "target_xbox" => {
                        let tx = cmd_tx_tray.clone();
                        tokio::spawn(async move {
                            let _ = tx.send(SessionCommand::SetTarget(target::TargetKind::Xbox360)).await;
                        });
                    }
                    "target_ds4" => {
                        let tx = cmd_tx_tray.clone();
                        tokio::spawn(async move {
                            let _ = tx.send(SessionCommand::SetTarget(target::TargetKind::DualShock4)).await;
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            // Window close handler: hide window instead of exiting
            if let Some(window) = app.get_webview_window("main") {
                let win_clone = window.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    }
                });
            }

            tracing::info!("Tray icon and menu successfully initialized");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            list_interfaces,
            set_interface,
            add_phone,
            list_phones,
            rename_phone,
            revoke_phone,
            get_qr,
            set_target,
            get_settings,
            set_settings,
            run_pad_test,
            get_logs,
            open_firewall_help,
            get_diagnostics,
            release_all_inputs,
            get_adb_status,
            retry_adb_reverse,
        ])
        .run(tauri::generate_context!())
        .expect("error while running padly application");
}
