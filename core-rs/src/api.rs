use crate::automation;
use crate::crypto::{LocalIdentity, PairingManager};
use crate::db::LedgerDb;
use crate::discovery::{self, DiscoveryRegistry};
use crate::models::{
    AutomationRule, ClipboardMeta, FeatureGrant, GamepadState, TransferRecord,
    CORE_PROTOCOL_GENERATION,
};
use crate::system;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{Duration as ChronoDuration, Utc};
use futures_util::{SinkExt, StreamExt};
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct AppState {
    pub identity: LocalIdentity,
    pub db: Arc<LedgerDb>,
    pub pairing: Arc<PairingManager>,
    pub discovery: DiscoveryRegistry,
    pub downloads_dir: PathBuf,
    pub port: u16,
    pub tx: broadcast::Sender<String>,
    pub ws_clients: Arc<AtomicUsize>,
    pub online_peers: Arc<Mutex<HashMap<String, OnlinePeerInfo>>>,
    pub clipboard_seq: Arc<AtomicU64>,
    pub last_gamepad: Arc<Mutex<Option<GamepadState>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlinePeerInfo {
    pub device_id: String,
    pub route: String,
    pub battery_pct: Option<u8>,
    pub charging: Option<bool>,
    pub ping_ms: Option<f64>,
    pub last_seen: String,
}

impl AppState {
    pub fn broadcast(&self, val: &serde_json::Value) {
        if let Ok(s) = serde_json::to_string(val) {
            let _ = self.tx.send(s);
        }
    }

    pub fn merged_devices(&self) -> Vec<crate::models::PairedDevice> {
        let mut list = self.db.list_devices().unwrap_or_default();
        let online = self.online_peers.lock().unwrap();
        for d in &mut list {
            if let Some(info) = online.get(&d.device_id) {
                d.reachability = "Ready".into();
                d.last_route = info.route.clone();
                d.battery_pct = info.battery_pct;
                d.charging = info.charging;
                d.ping_ms = info.ping_ms;
                d.last_seen_at = info.last_seen.clone();
            } else if d.paused {
                d.reachability = "Paused".into();
            } else {
                d.reachability = "Offline".into();
            }
        }
        list
    }
}

// Embedded standalone UI assets (so O-Connect-orgin.exe works from anywhere with zero external files!)
const EMBED_INDEX_HTML: &str = include_str!("../../web-ui/index.html");
const EMBED_STYLES_CSS: &str = include_str!("../../web-ui/styles.css");
const EMBED_APP_JS: &str = include_str!("../../web-ui/app.js");
const EMBED_MANIFEST_JSON: &str = include_str!("../../web-ui/manifest.json");

async fn serve_index() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], EMBED_INDEX_HTML)
}
async fn serve_styles() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], EMBED_STYLES_CSS)
}
async fn serve_app_js() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], EMBED_APP_JS)
}
async fn serve_manifest() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/manifest+json")], EMBED_MANIFEST_JSON)
}

pub fn build_router(state: AppState, web_ui_dir: Option<PathBuf>) -> Router {
    use tower_http::cors::CorsLayer;
    use tower_http::services::ServeDir;

    let router = Router::new()
        // Core status & diagnostics
        .route("/api/status", get(get_status))
        .route("/api/diagnostics", get(get_diagnostics))
        .route("/api/discovery/scan", get(discovery_scan))
        .route("/api/discovery/peers", get(discovery_peers))
        .route("/api/remote/auth-check", get(remote_auth_check))
        // Pairing & Permanent Devices
        .route("/api/pairing/new", post(create_pairing_invite))
        .route("/api/pairing/active", get(get_active_pairing))
        .route("/api/pairing/qr.svg", get(get_pairing_qr_svg))
        .route("/api/pairing/join", post(join_pairing))
        .route("/api/pairing/confirm", post(confirm_pairing))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/:id", delete(revoke_device).put(update_device))
        .route("/api/devices/:id/grants", put(update_device_grants))
        .route("/api/devices/:id/ping", post(ping_device))
        // File Transfers (BLAKE3 verified, atomic staging)
        .route("/api/transfers", get(list_transfers))
        .route("/api/transfers/upload", post(upload_file))
        .route("/api/transfers/clear-history", post(clear_transfer_history))
        .route("/api/transfers/open-folder", post(open_downloads_folder))
        .route("/api/files/download/:filename", get(download_received_file))
        .route("/api/files/list", get(list_received_files))
        // Metadata-First Universal Clipboard
        .route("/api/clipboard", get(list_clipboard).post(push_clipboard).delete(clear_clipboard))
        .route("/api/clipboard/:op_id/payload", get(fetch_clipboard_payload))
        .route("/api/clipboard/pull-os", post(pull_os_clipboard))
        // Keyboard, Media, Mirror & Gamepad
        .route("/api/input/text", post(send_input_text))
        .route("/api/media/action", post(media_action))
        .route("/api/mirror/frame.jpg", get(get_mirror_frame))
        .route("/api/gamepad", get(get_gamepad_state))
        // Automation Engine
        .route("/api/automation/actions", get(get_named_actions))
        .route("/api/automation/rules", get(list_rules).post(upsert_rule))
        .route("/api/automation/rules/:id", delete(delete_rule))
        .route("/api/automation/rules/:id/run", post(run_rule_now))
        .route("/api/automation/run-action", post(run_named_action))
        .route("/api/automation/logs", get(list_automation_logs))
        // WebSocket hub (real-time telemetry, heartbeats, clipboard, input, gamepad, automation events)
        .route("/ws", get(ws_handler));

    let router = if let Some(dir) = web_ui_dir {
        router.fallback_service(ServeDir::new(dir))
    } else {
        router
            .route("/", get(serve_index))
            .route("/index.html", get(serve_index))
            .route("/styles.css", get(serve_styles))
            .route("/app.js", get(serve_app_js))
            .route("/manifest.json", get(serve_manifest))
            .fallback(serve_index)
    };

    router.layer(CorsLayer::permissive()).with_state(state)
}

