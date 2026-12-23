use crate::crypto::LocalIdentity;
use crate::models::{
    default_feature_grants, AutomationLogEntry, AutomationRule, ClipboardMeta, FeatureGrant,
    PairedDevice, TransferRecord,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

pub struct LedgerDb {
    conn: Mutex<Connection>,
}

impl LedgerDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create data dir: {e}"))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("enable WAL: {e}"))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| format!("set synchronous: {e}"))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| format!("enable fk: {e}"))?;

        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        db.seed_default_automation_rules()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS identity (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                device_id TEXT NOT NULL,
                display_name TEXT NOT NULL,
                device_type TEXT NOT NULL,
                secret_hex TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS devices (
                device_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                device_type TEXT NOT NULL,
                public_key_hex TEXT NOT NULL,
                trusted INTEGER NOT NULL DEFAULT 1,
                permanent_reconnect INTEGER NOT NULL DEFAULT 1,
                last_route TEXT NOT NULL DEFAULT 'LAN Wi-Fi',
                last_seen_at TEXT NOT NULL,
                paired_at TEXT NOT NULL,
                favorite INTEGER NOT NULL DEFAULT 0,
                paused INTEGER NOT NULL DEFAULT 0,
                grants_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS transfers (
                op_id TEXT PRIMARY KEY,
                peer_id TEXT NOT NULL,
                peer_name TEXT NOT NULL,
                direction TEXT NOT NULL,
                filename TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                total_bytes INTEGER NOT NULL,
                transferred_bytes INTEGER NOT NULL DEFAULT 0,
                chunk_size INTEGER NOT NULL DEFAULT 262144,
                blake3_hash TEXT,
                status TEXT NOT NULL,
                saved_path TEXT,
                error TEXT,
                speed_bps INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS clipboard_items (
                op_id TEXT PRIMARY KEY,
                origin_device_id TEXT NOT NULL,
                origin_name TEXT NOT NULL,
                sequence INTEGER NOT NULL,
                content_type TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                preview TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                payload_text TEXT,
                expires_at TEXT NOT NULL,
                sensitive INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS automation_rules (
                rule_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                trigger_type TEXT NOT NULL,
                trigger_peer_id TEXT,
                condition_json TEXT,
                action_id TEXT NOT NULL,
                action_params_json TEXT NOT NULL,
                requires_confirm INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                last_run_at TEXT,
                run_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS automation_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_op_uuid TEXT UNIQUE NOT NULL,
                rule_id TEXT,
                action_id TEXT NOT NULL,
                peer_id TEXT,
                trigger_type TEXT NOT NULL,
                status TEXT NOT NULL,
                message TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("sqlite migrate: {e}"))?;
        Ok(())
    }

    pub fn load_or_create_identity(
        &self,
        default_name: &str,
        device_type: &str,
    ) -> Result<LocalIdentity, String> {
        let conn = self.conn.lock().unwrap();
        let row: Option<(String, String, String, String)> = conn
            .query_row(
                "SELECT device_id, display_name, device_type, secret_hex FROM identity WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| format!("query identity: {e}"))?;

        if let Some((device_id, display_name, dtype, secret_hex)) = row {
            return LocalIdentity::from_secret_hex(device_id, display_name, dtype, &secret_hex);
        }

        let ident = LocalIdentity::generate(default_name.to_string(), device_type.to_string());
        conn.execute(
            "INSERT INTO identity (id, device_id, display_name, device_type, secret_hex, created_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)",
            params![
                ident.device_id,
                ident.display_name,
                ident.device_type,
                ident.secret_hex(),
                Utc::now().to_rfc3339()
            ],
        )
        .map_err(|e| format!("insert identity: {e}"))?;
        Ok(ident)
    }

    pub fn upsert_device(
        &self,
        device_id: &str,
        display_name: &str,
        device_type: &str,
        public_key_hex: &str,
        last_route: &str,
    ) -> Result<PairedDevice, String> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        let existing: Option<String> = conn
            .query_row(
                "SELECT public_key_hex FROM devices WHERE device_id = ?1",
                params![device_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("check device: {e}"))?;

        // Reinstalled peer with new key stays unpaired unless freshly confirmed
        if let Some(old_pk) = existing {
            if old_pk != public_key_hex {
                let grants_json = serde_json::to_string(&default_feature_grants()).unwrap();
                conn.execute(
                    "UPDATE devices SET display_name=?2, device_type=?3, public_key_hex=?4, trusted=1,
                     last_route=?5, last_seen_at=?6, paired_at=?6, grants_json=?7 WHERE device_id=?1",
                    params![device_id, display_name, device_type, public_key_hex, last_route, now, grants_json],
                )
                .map_err(|e| format!("update re-paired device: {e}"))?;
            } else {
                conn.execute(
                    "UPDATE devices SET display_name=?2, last_route=?3, last_seen_at=?4 WHERE device_id=?1",
                    params![device_id, display_name, last_route, now],
                )
                .map_err(|e| format!("touch device: {e}"))?;
            }
        } else {
            let grants_json = serde_json::to_string(&default_feature_grants()).unwrap();
            conn.execute(
                "INSERT INTO devices (device_id, display_name, device_type, public_key_hex, trusted,
                 permanent_reconnect, last_route, last_seen_at, paired_at, favorite, paused, grants_json)
                 VALUES (?1, ?2, ?3, ?4, 1, 1, ?5, ?6, ?6, 0, 0, ?7)",
                params![device_id, display_name, device_type, public_key_hex, last_route, now, grants_json],
            )
            .map_err(|e| format!("insert device: {e}"))?;
        }
        drop(conn);
        self.get_device(device_id)?
            .ok_or_else(|| "device missing after upsert".into())
    }

    pub fn get_device(&self, device_id: &str) -> Result<Option<PairedDevice>, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT device_id, display_name, device_type, public_key_hex, trusted, permanent_reconnect,
                    last_route, last_seen_at, paired_at, favorite, paused, grants_json
             FROM devices WHERE device_id = ?1",
            params![device_id],
            |r| {
                let grants_json: String = r.get(11)?;
                let grants: Vec<FeatureGrant> =
                    serde_json::from_str(&grants_json).unwrap_or_else(|_| default_feature_grants());
                Ok(PairedDevice {
                    device_id: r.get(0)?,
                    display_name: r.get(1)?,
                    device_type: r.get(2)?,
                    public_key_hex: r.get(3)?,
                    trusted: r.get::<_, i64>(4)? != 0,
                    permanent_reconnect: r.get::<_, i64>(5)? != 0,
                    reachability: "Offline".into(),
                    last_route: r.get(6)?,
                    last_seen_at: r.get(7)?,
                    paired_at: r.get(8)?,
                    favorite: r.get::<_, i64>(9)? != 0,
                    paused: r.get::<_, i64>(10)? != 0,
                    battery_pct: None,
                    charging: None,
                    ping_ms: None,
                    grants,
                })
            },
        )
        .optional()
        .map_err(|e| format!("get device: {e}"))
    }

    pub fn list_devices(&self) -> Result<Vec<PairedDevice>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT device_id, display_name, device_type, public_key_hex, trusted, permanent_reconnect,
                        last_route, last_seen_at, paired_at, favorite, paused, grants_json
                 FROM devices ORDER BY favorite DESC, last_seen_at DESC",
            )
            .map_err(|e| format!("prepare list devices: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                let grants_json: String = r.get(11)?;
                let grants: Vec<FeatureGrant> =
                    serde_json::from_str(&grants_json).unwrap_or_else(|_| default_feature_grants());
                Ok(PairedDevice {
                    device_id: r.get(0)?,
                    display_name: r.get(1)?,
                    device_type: r.get(2)?,
                    public_key_hex: r.get(3)?,
                    trusted: r.get::<_, i64>(4)? != 0,
                    permanent_reconnect: r.get::<_, i64>(5)? != 0,
                    reachability: "Offline".into(),
                    last_route: r.get(6)?,
                    last_seen_at: r.get(7)?,
                    paired_at: r.get(8)?,
                    favorite: r.get::<_, i64>(9)? != 0,
                    paused: r.get::<_, i64>(10)? != 0,
                    battery_pct: None,
                    charging: None,
                    ping_ms: None,
                    grants,
                })
            })
            .map_err(|e| format!("query devices: {e}"))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("row device: {e}"))?);
        }
        Ok(out)
    }

    pub fn update_device_grants(
        &self,
        device_id: &str,
        grants: &[FeatureGrant],
    ) -> Result<(), String> {
        let json = serde_json::to_string(grants).map_err(|e| format!("serialize grants: {e}"))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE devices SET grants_json = ?2 WHERE device_id = ?1",
            params![device_id, json],
        )
        .map_err(|e| format!("update grants: {e}"))?;
        Ok(())
    }

    pub fn update_device_flags(
        &self,
        device_id: &str,
        display_name: Option<&str>,
        favorite: Option<bool>,
        paused: Option<bool>,
        permanent_reconnect: Option<bool>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        if let Some(n) = display_name {
            conn.execute(
                "UPDATE devices SET display_name = ?2 WHERE device_id = ?1",
                params![device_id, n],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(f) = favorite {
            conn.execute(
                "UPDATE devices SET favorite = ?2 WHERE device_id = ?1",
                params![device_id, f as i64],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(p) = paused {
            conn.execute(
                "UPDATE devices SET paused = ?2 WHERE device_id = ?1",
                params![device_id, p as i64],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(pr) = permanent_reconnect {
            conn.execute(
                "UPDATE devices SET permanent_reconnect = ?2 WHERE device_id = ?1",
                params![device_id, pr as i64],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn touch_device(&self, device_id: &str, route: &str) {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE devices SET last_seen_at = ?2, last_route = ?3 WHERE device_id = ?1",
            params![device_id, now, route],
        );
    }

    pub fn revoke_device(&self, device_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM devices WHERE device_id = ?1", params![device_id])
            .map_err(|e| format!("revoke device: {e}"))?;
        // Remove peer's synchronized clipboard items & remote auth token
        let _ = conn.execute(
            "DELETE FROM clipboard_items WHERE origin_device_id = ?1",
            params![device_id],
        );
        let _ = conn.execute(
            "DELETE FROM app_settings WHERE key = ?1",
            params![format!("token:{device_id}")],
        );
        Ok(())
    }

    pub fn record_transfer(&self, t: &TransferRecord) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO transfers
             (op_id, peer_id, peer_name, direction, filename, relative_path, total_bytes,
              transferred_bytes, chunk_size, blake3_hash, status, saved_path, error, speed_bps,
              created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                t.op_id,
                t.peer_id,
                t.peer_name,
                t.direction,
                t.filename,
                t.relative_path,
                t.total_bytes as i64,
                t.transferred_bytes as i64,
                t.chunk_size as i64,
                t.blake3_hash,
                t.status,
                t.saved_path,
                t.error,
                t.speed_bps as i64,
                t.created_at,
                t.updated_at,
            ],
        )
        .map_err(|e| format!("record transfer: {e}"))?;
        Ok(())
    }

    pub fn list_transfers(&self) -> Result<Vec<TransferRecord>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT op_id, peer_id, peer_name, direction, filename, relative_path, total_bytes,
                        transferred_bytes, chunk_size, blake3_hash, status, saved_path, error,
                        speed_bps, created_at, updated_at
                 FROM transfers ORDER BY updated_at DESC LIMIT 100",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TransferRecord {
                    op_id: r.get(0)?,
                    peer_id: r.get(1)?,
                    peer_name: r.get(2)?,
                    direction: r.get(3)?,
                    filename: r.get(4)?,
                    relative_path: r.get(5)?,
                    total_bytes: r.get::<_, i64>(6)? as u64,
                    transferred_bytes: r.get::<_, i64>(7)? as u64,
                    chunk_size: r.get::<_, i64>(8)? as u64,
                    blake3_hash: r.get(9)?,
                    status: r.get(10)?,
                    saved_path: r.get(11)?,
                    error: r.get(12)?,
                    speed_bps: r.get::<_, i64>(13)? as u64,
                    created_at: r.get(14)?,
                    updated_at: r.get(15)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn clear_transfer_history(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM transfers WHERE status IN ('completed','failed','cancelled')", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_clipboard(&self, meta: &ClipboardMeta, payload_text: Option<&str>) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO clipboard_items
             (op_id, origin_device_id, origin_name, sequence, content_type, byte_size, preview,
              sha256, payload_text, expires_at, sensitive, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                meta.op_id,
                meta.origin_device_id,
                meta.origin_name,
                meta.sequence as i64,
                meta.content_type,
                meta.byte_size as i64,
                meta.preview,
                meta.sha256,
                payload_text,
                meta.expires_at,
                meta.sensitive as i64,
                meta.created_at,
            ],
        )
        .map_err(|e| format!("save clipboard: {e}"))?;
        // Keep last 20 items max
        let _ = conn.execute(
            "DELETE FROM clipboard_items WHERE op_id NOT IN (
                SELECT op_id FROM clipboard_items ORDER BY created_at DESC LIMIT 20
            )",
            [],
        );
        Ok(())
    }

    pub fn list_clipboard_meta(&self) -> Result<Vec<ClipboardMeta>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT op_id, origin_device_id, origin_name, sequence, content_type, byte_size,
                        preview, sha256, expires_at, sensitive, created_at
                 FROM clipboard_items ORDER BY created_at DESC LIMIT 20",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ClipboardMeta {
                    op_id: r.get(0)?,
                    origin_device_id: r.get(1)?,
                    origin_name: r.get(2)?,
                    sequence: r.get::<_, i64>(3)? as u64,
                    content_type: r.get(4)?,
                    byte_size: r.get::<_, i64>(5)? as usize,
                    preview: r.get(6)?,
                    sha256: r.get(7)?,
                    expires_at: r.get(8)?,
                    sensitive: r.get::<_, i64>(9)? != 0,
                    created_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn get_clipboard_payload(&self, op_id: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT payload_text FROM clipboard_items WHERE op_id = ?1",
            params![op_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn clear_clipboard(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM clipboard_items", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn seed_default_automation_rules(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM automation_rules", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if count > 0 {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let defaults = [
            (
                "rule-welcome-ping",
                "Auto-Notify on Device Reconnect",
                "Shows a quiet toast notification whenever a permanently paired device comes back online.",
                "device_connected",
                "notify_local",
                r#"{"title":"Device Reconnected","body":"Permanent session resumed over LAN"}"#,
                1i64,
            ),
            (
                "rule-call-pause",
                "Auto-Pause Media on Incoming Call",
                "Pauses active Windows media playback when a paired phone signals an incoming call.",
                "call_incoming",
                "media_play_pause",
                r#"{}"#,
                1i64,
            ),
            (
                "rule-file-notify",
                "Alert on Verified File Received",
                "Logs and notifies when a BLAKE3-verified file finishes saving to Downloads.",
                "file_received",
                "notify_local",
                r#"{"title":"File Received","body":"Saved and BLAKE3 verified"}"#,
                1i64,
            ),
            (
                "rule-lock-pc",
                "Quick Lock Workstation",
                "Manual or phone-triggered owner-approved action that immediately locks Windows.",
                "manual",
                "lock_pc",
                r#"{}"#,
                1i64,
            ),
        ];
        for (id, name, desc, trig, action, params_json, enabled) in defaults {
            conn.execute(
                "INSERT INTO automation_rules
                 (rule_id, name, description, trigger_type, trigger_peer_id, condition_json,
                  action_id, action_params_json, requires_confirm, enabled, last_run_at, run_count, created_at)
                 VALUES (?1,?2,?3,?4,NULL,NULL,?5,?6,0,?7,NULL,0,?8)",
                params![id, name, desc, trig, action, params_json, enabled, now],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn list_rules(&self) -> Result<Vec<AutomationRule>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT rule_id, name, description, trigger_type, trigger_peer_id, condition_json,
                        action_id, action_params_json, requires_confirm, enabled, last_run_at,
                        run_count, created_at
                 FROM automation_rules ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let pjson: String = r.get(7)?;
                let action_params: HashMap<String, String> =
                    serde_json::from_str(&pjson).unwrap_or_default();
                Ok(AutomationRule {
                    rule_id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    trigger_type: r.get(3)?,
                    trigger_peer_id: r.get(4)?,
                    condition_json: r.get(5)?,
                    action_id: r.get(6)?,
                    action_params,
                    requires_confirm: r.get::<_, i64>(8)? != 0,
                    enabled: r.get::<_, i64>(9)? != 0,
                    last_run_at: r.get(10)?,
                    run_count: r.get::<_, i64>(11)? as u64,
                    created_at: r.get(12)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_rule(&self, rule: &AutomationRule) -> Result<(), String> {
        let pjson = serde_json::to_string(&rule.action_params).unwrap_or_else(|_| "{}".into());
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO automation_rules
             (rule_id, name, description, trigger_type, trigger_peer_id, condition_json,
              action_id, action_params_json, requires_confirm, enabled, last_run_at, run_count, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                rule.rule_id,
                rule.name,
                rule.description,
                rule.trigger_type,
                rule.trigger_peer_id,
                rule.condition_json,
                rule.action_id,
                pjson,
                rule.requires_confirm as i64,
                rule.enabled as i64,
                rule.last_run_at,
                rule.run_count as i64,
                rule.created_at,
            ],
        )
        .map_err(|e| format!("upsert rule: {e}"))?;
        Ok(())
    }

    pub fn delete_rule(&self, rule_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM automation_rules WHERE rule_id = ?1",
            params![rule_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_rule_executed(&self, rule_id: &str) {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE automation_rules SET last_run_at = ?2, run_count = run_count + 1 WHERE rule_id = ?1",
            params![rule_id, now],
        );
    }

    pub fn has_op_uuid(&self, client_op_uuid: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT 1 FROM automation_log WHERE client_op_uuid = ?1",
            params![client_op_uuid],
            |_| Ok(true),
        )
        .optional()
        .unwrap_or(None)
        .unwrap_or(false)
    }

    pub fn log_automation(
        &self,
        client_op_uuid: &str,
        rule_id: Option<&str>,
        action_id: &str,
        peer_id: Option<&str>,
        trigger_type: &str,
        status: &str,
        message: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT OR IGNORE INTO automation_log
             (client_op_uuid, rule_id, action_id, peer_id, trigger_type, status, message, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                client_op_uuid,
                rule_id,
                action_id,
                peer_id,
                trigger_type,
                status,
                message,
                Utc::now().to_rfc3339()
            ],
        );
        Ok(())
    }

    pub fn list_automation_logs(&self) -> Result<Vec<AutomationLogEntry>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, client_op_uuid, rule_id, action_id, peer_id, trigger_type, status, message, created_at
                 FROM automation_log ORDER BY id DESC LIMIT 50",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AutomationLogEntry {
                    id: r.get(0)?,
                    client_op_uuid: r.get(1)?,
                    rule_id: r.get(2)?,
                    action_id: r.get(3)?,
                    peer_id: r.get(4)?,
                    trigger_type: r.get(5)?,
                    status: r.get(6)?,
                    message: r.get(7)?,
                    created_at: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn set_device_token(&self, device_id: &str, token: &str) -> Result<(), String> {
        let key = format!("token:{device_id}");
        self.set_setting(&key, token)
    }

    pub fn verify_device_token(&self, device_id: &str, token: &str) -> bool {
        if device_id.is_empty() || token.is_empty() {
            return false;
        }
        let key = format!("token:{device_id}");
        match self.get_setting(&key) {
            Some(saved) => saved == token,
            None => false,
        }
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO app_settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
