#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../api.rs"]
mod api;
#[path = "../automation.rs"]
mod automation;
#[path = "../crypto.rs"]
mod crypto;
#[path = "../db.rs"]
mod db;
#[path = "../discovery.rs"]
mod discovery;
#[path = "../models.rs"]
mod models;
#[path = "../system.rs"]
mod system;

use api::AppState;
use crypto::PairingManager;
use db::LedgerDb;
use discovery::DiscoveryRegistry;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

#[cfg(windows)]
fn main() {
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::WindowBuilder;
    use wry::WebViewBuilder;

    let port: u16 = std::env::var("OCONNECT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(45820);

    // Store private identity, SQLite ledger & received files under %LOCALAPPDATA%\O-Connect-orgin
    // so the standalone .exe works from anywhere on disk!
    let data_dir = std::env::var("OCONNECT_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                PathBuf::from(local_app).join("O-Connect-orgin")
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join("data")
            }
        });
    let downloads_dir = std::env::var("OCONNECT_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| data_dir.join("received"));
    let _ = std::fs::create_dir_all(&downloads_dir);

    let db_path = data_dir.join("o-connect-ledger.db");
    let db = Arc::new(LedgerDb::open(&db_path).expect("failed to open SQLite WAL ledger"));

    let host_name = sysinfo::System::host_name().unwrap_or_else(|| "Windows-PC".into());
    let identity = db
        .load_or_create_identity(&host_name, "windows")
        .expect("failed to load or create Ed25519 identity");

    let (tx, _rx) = broadcast::channel::<String>(256);
    let discovery_reg = DiscoveryRegistry::new();
    let state = AppState {
        identity: identity.clone(),
        db,
        pairing: Arc::new(PairingManager::new()),
        discovery: discovery_reg.clone(),
        downloads_dir: downloads_dir.clone(),
        port,
        tx,
        ws_clients: Arc::new(AtomicUsize::new(0)),
        online_peers: Arc::new(Mutex::new(HashMap::new())),
        clipboard_seq: Arc::new(AtomicU64::new(0)),
        last_gamepad: Arc::new(Mutex::new(None)),
    };

    // Real UDP LAN discovery beacon & listener (port 45821)
    let disc_state = state.clone();
    discovery::spawn_udp_discovery(
        discovery_reg,
        identity.device_id.clone(),
        identity.display_name.clone(),
        identity.device_type.clone(),
        port,
        Arc::new(move |peer| {
            disc_state.broadcast(&serde_json::json!({
                "type": "peer_discovered",
                "peer": peer,
            }));
        }),
    );

    // Run Tokio HTTP/WebSocket server on background thread (embedded in same EXE!)
    let srv_state = state.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to start tokio runtime");
        rt.block_on(async move {
            let bg_state = srv_state.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(3));
                loop {
                    interval.tick().await;
                    let count = bg_state.ws_clients.load(Ordering::Relaxed);
                    if count > 0 {
                        let snap = system::collect_telemetry(bg_state.port, count);
                        bg_state.broadcast(&serde_json::json!({
                            "type": "telemetry",
                            "telemetry": snap,
                        }));
                    }
                }
            });

            let app = api::build_router(srv_state, None);
            let addr = SocketAddr::from(([0, 0, 0, 0], port));
            if let Ok(listener) = tokio::net::TcpListener::bind(addr).await {
                let _ = axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await;
            }
        });
    });

    // Brief wait so embedded HTTP server is listening before WebView2 loads
    std::thread::sleep(std::time::Duration::from_millis(250));

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("O-Connect-orgin")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(920.0, 620.0))
        .build(&event_loop)
        .expect("failed to create native window");

    let url = format!("http://127.0.0.1:{port}");
    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .with_clipboard(true)
        .build(&window)
        .expect("failed to create native WebView2 window");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O-Connect-orgin desktop EXE targets Windows.");
}