async fn get_status(State(st): State<AppState>) -> impl IntoResponse {
    let ws_count = st.ws_clients.load(Ordering::Relaxed);
    let telemetry = system::collect_telemetry(st.port, ws_count);
    let devices = st.merged_devices();
    let online_count = devices.iter().filter(|d| d.reachability == "Ready").count();
    Json(serde_json::json!({
        "identity": {
            "device_id": st.identity.device_id,
            "display_name": st.identity.display_name,
            "device_type": st.identity.device_type,
            "public_key_hex": st.identity.public_key_hex,
            "protocol_generation": CORE_PROTOCOL_GENERATION,
        },
        "telemetry": telemetry,
        "paired_count": devices.len(),
        "online_count": online_count,
        "downloads_dir": st.downloads_dir.display().to_string(),
        "transport": "HTTP/WebSocket LAN (QUIC-ready envelope v1)",
    }))
}

async fn discovery_scan(State(st): State<AppState>) -> impl IntoResponse {
    let reg = st.discovery.clone();
    let report = tokio::task::spawn_blocking(move || discovery::build_discovery_report(&reg))
        .await
        .unwrap_or_else(|_| discovery::DiscoveryReport {
            scanned_at: Utc::now().to_rfc3339(),
            wifi: discovery::WifiInfo {
                connected: false,
                ssid: None,
                radio_type: None,
                band: None,
                signal_pct: None,
                rx_mbps: None,
                tx_mbps: None,
                raw_note: Some("Scan task failed".into()),
            },
            interfaces: Vec::new(),
            oconnect_peers: Vec::new(),
            nearby_hints: Vec::new(),
        });
    Json(report)
}

#[derive(Deserialize)]
struct AuthCheckQuery {
    device_id: Option<String>,
    token: Option<String>,
}

async fn remote_auth_check(
    State(st): State<AppState>,
    Query(q): Query<AuthCheckQuery>,
) -> impl IntoResponse {
    let did = q.device_id.unwrap_or_default();
    let tok = q.token.unwrap_or_default();
    let dev_exists = st.db.get_device(&did).ok().flatten().is_some();
    let valid = dev_exists && st.db.verify_device_token(&did, &tok);
    if valid {
        (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "authorized": true,
                "device_id": did,
                "host_name": st.identity.display_name,
                "message": "Registered device verified for remote server mode.",
            })),
        )
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "ok": false,
                "authorized": false,
                "error": "Unregistered device or invalid remote token.",
            })),
        )
    }
}

async fn discovery_peers(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.discovery.list())
}

