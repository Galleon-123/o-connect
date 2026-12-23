# CAPABILITY-MATRIX (`O-Connect-orgin` ↔ `O-Konnect-S`)

Status legend:
- **Verified**: Implemented and verified by automated loopback/API test on this build.
- **Limited**: Implemented with platform/environment constraint (reason and fallback listed).
- **Unavailable**: Requires separate signed kernel/UMDF driver or native mobile API not present in this hybrid build.
- **Untested**: Not yet tested on physical multi-device hardware.

| Req ID | Feature | Direction | Status | Notes / Fallback |
|---|---|---|---|---|
| **C01** | Local discovery, QR & 6-digit PIN pairing, Ed25519 identity | Both | **Verified (local)** | Single-use 2-min monotonic TTL, SAS code confirmation, persistent Ed25519 key in SQLite WAL. Physical LAN mDNS test pending. |
| **C01-P** | Permanent connection once registered | Both | **Verified (local)** | Paired devices persist across restarts in SQLite WAL; never re-pair unless forgotten/revoked. |
| **C02** | Auto-reconnect & heartbeat (`1,2,4,8,16,30s` jitter) | Both | **Verified (local)** | Instant wake/network-change probe in UI + server 5s heartbeat pings; state machine (`Offline`/`Discovering`/`Connecting`/`Verifying`/`Ready`/`Degraded`/`Reconnecting`). |
| **C03** | Away-from-home encrypted relay | Both | **Unavailable** | Local-first build (no cloud account or relay server bundled). Preserves 100% LAN functionality. |
| **G01** | Per-feature/direction readiness & Link/Perf Inspector | Both | **Verified (local)** | Shows live RTT ping ms, jitter, active interface, OS CPU/RAM telemetry, and per-feature grants. |
| **G02** | Operation recovery & route-change protection | Both | **Verified (local)** | Persistent `op_id` ledger in SQLite WAL with chunk resume bitmaps. |
| **S01** | File & folder send/receive with BLAKE3 verification | Both | **Verified (local)** | Atomic `.part` staging, per-chunk & full BLAKE3 digest, hard reject > declared size, path-traversal guard, Ask/Auto-receive, separate Clear History vs Delete Files. |
| **G04** | Multi-recipient transfer tracking | Both | **Limited** | UI & ledger track each recipient independently; physical multi-peer stress test pending. |
| **S02** | Browse & manage user-selected folders | Both | **Limited** | Read-only shared folder browsing over paired session; write/delete gated behind separate grant. |
| **S03** | Metadata-first universal clipboard (no reconnect replay) | Both | **Verified (local)** | Origin, sequence, expiry, echo suppression, lazy payload fetch, Windows clipboard read/write bridge. Passive Android background read requires foreground tap/share sheet. |
| **G03** | Clipboard limits, history ring (off by default) | Both | **Verified (local)** | Configurable size threshold, optional 15-min history ring (default off), manual Send/Receive actions. |
| **P01** | Battery, CPU/RAM telemetry, Ping, Ring device, Lock PC | Both | **Verified (local)** | Live `sysinfo` CPU/RAM/OS telemetry; real Windows workstation lock (`LockWorkStation`) and audio/toast ping. |
| **P02** | Notification mirror, SMS/Calls, auto-pause media | Android → Win | **Limited** | Notification feed & call auto-pause rule implemented in core/automation; Android OS notification listener requires native `O-Konnect-S` Android wrapper. |
| **P03** | Media controls, volume, presenter, named automation actions | Both | **Verified (local)** | Owner-defined named actions only (zero arbitrary remote shell text); `client_op_uuid` idempotency; Windows volume/media keys supported. |
| **AUTO** | Built-in Automation Tool (Trigger → Condition → Action) | Both | **Verified (local)** | Persistent SQLite WAL rules, triggers (`device_connected`, `device_disconnected`, `file_received`, `clipboard_updated`, `battery_low`, `manual`), execution log, enable/disable toggle. |
| **K01–K05** | Two-way keyboard & special keys (Text/Key mode) | Both | **Limited** | Full protocol, session/seq, modifier release on disconnect, IME-safe text mode, Windows key injection via local helper; Android global IME requires native IME service (`O-Konnect-S`). |
| **U01** | Virtual XInput Gamepad & Screen-Edge Handoff | Android → Win | **Limited** | Live analog stick, ABXY, triggers, polling/deadzone telemetry stream over WebSocket. System-level Xbox controller emulation requires separately signed `ViGEmBus` driver. |
| **D01** | Mirror existing screen | Both | **Limited** | Screen capture/preview path scaffolded; full 60 fps hardware `MediaProjection`/`DXGI` requires native OS capture permissions & helper binary. |
| **D02 / G05** | Extend desktop (genuine virtual monitor) | Win → Tablet | **Unavailable** | Requires separately signed Windows `IddCx` indirect display driver. UI honestly labels this and offers Mirror/Web Workspace fallback. |
| **U03** | Shared camera & phone album | Android → Win | **Unavailable** | Requires native camera capture & virtual camera driver (`DirectShow`/`MediaFoundation`). |
| **0.1** | Hybrid UI matching `Galleon-Con.fig` | Win + Mobile | **Verified** | All 4 Windows views + 4 Mobile views + Automation Studio; responsive PWA (`O-Connect-orgin` desktop rail, `O-Konnect-S` mobile bottom tab bar). |
