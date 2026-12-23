# REFERENCE-NOTES (`O-Connect-orgin` / `O-Konnect-S`)

> **Clean-room status:** All product code, protocol schemas, keys, and UI assets in `o-connect/` are original. Reference trees (`kdeconnect-kde-master/`, `GlideX/`) were read for behavioral lessons only. No GPL-2.0/3.0 source code, vendor binaries, `adb.exe`, `imobiledevice.dll`, `usbmuxd.dll`, or `libssl-1_1.dll` are bundled or executed.

## 1. Inputs Inspected in Workspace

| Input | Status | Notes |
|---|---|---|
| `APPLICATION NAME.txt` | Read | Windows: **`O-Connect-orgin`**, Mobile: **`O-Konnect-S`**. |
| `Tandem Master Build Prompt (Hybrid Cross-Device App).pdf` | Read (13 pages) | Primary merged specification (`[O]`, `[A]`, `[I]`, `[G]`, `[R]`). |
| `Tandem-build-prompt.md` / `Tandem-build-prompt-v2.md` | Read | Baseline & v2 requirements (`C01`–`C03`, `S01`–`S03`, `P01`–`P03`, `D01`–`D04`, `U01`–`U03`, `K01`–`K06`, `G01`–`G11`). |
| `Experience-audit.md` | Read | Highlights per-feature/direction readiness and top-level keyboard/recovery rules. |
| `Implementation-suggestions.md` | Read | Process isolation, strict defaults, independent feature versioning, clean-room repo layout. |
| `gemini-sug.md` | Read | QUIC/binary framing, PAKE/SAS clock-skew-free pairing, BLAKE3, lazy clipboard, SQLite WAL ledger, Windows keepalives, automation/diagnostics. |
| `Galleon-Con.fig` | Parsed (`canvas.fig` Zstd kiwi + `thumbnail.png` + `meta.json`) | 8 screens (4 Windows + 4 Android), fonts: `Alata`, `Instrument Sans`, `Red Hat Mono`, `Material Symbols Outlined`, blue-slate light palette. |
| `kdeconnect-kde-master/` | Read (core/lan, pairing, filetransfer, clipboard, remotekeyboard, runcommand, virtualmonitor) | Behavioral reference only. |
| `GlideX/` & `GlideX-analysis/` | Read (`README.md`, `imports.csv`, `exports.csv`, `references.csv`, `GlideXServiceInstaller.csv`) | Behavioral reference only. No vendor binaries launched. |
| `plugins.csv`, `review-notes.csv` | Read | 30 plugin metadata entries (3 default-off); 34 upstream TODO/FIXME notes. |

## 2. Installed Toolchains

- **Rust:** `rustc 1.100.1`, `cargo 1.100.1`
- **Node.js / npm:** Installed
- **Python:** `3.13` (with `zstandard`)
- **Java / .NET / Git:** JDK 21, `dotnet`, `git`
- **Not installed:** `flutter`, `dart`, `gradle`, `cmake`

## 3. Architectural Lessons Extracted

| Area | Lesson Adopted | Trap Avoided |
|---|---|---|
| Architecture | Stable device identity across routes; per-feature capability negotiation | Share-specific logic inside link layer |
| Pairing (`C01`) | Ed25519 identity + single-use 2-min monotonic-TTL invitation + dual-screen 6-digit SAS confirmation | Auto-completing pairing without human code check; 30-min wall-clock tolerance |
| Transport (`C02`, `G02`) | Persistent authenticated connection; event-driven reconnect (`1,2,4,8,16,30s` jitter); adaptive heartbeats | Single global protocol version; POSIX-only keepalives on Windows; per-file TLS sockets |
| File Transfer (`S01`, `G04`) | Chunked transfer, BLAKE3 per-chunk & whole-file digest, temp staging, atomic rename, hard reject > declared size | Optional hash check; keeping extra bytes; losing retry context on LAN failure |
| Clipboard (`S03`, `G03`) | Metadata-first lazy sync (`origin`, `seq`, `ttl`, preview, hash); echo suppression; no reconnect replay | Pushing clipboard on every reconnect; sending raw strings with no expiry |
| Automation (`P03`, `G10`) | Owner-defined named actions with `client_op_uuid` idempotency keys & execution ledger | Executing arbitrary remote shell strings; running unknown keys |
| Keyboard & Input (`K01`–`K06`, `U01`) | Separate Text vs Key mode; focus/session generation; auto key-up on disconnect/lock; never log keystrokes | Layout-blind key forwarding; silent retry of uncertain Enter/shortcuts |
| Virtual Monitor & Drivers (`D02`, `G05`) | Honest status + rollback + recovery; separate signed package when needed | Treating a remote window or driver file presence as proof of a real extended display |

## 4. Key Risks & Mitigations

1. **Driver Signing (High):** Real Windows extended monitor (`IddCx`), virtual camera, and system-level Xbox `XInput` emulation (`ViGEmBus`) require separately signed driver packages. *Mitigation:* Keep core in user space; mark driver-dependent features clearly as `Limited`/`Unavailable` with plain-language setup guidance.
2. **Android Background Limits (High):** Modern Android restricts background clipboard reads, Doze networking, and foreground services. *Mitigation:* Provide explicit foreground actions (`Send clipboard`), typed foreground service architecture, and PWA + native companion path.
3. **Licensing & Clean-Room Boundary (Medium):** `kdeconnect-kde-master` is GPL-2.0/3.0; `GlideX/` contains proprietary binaries and EOL OpenSSL 1.1. *Mitigation:* Zero reuse; build inside standalone `o-connect/`.
4. **Windows Privilege Boundaries (Medium):** Everyday agent runs per-user with no kernel component and no `adb.exe`. Only explicitly approved owner-defined actions execute locally.