async fn get_diagnostics(State(st): State<AppState>) -> impl IntoResponse {
    let ws_count = st.ws_clients.load(Ordering::Relaxed);
    let telemetry = system::collect_telemetry(st.port, ws_count);
    let has_lan = telemetry.primary_ip != "127.0.0.1";
    let advice = if !has_lan {
        "Only loopback detected. Connect this PC and phone to the same Wi-Fi, hotspot, or USB tethering network."
    } else {
        "Local LAN interface active. Scan the QR code on O-Konnect-S to register a permanent paired link."
    };
    Json(serde_json::json!({
        "telemetry": telemetry,
        "link_status": if has_lan { "LAN Ready" } else { "Loopback Only" },
        "primary_url": format!("http://{}:{}", telemetry.primary_ip, st.port),
        "driver_checks": {
            "virtual_display_iddcx": { "status": "Unavailable", "note": "Requires separately signed Windows IddCx driver." },
            "virtual_xinput_vigembus": { "status": "Limited", "note": "Live gamepad stream works; system Xbox emulation needs ViGEmBus." },
            "virtual_camera": { "status": "Unavailable", "note": "Requires native camera helper + virtual camera driver." },
            "blake3_hashing": { "status": "Verified", "note": "SIMD-ready BLAKE3 active in Rust core." },
            "sqlite_wal_ledger": { "status": "Verified", "note": "Persistent WAL ledger active." },
        },
        "advice": advice,
    }))
}

async fn create_pairing_invite(State(st): State<AppState>) -> impl IntoResponse {
    let inv = st.pairing.create_invitation();
    let ips = system::list_lan_ips();
    let ip = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let join_url = format!("http://{}:{}/?mode=mobile&pair={}", ip, st.port, inv.pin_code);
    Json(serde_json::json!({
        "invite_id": inv.invite_id,
        "pin_code": inv.pin_code,
        "expires_in_secs": 120,
        "join_url": join_url,
        "host_device_id": st.identity.device_id,
        "host_name": st.identity.display_name,
        "host_public_key_hex": st.identity.public_key_hex,
    }))
}

async fn get_active_pairing(State(st): State<AppState>) -> impl IntoResponse {
    let ips = system::list_lan_ips();
    let ip = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    if let Some((inv, remaining)) = st.pairing.get_active_invitation() {
        let join_url = format!("http://{}:{}/?mode=mobile&pair={}", ip, st.port, inv.pin_code);
        return Json(serde_json::json!({
            "active": true,
            "pin_code": inv.pin_code,
            "expires_in_secs": remaining,
            "join_url": join_url,
            "peer_pending": inv.peer_public_key_hex.is_some(),
            "peer_id": inv.peer_id,
            "peer_name": inv.peer_name,
            "peer_type": inv.peer_type,
            "sas_code": inv.sas_code,
        }));
    }
    Json(serde_json::json!({ "active": false }))
}

async fn get_pairing_qr_svg(State(st): State<AppState>) -> Response {
    let ips = system::list_lan_ips();
    let ip = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let inv = match st.pairing.get_active_invitation() {
        Some((i, _)) => i,
        None => st.pairing.create_invitation(),
    };
    let join_url = format!("http://{}:{}/?mode=mobile&pair={}", ip, st.port, inv.pin_code);
    let code = match QrCode::new(join_url.as_bytes()) {
        Ok(c) => c,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "QR error").into_response(),
    };
    let svg_str = code
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#173351"))
        .light_color(svg::Color("#FFFFFF"))
        .build();
    ([(header::CONTENT_TYPE, "image/svg+xml")], svg_str).into_response()
}

#[derive(Deserialize)]
struct JoinPairingReq {
    pin_code: String,
    peer_id: String,
    peer_name: String,
    #[serde(default = "default_android")]
    peer_type: String,
    peer_public_key_hex: String,
    peer_nonce: String,
}
fn default_android() -> String {
    "android".into()
}

async fn join_pairing(
    State(st): State<AppState>,
    Json(req): Json<JoinPairingReq>,
) -> impl IntoResponse {
    match st.pairing.start_handshake(
        &req.pin_code,
        &st.identity.public_key_hex,
        req.peer_id,
        req.peer_name,
        req.peer_type,
        req.peer_public_key_hex,
        req.peer_nonce,
    ) {
        Ok(inv) => {
            st.broadcast(&serde_json::json!({
                "type": "pairing_pending",
                "pin_code": inv.pin_code,
                "peer_id": inv.peer_id,
                "peer_name": inv.peer_name,
                "peer_type": inv.peer_type,
                "sas_code": inv.sas_code,
            }));
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "pin_code": inv.pin_code,
                    "sas_code": inv.sas_code,
                    "host_device_id": st.identity.device_id,
                    "host_name": st.identity.display_name,
                    "host_public_key_hex": st.identity.public_key_hex,
                    "message": "Confirm matching SAS code on both screens to establish permanent trust.",
                })),
            )
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

#[derive(Deserialize)]
struct ConfirmPairingReq {
    pin_code: String,
    #[serde(default)]
    accept: bool,
}

