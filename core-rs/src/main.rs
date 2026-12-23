mod api;
mod automation;
mod crypto;
mod db;
mod discovery;
mod models;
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

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("OCONNECT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(45820);

    let exe_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let data_dir = std::env::var("OCONNECT_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| exe_dir.join("data"));
    let downloads_dir = std::env::var("OCONNECT_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| data_dir.join("received"));
    let web_ui_dir = std::env::var("OCONNECT_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| exe_dir.join("web-ui"));

    std::fs::create_dir_all(&downloads_dir).expect("failed to create downloads dir");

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

    // Start real UDP LAN discovery beacon & listener (port 45821)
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

    // Background telemetry broadcaster (every 3 seconds)
    let bg_state = state.clone();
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

    let app = api::build_router(state, Some(web_ui_dir.clone()));
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let ips = system::list_lan_ips();
    let primary_ip = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());

    println!("===========================================================");
    println!("  {} (Windows)  <-->  {} (Mobile)", system::APP_NAME_WINDOWS, system::APP_NAME_MOBILE);
    println!("  Device ID  : {}", identity.device_id);
    println!("  Local UI   : http://127.0.0.1:{port}");
    println!("  Mobile URL : http://{primary_ip}:{port}/?mode=mobile");
    println!("  Data Dir   : {}", data_dir.display());
    println!("  Downloads  : {}", downloads_dir.display());
    println!("  Web UI Dir : {}", web_ui_dir.display());
    println!("===========================================================");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("server error");
}
