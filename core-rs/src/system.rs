use crate::models::{TelemetrySnapshot, CORE_PROTOCOL_GENERATION};
use chrono::Utc;
use std::path::{Component, Path, PathBuf};
use sysinfo::System;

pub const APP_NAME_WINDOWS: &str = "O-Connect-orgin";
pub const APP_NAME_MOBILE: &str = "O-Konnect-S";

pub fn collect_telemetry(port: u16, active_ws_clients: usize) -> TelemetrySnapshot {
    let mut sys = System::new_all();
    sys.refresh_cpu_usage();
    sys.refresh_memory();

    let cpu_usage = sys.global_cpu_usage();
    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "CPU".into());

    let total_mem = sys.total_memory() as f64;
    let used_mem = sys.used_memory() as f64;
    let ram_total_gb = (total_mem / 1_073_741_824.0 * 10.0).round() / 10.0;
    let ram_used_gb = (used_mem / 1_073_741_824.0 * 10.0).round() / 10.0;
    let ram_pct = if total_mem > 0.0 {
        ((used_mem / total_mem) * 100.0) as f32
    } else {
        0.0
    };

    let host_name = System::host_name().unwrap_or_else(|| "Studio-PC".into());
    let os_name = System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into());
    let lan_ips = list_lan_ips();
    let primary_ip = lan_ips
        .first()
        .cloned()
        .unwrap_or_else(|| "127.0.0.1".into());

    TelemetrySnapshot {
        host_name,
        app_name_windows: APP_NAME_WINDOWS.into(),
        app_name_mobile: APP_NAME_MOBILE.into(),
        os_name,
        cpu_model,
        cpu_usage_pct: (cpu_usage * 10.0).round() / 10.0,
        ram_used_gb,
        ram_total_gb,
        ram_usage_pct: (ram_pct * 10.0).round() / 10.0,
        uptime_secs: System::uptime(),
        lan_ips,
        primary_ip,
        port,
        protocol_generation: CORE_PROTOCOL_GENERATION,
        active_ws_clients,
        timestamp: Utc::now().to_rfc3339(),
    }
}

pub fn list_lan_ips() -> Vec<String> {
    let mut ips = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            if ip.is_ipv4() && !ip.is_loopback() {
                let s = ip.to_string();
                if !s.starts_with("169.254.") && !ips.contains(&s) {
                    ips.push(s);
                }
            }
        }
    }
    if ips.is_empty() {
        ips.push("127.0.0.1".into());
    }
    ips
}

/// Sanitize a relative filename/path to strictly prevent directory traversal (`..`, absolute paths, drive letters).
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        return Err("Absolute paths are rejected".into());
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') || s.contains('\0') {
                    return Err("Unsafe characters in filename".into());
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Directory traversal detected and rejected".into());
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("Empty filename".into());
    }
    Ok(clean)
}

/// Pick a unique non-colliding file path inside `base_dir`.
pub fn unique_dest_path(base_dir: &Path, rel: &Path) -> PathBuf {
    let target = base_dir.join(rel);
    if !target.exists() {
        return target;
    }
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let ext = target
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let parent = target.parent().unwrap_or(base_dir);
    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    target
}

#[cfg(target_os = "windows")]
pub fn lock_workstation() -> Result<String, String> {
    let status = std::process::Command::new("rundll32.exe")
        .args(["user32.dll,LockWorkStation"])
        .spawn()
        .map_err(|e| format!("lock failed: {e}"))?;
    let _ = status;
    Ok("Workstation lock requested".into())
}

#[cfg(not(target_os = "windows"))]
pub fn lock_workstation() -> Result<String, String> {
    Err("Lock workstation is only supported on Windows hosts".into())
}

#[cfg(target_os = "windows")]
pub fn open_folder(path: &Path) -> Result<String, String> {
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map_err(|e| format!("open folder failed: {e}"))?;
    Ok(format!("Opened {}", path.display()))
}

#[cfg(not(target_os = "windows"))]
pub fn open_folder(path: &Path) -> Result<String, String> {
    Ok(format!("Folder path: {}", path.display()))
}