async fn confirm_pairing(
    State(st): State<AppState>,
    Json(req): Json<ConfirmPairingReq>,
) -> impl IntoResponse {
    if !req.accept {
        st.pairing.cancel(&req.pin_code);
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "status": "cancelled" })),
        );
    }
    match st.pairing.confirm_host(&req.pin_code) {
        Ok(inv) => {
            let pid = inv.peer_id.unwrap_or_default();
            let pname = inv.peer_name.unwrap_or_else(|| "Paired Device".into());
            let ptype = inv.peer_type.unwrap_or_else(|| "android".into());
            let ppk = inv.peer_public_key_hex.unwrap_or_default();
            match st.db.upsert_device(&pid, &pname, &ptype, &ppk, "LAN Wi-Fi") {
                Ok(dev) => {
                    // Generate persistent per-device remote auth token (registered-device-only server access)
                    let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
                    let _ = st.db.set_device_token(&pid, &token);
                    st.broadcast(&serde_json::json!({
                        "type": "device_paired",
                        "device": dev,
                        "device_id": pid,
                        "auth_token": token,
                        "sas_code": inv.sas_code,
                    }));
                    (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "ok": true,
                            "status": "paired_permanently",
                            "device": dev,
                            "auth_token": token,
                        })),
                    )
                }
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "ok": false, "error": e })),
                ),
            }
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

async fn list_devices(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.merged_devices())
}

async fn revoke_device(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    st.online_peers.lock().unwrap().remove(&id);
    match st.db.revoke_device(&id) {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "device_revoked", "device_id": id }));
            (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

#[derive(Deserialize)]
struct UpdateDeviceReq {
    display_name: Option<String>,
    favorite: Option<bool>,
    paused: Option<bool>,
    permanent_reconnect: Option<bool>,
}

async fn update_device(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateDeviceReq>,
) -> impl IntoResponse {
    match st.db.update_device_flags(
        &id,
        req.display_name.as_deref(),
        req.favorite,
        req.paused,
        req.permanent_reconnect,
    ) {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "devices_updated" }));
            (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

async fn update_device_grants(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(grants): Json<Vec<FeatureGrant>>,
) -> impl IntoResponse {
    match st.db.update_device_grants(&id, &grants) {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "grants_updated", "device_id": id }));
            (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

async fn ping_device(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let ev = serde_json::json!({
        "type": "ring",
        "peer_id": id,
        "message": format!("Ping from {}", st.identity.display_name),
        "timestamp": Utc::now().to_rfc3339(),
    });
    st.broadcast(&ev);
    Json(serde_json::json!({ "ok": true, "sent": ev }))
}

async fn list_transfers(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.db.list_transfers().unwrap_or_default())
}

