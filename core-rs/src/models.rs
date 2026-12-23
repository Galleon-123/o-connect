use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const CORE_PROTOCOL_GENERATION: u32 = 1;

/// Feature grant entry for independent per-feature/per-direction permissions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureGrant {
    pub feature_id: String,
    pub feature_version: u32,
    pub direction: String, // "in", "out", "both"
    pub enabled: bool,
    pub state: String,     // "Verified", "Limited", "Unavailable", "Untested"
    pub reason: Option<String>,
}

/// Default stricter grants per spec (off until explicitly enabled, except basic connectivity/status).
pub fn default_feature_grants() -> Vec<FeatureGrant> {
    vec![
        FeatureGrant {
            feature_id: "connectivity".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: true,
            state: "Verified".into(),
            reason: None,
        },
        FeatureGrant {
            feature_id: "file_transfer".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: true,
            state: "Verified".into(),
            reason: None,
        },
        FeatureGrant {
            feature_id: "clipboard".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: false, // Stricter default: user enables explicitly
            state: "Verified".into(),
            reason: Some("Auto-sync off by default; manual Send/Receive always available.".into()),
        },
        FeatureGrant {
            feature_id: "keyboard".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: false,
            state: "Limited".into(),
            reason: Some("Windows key injection uses user-space helper; Android global IME needs native wrapper.".into()),
        },
        FeatureGrant {
            feature_id: "gamepad".into(),
            feature_version: 1,
            direction: "in".into(),
            enabled: false,
            state: "Limited".into(),
            reason: Some("Live telemetry works; system-level Xbox XInput requires separately signed ViGEmBus driver.".into()),
        },
        FeatureGrant {
            feature_id: "notifications".into(),
            feature_version: 1,
            direction: "in".into(),
            enabled: false,
            state: "Limited".into(),
            reason: Some("In-app notification relay works; Android OS listener requires native wrapper.".into()),
        },
        FeatureGrant {
            feature_id: "automation".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: true,
            state: "Verified".into(),
            reason: None,
        },
        FeatureGrant {
            feature_id: "mirror".into(),
            feature_version: 1,
            direction: "both".into(),
            enabled: false,
            state: "Limited".into(),
            reason: Some("Preview mode available; 60fps DXGI/MediaProjection capture requires native helpers.".into()),
        },
        FeatureGrant {
            feature_id: "extend_display".into(),
            feature_version: 1,
            direction: "out".into(),
            enabled: false,
            state: "Unavailable".into(),
            reason: Some("Requires separately signed Windows IddCx indirect display driver.".into()),
        },
        FeatureGrant {
            feature_id: "shared_camera".into(),
            feature_version: 1,
            direction: "in".into(),
            enabled: false,
            state: "Unavailable".into(),
            reason: Some("Requires native camera capture and virtual camera driver.".into()),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub device_id: String,
    pub display_name: String,
    pub device_type: String, // "windows", "android", "tablet", "linux"
    pub public_key_hex: String,
    pub trusted: bool,
    pub permanent_reconnect: bool,
    pub reachability: String, // "Ready", "Offline", "Connecting", "Reconnecting", "Degraded"
    pub last_route: String,
    pub last_seen_at: String,
    pub paired_at: String,
    pub favorite: bool,
    pub paused: bool,
    pub battery_pct: Option<u8>,
    pub charging: Option<bool>,
    pub ping_ms: Option<f64>,
    pub grants: Vec<FeatureGrant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub op_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub direction: String, // "send", "receive"
    pub filename: String,
    pub relative_path: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub chunk_size: u64,
    pub blake3_hash: Option<String>,
    pub status: String, // "pending", "active", "paused", "completed", "failed", "cancelled"
    pub saved_path: Option<String>,
    pub error: Option<String>,
    pub speed_bps: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardMeta {
    pub op_id: String,
    pub origin_device_id: String,
    pub origin_name: String,
    pub sequence: u64,
    pub content_type: String, // "text/plain", "text/html", "image/png", "url"
    pub byte_size: usize,
    pub preview: String,
    pub sha256: String,
    pub expires_at: String,
    pub sensitive: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationRule {
    pub rule_id: String,
    pub name: String,
    pub description: String,
    pub trigger_type: String, // "device_connected", "device_disconnected", "file_received", "clipboard_updated", "battery_low", "call_incoming", "manual"
    pub trigger_peer_id: Option<String>, // None = any trusted device
    pub condition_json: Option<String>,  // e.g. {"threshold": 20}
    pub action_id: String,               // owner-defined named action ID only!
    pub action_params: HashMap<String, String>,
    pub requires_confirm: bool,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub run_count: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationLogEntry {
    pub id: i64,
    pub client_op_uuid: String,
    pub rule_id: Option<String>,
    pub action_id: String,
    pub peer_id: Option<String>,
    pub trigger_type: String,
    pub status: String, // "ok", "skipped", "denied", "failed"
    pub message: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub host_name: String,
    pub app_name_windows: String,
    pub app_name_mobile: String,
    pub os_name: String,
    pub cpu_model: String,
    pub cpu_usage_pct: f32,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub ram_usage_pct: f32,
    pub uptime_secs: u64,
    pub lan_ips: Vec<String>,
    pub primary_ip: String,
    pub port: u16,
    pub protocol_generation: u32,
    pub active_ws_clients: usize,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GamepadState {
    pub peer_id: String,
    pub left_x: f32,
    pub left_y: f32,
    pub right_x: f32,
    pub right_y: f32,
    pub lt: f32,
    pub rt: f32,
    pub buttons: Vec<String>,
    pub deadzone: f32,
    pub polling_hz: u32,
    pub updated_at: String,
}

/// Operation envelope — every feature message shares this structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationEnvelope {
    pub op_id: String,
    pub feature_id: String,
    pub feature_version: u32,
    pub peer_id: String,
    pub session_id: String,
    pub seq: u64,
    pub ttl_ms: u64,
    pub kind: String,
    pub payload: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}