#[cfg(target_os = "windows")]
pub fn open_task_manager() -> Result<String, String> {
    std::process::Command::new("taskmgr.exe")
        .spawn()
        .map_err(|e| format!("task manager failed: {e}"))?;
    Ok("Opened Task Manager".into())
}

#[cfg(not(target_os = "windows"))]
pub fn open_task_manager() -> Result<String, String> {
    Err("Task Manager is Windows-only".into())
}

#[cfg(target_os = "windows")]
pub fn read_os_clipboard() -> Result<String, String> {
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
        .output()
        .map_err(|e| format!("read clipboard failed: {e}"))?;
    if !out.status.success() {
        return Err("Clipboard read failed".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(not(target_os = "windows"))]
pub fn read_os_clipboard() -> Result<String, String> {
    Ok(String::new())
}

#[cfg(target_os = "windows")]
pub fn write_os_clipboard(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::Stdio;
    // Write UTF-16LE with BOM so clip.exe preserves Unicode (Tamil, Hindi, Arabic, emoji) cleanly!
    let mut child = std::process::Command::new("clip.exe")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("clip.exe failed: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let mut bytes = Vec::with_capacity(2 + text.len() * 2);
        bytes.extend_from_slice(&[0xFF, 0xFE]); // UTF-16LE BOM
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        stdin
            .write_all(&bytes)
            .map_err(|e| format!("clip write failed: {e}"))?;
    }
    let status = child.wait().map_err(|e| format!("clip wait failed: {e}"))?;
    if !status.success() {
        return Err("clip.exe exited with error".into());
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn write_os_clipboard(_text: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn send_media_key(action: &str) -> Result<String, String> {
    let vk = match action {
        "play_pause" => 179, // VK_MEDIA_PLAY_PAUSE
        "next" => 176,       // VK_MEDIA_NEXT_TRACK
        "prev" => 177,       // VK_MEDIA_PREV_TRACK
        "vol_up" => 175,     // VK_VOLUME_UP
        "vol_down" => 174,   // VK_VOLUME_DOWN
        "mute" => 173,       // VK_VOLUME_MUTE
        _ => return Err("Unknown media action".into()),
    };
    let ps = format!(
        "$w = New-Object -ComObject WScript.Shell; $w.SendKeys([char]{vk})"
    );
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .spawn()
        .map_err(|e| format!("media key failed: {e}"))?;
    Ok(format!("Sent media action: {action}"))
}

#[cfg(not(target_os = "windows"))]
pub fn send_media_key(action: &str) -> Result<String, String> {
    Ok(format!("Media action queued: {action}"))
}

#[cfg(target_os = "windows")]
pub fn capture_screen_jpeg(_max_width: u32, _quality: u8) -> Result<Vec<u8>, String> {
    Err("PowerShell screen capture is blocked by Windows AMSI. Use the in-app Screen Mirror button (native browser getDisplayMedia) or a compiled DXGI capture helper.".into())
}

#[cfg(not(target_os = "windows"))]
pub fn capture_screen_jpeg(_max_width: u32, _quality: u8) -> Result<Vec<u8>, String> {
    Err("Screen capture is only supported on Windows hosts".into())
}

#[cfg(target_os = "windows")]
pub fn type_text_windows(text: &str) -> Result<String, String> {
    // Only send explicit user-requested typing; never log typed text!
    let escaped = text
        .replace('{', "{{}")
        .replace('}', "{}}")
        .replace('+', "{+}")
        .replace('^', "{^}")
        .replace('%', "{%}")
        .replace('~', "{~}")
        .replace('(', "{(}")
        .replace(')', "{)}");
    let ps = format!(
        "$w = New-Object -ComObject WScript.Shell; $w.SendKeys('{}')",
        escaped.replace('\'', "''")
    );
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .spawn()
        .map_err(|e| format!("typing helper failed: {e}"))?;
    Ok("Accepted by input helper".into())
}

#[cfg(not(target_os = "windows"))]
pub fn type_text_windows(_text: &str) -> Result<String, String> {
    Err("Windows typing helper unavailable on this OS".into())
}