async fn clear_transfer_history(State(st): State<AppState>) -> impl IntoResponse {
    match st.db.clear_transfer_history() {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "transfers_updated" }));
            Json(serde_json::json!({ "ok": true }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn open_downloads_folder(State(st): State<AppState>) -> impl IntoResponse {
    match system::open_folder(&st.downloads_dir) {
        Ok(msg) => Json(serde_json::json!({ "ok": true, "message": msg })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn upload_file(
    State(st): State<AppState>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let mut peer_id = "local-ui".to_string();
    let mut peer_name = "Local Device".to_string();
    let mut declared_hash: Option<String> = None;
    let mut saved_records = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "peer_id" {
            if let Ok(t) = field.text().await {
                if !t.is_empty() {
                    peer_id = t;
                }
            }
            continue;
        }
        if name == "peer_name" {
            if let Ok(t) = field.text().await {
                if !t.is_empty() {
                    peer_name = t;
                }
            }
            continue;
        }
        if name == "blake3" {
            if let Ok(t) = field.text().await {
                if !t.is_empty() {
                    declared_hash = Some(t.to_lowercase());
                }
            }
            continue;
        }
        if name == "file" {
            let raw_name = field.file_name().unwrap_or("received.bin").to_string();
            let rel_path = match system::sanitize_relative_path(&raw_name) {
                Ok(p) => p,
                Err(e) => {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "ok": false, "error": e })),
                    );
                }
            };
            let op_id = uuid::Uuid::new_v4().to_string();
            let now = Utc::now().to_rfc3339();
            let final_path = system::unique_dest_path(&st.downloads_dir, &rel_path);
            if let Some(parent) = final_path.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            let part_path = final_path.with_extension(format!(
                "{}.part",
                final_path
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_else(|| "bin".into())
            ));

            let start = std::time::Instant::now();
            let mut file = match tokio::fs::File::create(&part_path).await {
                Ok(f) => f,
                Err(e) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({ "ok": false, "error": format!("stage create failed: {e}") })),
                    );
                }
            };

            let mut hasher = blake3::Hasher::new();
            let mut total_bytes: u64 = 0;
            let mut f = field;
            while let Ok(Some(chunk)) = f.chunk().await {
                hasher.update(&chunk);
                total_bytes += chunk.len() as u64;
                if let Err(e) = file.write_all(&chunk).await {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({ "ok": false, "error": format!("disk write failed: {e}") })),
                    );
                }
            }
            let _ = file.flush().await;
            drop(file);

            let computed_hash = hasher.finalize().to_hex().to_string();
            if let Some(ref exp) = declared_hash {
                if exp != &computed_hash {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "ok": false, "error": "BLAKE3 digest mismatch; staged file discarded" })),
                    );
                }
            }

            // Atomic commit from .part to final destination
            if let Err(e) = tokio::fs::rename(&part_path, &final_path).await {
                let _ = tokio::fs::remove_file(&part_path).await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "ok": false, "error": format!("atomic commit failed: {e}") })),
                );
            }

            let elapsed_ms = start.elapsed().as_millis().max(1) as u64;
            let speed_bps = (total_bytes * 1000) / elapsed_ms;
            let saved_name = final_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or(raw_name.clone());

            let rec = TransferRecord {
                op_id,
                peer_id: peer_id.clone(),
                peer_name: peer_name.clone(),
                direction: "receive".into(),
                filename: saved_name.clone(),
                relative_path: rel_path.display().to_string(),
                total_bytes,
                transferred_bytes: total_bytes,
                chunk_size: 262_144,
                blake3_hash: Some(computed_hash),
                status: "completed".into(),
                saved_path: Some(final_path.display().to_string()),
                error: None,
                speed_bps,
                created_at: now.clone(),
                updated_at: Utc::now().to_rfc3339(),
            };
            let _ = st.db.record_transfer(&rec);
            st.broadcast(&serde_json::json!({ "type": "transfer_completed", "transfer": rec }));

            // Fire automation trigger: file_received
            let mut ctx = HashMap::new();
            ctx.insert("title".into(), "File Received".into());
            ctx.insert("body".into(), format!("{saved_name} verified with BLAKE3"));
            let evs = automation::fire_trigger(&st.db, &st.downloads_dir, "file_received", Some(&peer_id), &ctx);
            for ev in evs {
                st.broadcast(&ev);
            }

            saved_records.push(rec);
        }
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "transfers": saved_records })),
    )
}

async fn list_received_files(State(st): State<AppState>) -> impl IntoResponse {
    let mut files = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(&st.downloads_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            if let Ok(meta) = entry.metadata().await {
                if meta.is_file() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.ends_with(".part") {
                        continue;
                    }
                    files.push(serde_json::json!({
                        "name": name,
                        "size": meta.len(),
                        "download_url": format!("/api/files/download/{}", name),
                    }));
                }
            }
        }
    }
    Json(files)
}

async fn download_received_file(
    State(st): State<AppState>,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    let rel = match system::sanitize_relative_path(&filename) {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let path = st.downloads_dir.join(rel);
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{filename}\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "File not found").into_response(),
    }
}

async fn list_clipboard(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.db.list_clipboard_meta().unwrap_or_default())
}

#[derive(Deserialize)]
struct PushClipboardReq {
    origin_device_id: Option<String>,
    origin_name: Option<String>,
    text: String,
    #[serde(default = "default_plain")]
    content_type: String,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    write_os: bool,
}
fn default_plain() -> String {
    "text/plain".into()
}

async fn push_clipboard(
    State(st): State<AppState>,
    Json(req): Json<PushClipboardReq>,
) -> impl IntoResponse {
    if req.sensitive {
        return Json(serde_json::json!({
            "ok": true,
            "skipped": true,
            "reason": "Sensitive clipboard item skipped by privacy policy"
        }));
    }
    let seq = st.clipboard_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let mut h = Sha256::new();
    h.update(req.text.as_bytes());
    let sha = hex::encode(h.finalize());
    let preview: String = req.text.chars().take(120).collect();
    let now = Utc::now();
    let expires = now + ChronoDuration::minutes(15);
    let meta = ClipboardMeta {
        op_id: uuid::Uuid::new_v4().to_string(),
        origin_device_id: req.origin_device_id.unwrap_or_else(|| st.identity.device_id.clone()),
        origin_name: req.origin_name.unwrap_or_else(|| st.identity.display_name.clone()),
        sequence: seq,
        content_type: if req.text.starts_with("http://") || req.text.starts_with("https://") {
            "url".into()
        } else {
            req.content_type
        },
        byte_size: req.text.len(),
        preview,
        sha256: sha,
        expires_at: expires.to_rfc3339(),
        sensitive: false,
        created_at: now.to_rfc3339(),
    };
    let _ = st.db.save_clipboard(&meta, Some(&req.text));
    if req.write_os {
        let _ = system::write_os_clipboard(&req.text);
    }
    // Metadata-first broadcast (never sends full payload passively!)
    st.broadcast(&serde_json::json!({
        "type": "clipboard_meta",
        "meta": meta,
    }));

    let evs = automation::fire_trigger(
        &st.db,
        &st.downloads_dir,
        "clipboard_updated",
        Some(&meta.origin_device_id),
        &HashMap::new(),
    );
    for ev in evs {
        st.broadcast(&ev);
    }

    Json(serde_json::json!({ "ok": true, "meta": meta }))
}

