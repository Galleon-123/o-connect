# O-Connect (`O-Connect-orgin` ↔ `O-Konnect-S`)

Original, clean-room, local-first cross-device hub, remote control, verified file bridge, and automation tool for **Windows (`O-Connect-orgin`)** and **Android (`O-Konnect-S`)**.

## Features
- **Permanent Pairing (`Ed25519` + 6-digit SAS):** Register two devices once with a single-use 2-minute monotonic-TTL PIN/QR invitation and clock-skew-proof SAS verification. Trust persists in a local **SQLite WAL** ledger.
- **Dual Connection Mode (`O-Konnect-S` native Android):**
  - **Offline / Same Network:** Works with zero internet via UDP LAN beacon discovery (`45821`), Wi-Fi/hotspot, USB wired (`127.0.0.1:45820`), and paired Bluetooth listing.
  - **Online / Different Network:** Connects to your PC-as-a-server URL gated by a per-device registered auth token (`/api/remote/auth-check`).
- **Real-Time Telemetry (Zero Fake Data):** Live CPU/RAM/OS stats, Wi-Fi band/signal/speed, active network type, local IP, battery %/charging, RTT ping (ms), and paired Bluetooth devices.
- **Live Screen Mirror:** PC `getDisplayMedia()` broadcasts live scaled frames over WebSocket straight into the native Android `ImageView` receiver (auto-opens on receive). *(Genuine extended desktop requires a separately signed Windows `IddCx` driver.)*
- **BLAKE3 File Transfer:** Atomic `.part` staging, per-file BLAKE3 verification, and directory-traversal protection.
- **Metadata-First Clipboard:** Syncs preview & hash first, fetches full payload on demand, Unicode-safe UTF-16LE Windows clipboard write, sensitive-item skip, and native Android `ClipboardManager`.
- **Built-in Automation Studio:** Owner-defined, allowlisted named actions only (zero arbitrary remote shell execution) with `client_op_uuid` idempotency keys.
- **Design System:** Tokens decoded directly from `Galleon-Con.fig`.

## Repository Layout
```text
o-connect/
  core-rs/             Shared Rust core (Axum + WebSocket + SQLite WAL + BLAKE3 + Ed25519 + UDP 45821)
  web-ui/              Windows desktop UI (O-Connect-orgin)
  android-ok/          100% native Android receiver app (O-Konnect-S, pure Android SDK, zero WebView)
  Start-O-Connect.ps1  One-click Windows launcher
  REFERENCE-NOTES.md   Clean-room reference notes
  CAPABILITY-MATRIX.md Feature status matrix
```

## Quick Start

### Windows (`O-Connect-orgin`)
```powershell
cd core-rs
cargo build
cd ..
.\Start-O-Connect.ps1
```
Opens `http://127.0.0.1:45820` (LAN URL shown in console).

### Android (`O-Konnect-S`)
Open `android-ok/` in Android Studio or build with JDK 21 + Gradle 8.11+:
```powershell
$env:JAVA_HOME = "C:\Program Files\Microsoft\jdk-21.0.13.103-hotspot"
cd android-ok
gradle assembleDebug
adb install -r app\build\outputs\apk\debug\app-debug.apk
```

## Clean-Room & Privacy
- No GPL-2.0/3.0 code or proprietary vendor binaries are included in this repository.
- Local Ed25519 keys, SQLite databases, auth tokens, and received files under `data/` are excluded via `.gitignore`.
- See [CAPABILITY-MATRIX.md](CAPABILITY-MATRIX.md) for current platform limits (`IddCx`, `ViGEmBus`, virtual camera).
