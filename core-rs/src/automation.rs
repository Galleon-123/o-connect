use crate::db::LedgerDb;
use crate::system;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct NamedActionSpec {
    pub action_id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub risk: &'static str, // "low", "medium", "high"
}

/// Strictly allowlisted owner-defined named actions.
/// Arbitrary remote command text / shell strings are NEVER accepted (P03, G10).
pub fn list_named_actions() -> Vec<NamedActionSpec> {
    vec![
        NamedActionSpec {
            action_id: "notify_local",
            label: "Show Local Alert / Toast",
            description: "Broadcasts an in-app notification banner on connected clients.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "ring_device",
            label: "Ring Device",
            description: "Plays a visual & audible find-device alert with local stop control.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "media_play_pause",
            label: "Play / Pause Media",
            description: "Toggles media playback via OS media keys.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "media_next",
            label: "Next Track",
            description: "Skips to the next media track.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "media_prev",
            label: "Previous Track",
            description: "Returns to the previous media track.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "vol_mute",
            label: "Mute / Unmute Volume",
            description: "Toggles system audio mute.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "open_downloads",
            label: "Open Received Files Folder",
            description: "Opens the local O-Connect received files folder in Explorer.",
            risk: "low",
        },
        NamedActionSpec {
            action_id: "open_task_manager",
            label: "Open Task Manager",
            description: "Launches Windows Task Manager.",
            risk: "medium",
        },
        NamedActionSpec {
            action_id: "lock_pc",
            label: "Lock Workstation",
            description: "Immediately locks the Windows desktop session.",
            risk: "medium",
        },
    ]
}

pub fn is_valid_action(action_id: &str) -> bool {
    list_named_actions().iter().any(|a| a.action_id == action_id)
}

pub struct ExecutionOutcome {
    pub status: &'static str,
    pub message: String,
    pub broadcast_event: Option<serde_json::Value>,
}

/// Execute an allowlisted named action with strict idempotency checking (`client_op_uuid`).
pub fn execute_action(
    db: &LedgerDb,
    downloads_dir: &Path,
    client_op_uuid: &str,
    rule_id: Option<&str>,
    action_id: &str,
    params: &HashMap<String, String>,
    peer_id: Option<&str>,
    trigger_type: &str,
) -> ExecutionOutcome {
    // Reject duplicate client_op_uuid so reconnects never replay actions or messages
    if db.has_op_uuid(client_op_uuid) {
        return ExecutionOutcome {
            status: "skipped",
            message: format!("Duplicate operation {client_op_uuid} ignored (idempotent)"),
            broadcast_event: None,
        };
    }

    if !is_valid_action(action_id) {
        let msg = format!("Rejected unknown action_id '{action_id}' (allowlist enforced)");
        let _ = db.log_automation(client_op_uuid, rule_id, action_id, peer_id, trigger_type, "denied", &msg);
        return ExecutionOutcome {
            status: "denied",
            message: msg,
            broadcast_event: None,
        };
    }

    let (status, message, bcast) = match action_id {
        "notify_local" => {
            let title = params
                .get("title")
                .cloned()
                .unwrap_or_else(|| "O-Connect Automation".into());
            let body = params
                .get("body")
                .cloned()
                .unwrap_or_else(|| "Automation rule executed".into());
            let ev = serde_json::json!({
                "type": "notification",
                "title": title,
                "body": body,
                "peer_id": peer_id,
                "trigger": trigger_type,
            });
            ("ok", format!("{title}: {body}"), Some(ev))
        }
        "ring_device" => {
            let ev = serde_json::json!({
                "type": "ring",
                "peer_id": peer_id,
                "message": params.get("message").cloned().unwrap_or_else(|| "Find device alert".into()),
            });
            ("ok", "Ring alert dispatched with local stop control".into(), Some(ev))
        }
        "media_play_pause" => match system::send_media_key("play_pause") {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "media_next" => match system::send_media_key("next") {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "media_prev" => match system::send_media_key("prev") {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "vol_mute" => match system::send_media_key("mute") {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "open_downloads" => match system::open_folder(downloads_dir) {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "open_task_manager" => match system::open_task_manager() {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        "lock_pc" => match system::lock_workstation() {
            Ok(m) => ("ok", m, None),
            Err(e) => ("failed", e, None),
        },
        _ => ("denied", "Not in allowlist".into(), None),
    };

    let _ = db.log_automation(
        client_op_uuid,
        rule_id,
        action_id,
        peer_id,
        trigger_type,
        status,
        &message,
    );
    if let Some(rid) = rule_id {
        db.mark_rule_executed(rid);
    }

    ExecutionOutcome {
        status,
        message,
        broadcast_event: bcast,
    }
}

/// Evaluate all enabled rules matching a trigger type and execute them.
pub fn fire_trigger(
    db: &LedgerDb,
    downloads_dir: &Path,
    trigger_type: &str,
    peer_id: Option<&str>,
    context: &HashMap<String, String>,
) -> Vec<serde_json::Value> {
    let mut events = Vec::new();
    let Ok(rules) = db.list_rules() else {
        return events;
    };
    for rule in rules {
        if !rule.enabled || rule.trigger_type != trigger_type {
            continue;
        }
        if let Some(ref target_peer) = rule.trigger_peer_id {
            if Some(target_peer.as_str()) != peer_id {
                continue;
            }
        }
        let mut params = rule.action_params.clone();
        for (k, v) in context {
            params.entry(k.clone()).or_insert_with(|| v.clone());
        }
        let op_uuid = uuid::Uuid::new_v4().to_string();
        let outcome = execute_action(
            db,
            downloads_dir,
            &op_uuid,
            Some(&rule.rule_id),
            &rule.action_id,
            &params,
            peer_id,
            trigger_type,
        );
        if let Some(ev) = outcome.broadcast_event {
            events.push(ev);
        }
        events.push(serde_json::json!({
            "type": "automation_executed",
            "rule_id": rule.rule_id,
            "rule_name": rule.name,
            "action_id": rule.action_id,
            "status": outcome.status,
            "message": outcome.message,
        }));
    }
    events
}