async fn fetch_clipboard_payload(
    State(st): State<AppState>,
    AxumPath(op_id): AxumPath<String>,
) -> impl IntoResponse {
    match st.db.get_clipboard_payload(&op_id) {
        Ok(Some(text)) => (StatusCode::OK, Json(serde_json::json!({ "ok": true, "op_id": op_id, "text": text }))),
        Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({ "ok": false, "error": "Clipboard payload expired or missing" }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "ok": false, "error": e }))),
    }
}

async fn pull_os_clipboard(State(st): State<AppState>) -> impl IntoResponse {
    match system::read_os_clipboard() {
        Ok(text) => {
            if text.trim().is_empty() {
                return Json(serde_json::json!({ "ok": false, "error": "OS clipboard is empty" }));
            }
            let seq = st.clipboard_seq.fetch_add(1, Ordering::Relaxed) + 1;
            let mut h = Sha256::new();
            h.update(text.as_bytes());
            let sha = hex::encode(h.finalize());
            let now = Utc::now();
            let meta = ClipboardMeta {
                op_id: uuid::Uuid::new_v4().to_string(),
                origin_device_id: st.identity.device_id.clone(),
                origin_name: st.identity.display_name.clone(),
                sequence: seq,
                content_type: if text.starts_with("http://") || text.starts_with("https://") { "url".into() } else { "text/plain".into() },
                byte_size: text.len(),
                preview: text.chars().take(120).collect(),
                sha256: sha,
                expires_at: (now + ChronoDuration::minutes(15)).to_rfc3339(),
                sensitive: false,
                created_at: now.to_rfc3339(),
            };
            let _ = st.db.save_clipboard(&meta, Some(&text));
            st.broadcast(&serde_json::json!({ "type": "clipboard_meta", "meta": meta }));
            Json(serde_json::json!({ "ok": true, "meta": meta }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn clear_clipboard(State(st): State<AppState>) -> impl IntoResponse {
    let _ = st.db.clear_clipboard();
    st.broadcast(&serde_json::json!({ "type": "clipboard_cleared" }));
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct InputTextReq {
    text: String,
    #[serde(default)]
    press_enter: bool,
    #[serde(default)]
    peer_id: String,
}

async fn send_input_text(
    State(st): State<AppState>,
    Json(req): Json<InputTextReq>,
) -> impl IntoResponse {
    // Never log typed text (K06 privacy rule)
    let to_send = if req.press_enter {
        format!("{}\n", req.text)
    } else {
        req.text
    };
    let status = system::type_text_windows(&to_send);
    st.broadcast(&serde_json::json!({
        "type": "input_ack",
        "peer_id": req.peer_id,
        "accepted": status.is_ok(),
        "timestamp": Utc::now().to_rfc3339(),
    }));
    match status {
        Ok(m) => Json(serde_json::json!({ "ok": true, "message": m })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct MediaActionReq {
    action: String,
}

async fn media_action(Json(req): Json<MediaActionReq>) -> impl IntoResponse {
    match system::send_media_key(&req.action) {
        Ok(m) => Json(serde_json::json!({ "ok": true, "message": m })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct MirrorQuery {
    w: Option<u32>,
    q: Option<u8>,
}

async fn get_mirror_frame(Query(q): Query<MirrorQuery>) -> Response {
    let w = q.w.unwrap_or(960);
    let qual = q.q.unwrap_or(60);
    match tokio::task::spawn_blocking(move || system::capture_screen_jpeg(w, qual)).await {
        Ok(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "image/jpeg".to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "capture task failed").into_response(),
    }
}

async fn get_gamepad_state(State(st): State<AppState>) -> impl IntoResponse {
    let g = st.last_gamepad.lock().unwrap().clone();
    Json(g)
}

async fn get_named_actions() -> impl IntoResponse {
    Json(automation::list_named_actions())
}

async fn list_rules(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.db.list_rules().unwrap_or_default())
}

async fn upsert_rule(
    State(st): State<AppState>,
    Json(mut rule): Json<AutomationRule>,
) -> impl IntoResponse {
    if !automation::is_valid_action(&rule.action_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Action is not in owner-defined allowlist" })),
        );
    }
    if rule.rule_id.trim().is_empty() {
        rule.rule_id = format!("rule-{}", uuid::Uuid::new_v4().to_string().split('-').next().unwrap_or("x"));
    }
    if rule.created_at.trim().is_empty() {
        rule.created_at = Utc::now().to_rfc3339();
    }
    match st.db.upsert_rule(&rule) {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "automation_updated" }));
            (StatusCode::OK, Json(serde_json::json!({ "ok": true, "rule": rule })))
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        ),
    }
}

async fn delete_rule(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    match st.db.delete_rule(&id) {
        Ok(()) => {
            st.broadcast(&serde_json::json!({ "type": "automation_updated" }));
            Json(serde_json::json!({ "ok": true }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn run_rule_now(
    State(st): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let rules = st.db.list_rules().unwrap_or_default();
    let Some(rule) = rules.into_iter().find(|r| r.rule_id == id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "Rule not found" })),
        );
    };
    let op_uuid = uuid::Uuid::new_v4().to_string();
    let out = automation::execute_action(
        &st.db,
        &st.downloads_dir,
        &op_uuid,
        Some(&rule.rule_id),
        &rule.action_id,
        &rule.action_params,
        None,
        "manual",
    );
    if let Some(ev) = out.broadcast_event {
        st.broadcast(&ev);
    }
    st.broadcast(&serde_json::json!({
        "type": "automation_executed",
        "rule_id": rule.rule_id,
        "rule_name": rule.name,
        "action_id": rule.action_id,
        "status": out.status,
        "message": out.message,
    }));
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": out.status == "ok",
            "status": out.status,
            "message": out.message,
            "client_op_uuid": op_uuid,
        })),
    )
}

#[derive(Deserialize)]
struct RunActionReq {
    action_id: String,
    #[serde(default)]
    client_op_uuid: Option<String>,
    #[serde(default)]
    params: HashMap<String, String>,
    peer_id: Option<String>,
}

async fn run_named_action(
    State(st): State<AppState>,
    Json(req): Json<RunActionReq>,
) -> impl IntoResponse {
    let op_uuid = req
        .client_op_uuid
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let out = automation::execute_action(
        &st.db,
        &st.downloads_dir,
        &op_uuid,
        None,
        &req.action_id,
        &req.params,
        req.peer_id.as_deref(),
        "manual",
    );
    if let Some(ev) = out.broadcast_event {
        st.broadcast(&ev);
    }
    st.broadcast(&serde_json::json!({
        "type": "automation_executed",
        "action_id": req.action_id,
        "status": out.status,
        "message": out.message,
    }));
    Json(serde_json::json!({
        "ok": out.status == "ok",
        "status": out.status,
        "message": out.message,
        "client_op_uuid": op_uuid,
    }))
}

async fn list_automation_logs(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.db.list_automation_logs().unwrap_or_default())
}

#[derive(Deserialize)]
struct WsQuery {
    device_id: Option<String>,
    #[allow(dead_code)]
    name: Option<String>,
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(q): Query<WsQuery>,
    State(st): State<AppState>,
) -> impl IntoResponse {
    let real_route = if addr.ip().is_loopback() {
        "USB / Localhost (127.0.0.1)".to_string()
    } else {
        format!("LAN ({})", addr.ip())
    };
    ws.on_upgrade(move |socket| handle_ws(socket, st, q.device_id, real_route))
}

async fn handle_ws(
    socket: WebSocket,
    st: AppState,
    query_device_id: Option<String>,
    real_route: String,
) {
    st.ws_clients.fetch_add(1, Ordering::Relaxed);
    let (mut sender, mut receiver) = socket.split();
    let mut rx = st.tx.subscribe();
    let mut bound_peer_id: Option<String> = None;

    if let Some(ref did) = query_device_id {
        if let Ok(Some(dev)) = st.db.get_device(did) {
            if dev.trusted && !dev.paused {
                bound_peer_id = Some(did.clone());
                st.online_peers.lock().unwrap().insert(
                    did.clone(),
                    OnlinePeerInfo {
                        device_id: did.clone(),
                        route: real_route.clone(),
                        battery_pct: None,
                        charging: None,
                        ping_ms: None,
                        last_seen: Utc::now().to_rfc3339(),
                    },
                );
                st.db.touch_device(did, &real_route);
                let evs = automation::fire_trigger(
                    &st.db,
                    &st.downloads_dir,
                    "device_connected",
                    Some(did),
                    &HashMap::new(),
                );
                for ev in evs {
                    st.broadcast(&ev);
                }
                st.broadcast(&serde_json::json!({ "type": "devices_updated" }));
            }
        }
    }

    // Send initial hello
    let hello = serde_json::json!({
        "type": "hello",
        "device_id": st.identity.device_id,
        "display_name": st.identity.display_name,
        "protocol_generation": CORE_PROTOCOL_GENERATION,
    });
    let _ = sender.send(Message::Text(hello.to_string())).await;

    let send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            if sender.send(Message::Text(msg)).await.is_err() {
                break;
            }
        }
    });

    let st_recv = st.clone();
    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(txt) = msg {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match kind {
                    "ping" => {
                        let ts = val.get("ts").cloned().unwrap_or(serde_json::json!(0));
                        st_recv.broadcast(&serde_json::json!({ "type": "pong", "ts": ts }));
                    }
                    "hello_peer" => {
                        if let Some(pid) = val.get("device_id").and_then(|v| v.as_str()) {
                            if let Ok(Some(dev)) = st_recv.db.get_device(pid) {
                                if dev.trusted && !dev.paused {
                                    let battery = val.get("battery_pct").and_then(|v| v.as_u64()).map(|n| n.min(100) as u8);
                                    let charging = val.get("charging").and_then(|v| v.as_bool());
                                    let ping_ms = val.get("ping_ms").and_then(|v| v.as_f64());
                                    let route = val.get("route").and_then(|v| v.as_str()).unwrap_or(&real_route).to_string();
                                    let newly_online = bound_peer_id.as_deref() != Some(pid);
                                    bound_peer_id = Some(pid.to_string());
                                    st_recv.online_peers.lock().unwrap().insert(
                                        pid.to_string(),
                                        OnlinePeerInfo {
                                            device_id: pid.to_string(),
                                            route: route.clone(),
                                            battery_pct: battery,
                                            charging,
                                            ping_ms,
                                            last_seen: Utc::now().to_rfc3339(),
                                        },
                                    );
                                    st_recv.db.touch_device(pid, &route);
                                    if newly_online {
                                        let evs = automation::fire_trigger(
                                            &st_recv.db,
                                            &st_recv.downloads_dir,
                                            "device_connected",
                                            Some(pid),
                                            &HashMap::new(),
                                        );
                                        for ev in evs {
                                            st_recv.broadcast(&ev);
                                        }
                                    }
                                    st_recv.broadcast(&serde_json::json!({ "type": "devices_updated" }));
                                }
                            }
                        }
                    }
                    "gamepad" => {
                        if let Ok(g) = serde_json::from_value::<GamepadState>(val.clone()) {
                            *st_recv.last_gamepad.lock().unwrap() = Some(g.clone());
                            st_recv.broadcast(&serde_json::json!({ "type": "gamepad", "state": g }));
                        }
                    }
                    "call_incoming" => {
                        let pid = val.get("peer_id").and_then(|v| v.as_str());
                        let evs = automation::fire_trigger(
                            &st_recv.db,
                            &st_recv.downloads_dir,
                            "call_incoming",
                            pid,
                            &HashMap::new(),
                        );
                        for ev in evs {
                            st_recv.broadcast(&ev);
                        }
                    }
                    "key_release_all" => {
                        st_recv.broadcast(&serde_json::json!({ "type": "keys_released" }));
                    }
                    "mirror_frame" | "mirror_stopped" => {
                        // Relay live screen mirror frames from broadcaster (PC) to connected viewers (Mobile)
                        st_recv.broadcast(&val);
                    }
                    _ => {}
                }
            }
        }
    }

    send_task.abort();
    st.ws_clients.fetch_sub(1, Ordering::Relaxed);
    if let Some(pid) = bound_peer_id {
        st.online_peers.lock().unwrap().remove(&pid);
        let evs = automation::fire_trigger(
            &st.db,
            &st.downloads_dir,
            "device_disconnected",
            Some(&pid),
            &HashMap::new(),
        );
        for ev in evs {
            st.broadcast(&ev);
        }
        st.broadcast(&serde_json::json!({ "type": "devices_updated" }));
        // Always release any held modifiers on disconnect (K05 safety rule!)
        st.broadcast(&serde_json::json!({ "type": "keys_released" }));
    }
}
