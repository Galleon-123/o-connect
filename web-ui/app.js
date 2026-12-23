(() => {
  const $ = (id) => document.getElementById(id);

  // Persistent client identity for O-Konnect-S (mobile/browser peer)
  function getClientIdentity() {
    let id = localStorage.getItem('oc_client_id');
    let pk = localStorage.getItem('oc_client_pk');
    if (!id) {
      id = 'ok-' + Math.random().toString(16).slice(2, 10);
      localStorage.setItem('oc_client_id', id);
    }
    if (!pk) {
      const arr = new Uint8Array(32);
      crypto.getRandomValues(arr);
      pk = Array.from(arr, b => b.toString(16).padStart(2, '0')).join('');
      localStorage.setItem('oc_client_pk', pk);
    }
    return {
      id,
      pk,
      name: localStorage.getItem('oc_client_name') || '',
    };
  }

  function detectRealDeviceLabel() {
    const ua = navigator.userAgent || '';
    const m = ua.match(/Android\s[\d.]+;\s*([^;)]+)/i);
    if (m && m[1]) return m[1].trim();
    if (/Windows/i.test(ua)) return 'Windows Client';
    if (/Android/i.test(ua)) return 'Android Client';
    return 'Browser Client';
  }

  let realBattery = { pct: null, charging: null };
  if (navigator.getBattery) {
    navigator.getBattery().then((bat) => {
      const upd = () => {
        realBattery.pct = Math.round(bat.level * 100);
        realBattery.charging = Boolean(bat.charging);
      };
      upd();
      bat.addEventListener('levelchange', upd);
      bat.addEventListener('chargingchange', upd);
    }).catch(() => {});
  }

  function isMobileMode() {
    return document.body.classList.contains('mobile-mode');
  }

  const params = new URLSearchParams(window.location.search);
  // Windows (O-Connect-orgin) always stays in Desktop layout unless ?mode=mobile is explicitly passed.
  const isExplicitMobile = params.get('mode') === 'mobile';
  if (isExplicitMobile) {
    document.body.classList.add('mobile-mode');
  } else {
    document.body.classList.remove('mobile-mode');
    localStorage.removeItem('oc_mobile_mode');
  }

  const client = getClientIdentity();
  let ws = null;
  let retryAttempt = 0;
  let retryTimer = null;
  let heartbeatTimer = null;
  let lastPingTs = 0;
  let lastPingMs = null;
  let currentPin = null;
  let pinExpiresAt = 0;
  let activeView = 'hub';
  let gpButtons = new Set();

  const VIEW_META = {
    hub: ['Device Hub', 'Permanent local Wi-Fi bridge · Zero cloud upload'],
    input: ['Input & Gamepad', 'Wireless keyboard bridge & mobile analog joystick'],
    files: ['Files & Clipboard', 'BLAKE3-verified transfers & metadata-first clipboard'],
    automation: ['Automation Studio', 'Owner-defined rules with idempotent execution'],
    settings: ['Settings & Pairing', 'Ed25519 trust, QR/PIN pairing & capability status'],
  };

  function toast(msg, ms = 4200) {
    const el = document.createElement('div');
    el.className = 'toast';
    el.innerHTML = `<span>${escapeHtml(msg)}</span><button class="link-btn" style="color:#93c5fd">Close</button>`;
    el.querySelector('button').onclick = () => el.remove();
    $('toastStack').appendChild(el);
    setTimeout(() => el.remove(), ms);
  }

  function escapeHtml(s) {
    return String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }

  function fmtBytes(b) {
    if (!b && b !== 0) return '--';
    if (b < 1024) return b + ' B';
    if (b < 1048576) return (b / 1024).toFixed(1) + ' KB';
    if (b < 1073741824) return (b / 1048576).toFixed(1) + ' MB';
    return (b / 1073741824).toFixed(2) + ' GB';
  }

  function switchView(view) {
    activeView = view;
    document.querySelectorAll('.view').forEach(v => v.classList.toggle('active', v.id === 'view-' + view));
    document.querySelectorAll('[data-view]').forEach(b => b.classList.toggle('active', b.dataset.view === view));
    const [t, s] = VIEW_META[view] || VIEW_META.hub;
    $('pageTitle').textContent = isMobileMode() ? `${t}` : t;
    $('pageSubtitle').textContent = s;
    if (view === 'settings') refreshPairingStatus();
  }

  document.querySelectorAll('[data-view]').forEach(btn => {
    btn.addEventListener('click', () => switchView(btn.dataset.view));
  });
  document.querySelectorAll('[data-jump]').forEach(btn => {
    btn.addEventListener('click', () => switchView(btn.dataset.jump));
  });
  $('headerPairBtn').onclick = () => switchView('settings');

  function setMobileMode(on) {
    document.body.classList.toggle('mobile-mode', on);
    localStorage.setItem('oc_mobile_mode', on ? '1' : '0');
    $('optMobileMode').checked = on;
    $('modeToggleLabel').textContent = on ? 'Desktop' : 'Mobile';
  }
  $('optMobileMode').checked = isMobileMode();
  $('modeToggleBtn').onclick = () => setMobileMode(!isMobileMode());
  $('optMobileMode').onchange = (e) => setMobileMode(e.target.checked);

  // Permanent Auto-Reconnect WebSocket (1, 2, 4, 8, 16, 30s with jitter)
  const BACKOFF = [1000, 2000, 4000, 8000, 16000, 30000];

  function setConnState(state, text) {
    const pill = $('connPill');
    pill.className = 'pill ' + (state === 'ok' ? 'pill-ok' : state === 'warn' ? 'pill-warn' : 'pill-offline');
    $('connText').textContent = text;
  }

  function connectWs() {
    if (!$('optAutoReconnect').checked && ws === null && retryAttempt > 0) return;
    clearTimeout(retryTimer);
    if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) return;

    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const url = `${proto}//${location.host}/ws?device_id=${encodeURIComponent(client.id)}`;
    setConnState('warn', retryAttempt === 0 ? 'Connecting…' : 'Reconnecting…');

    try {
      ws = new WebSocket(url);
    } catch {
      scheduleReconnect();
      return;
    }

    ws.onopen = () => {
      retryAttempt = 0;
      setConnState('ok', 'Connected');
      // Announce permanent peer if registered (only real measured telemetry, no fake values)
      if (localStorage.getItem('oc_paired_host')) {
        ws.send(JSON.stringify({
          type: 'hello_peer',
          device_id: client.id,
          battery_pct: realBattery.pct,
          charging: realBattery.charging,
          ping_ms: lastPingMs,
        }));
      }
      sendPing();
      clearInterval(heartbeatTimer);
      heartbeatTimer = setInterval(sendPing, 5000);
      loadAll();
    };

    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        handleWsMessage(msg);
      } catch {}
    };

    ws.onclose = () => {
      clearInterval(heartbeatTimer);
      setConnState('offline', 'Offline · Retrying');
      scheduleReconnect();
    };

    ws.onerror = () => {
      try { ws.close(); } catch {}
    };
  }

  function scheduleReconnect() {
    if (!$('optAutoReconnect').checked) return;
    const base = BACKOFF[Math.min(retryAttempt, BACKOFF.length - 1)];
    const jitter = Math.floor(Math.random() * 500);
    retryAttempt++;
    retryTimer = setTimeout(connectWs, base + jitter);
  }

  function sendPing() {
    if (ws && ws.readyState === WebSocket.OPEN) {
      lastPingTs = performance.now();
      ws.send(JSON.stringify({ type: 'ping', ts: lastPingTs }));
    }
  }

  // Wake / network-change immediate probing (C02)
  window.addEventListener('online', () => { retryAttempt = 0; connectWs(); });
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && (!ws || ws.readyState !== WebSocket.OPEN)) {
      retryAttempt = 0;
      connectWs();
    }
  });
  $('btnRetryNow').onclick = () => { retryAttempt = 0; connectWs(); sendPing(); loadAll(); toast('Probing connection…'); };

  function handleWsMessage(msg) {
    switch (msg.type) {
      case 'pong':
        if (lastPingTs > 0) {
          lastPingMs = Math.max(0.1, performance.now() - lastPingTs);
          const lbl = lastPingMs.toFixed(1) + ' ms';
          $('rttBadge').textContent = lbl;
          $('metricPing').textContent = lbl;
        }
        break;
      case 'telemetry':
        renderTelemetry(msg.telemetry);
        break;
      case 'devices_updated':
      case 'grants_updated':
      case 'device_revoked':
        loadDevices();
        break;
      case 'device_paired':
        toast(`Permanently paired: ${msg.device.display_name}`);
        $('sasConfirmBox').classList.add('hidden');
        loadDevices();
        refreshPairingStatus();
        break;
      case 'pairing_pending':
        $('sasConfirmBox').classList.remove('hidden');
        $('sasCodeDisplay').textContent = msg.sas_code;
        $('sasPeerInfo').textContent = `${msg.peer_name} (${msg.peer_type}) wants permanent trust`;
        currentPin = msg.pin_code;
        switchView('settings');
        toast(`Pairing request from ${msg.peer_name} — check SAS code`);
        break;
      case 'peer_discovered':
        loadLiveScan();
        break;
      case 'transfer_completed':
        loadTransfers();
        toast(`Received & verified: ${msg.transfer.filename}`);
        break;
      case 'transfers_updated':
        loadTransfers();
        break;
      case 'clipboard_meta':
      case 'clipboard_cleared':
        loadClipboard();
        break;
      case 'automation_executed':
        loadAutomationLogs();
        loadRules();
        toast(`Auto [${msg.status}]: ${msg.message}`);
        break;
      case 'automation_updated':
        loadRules();
        break;
      case 'notification':
        toast(`${msg.title}: ${msg.body}`);
        break;
      case 'ring':
        toast(`🔔 ${msg.message || 'Ring device alert!'}`, 8000);
        break;
      case 'gamepad':
        renderGamepadTelemetry(msg.state);
        break;
      case 'keys_released':
        gpButtons.clear();
        $('inputAckText').textContent = 'Modifiers released safely.';
        break;
      case 'mirror_frame':
        if (!mirrorStream) {
          // Viewer/Receiver mode (O-Konnect-S Mobile automatically opens the live PC screen like GlideX!)
          const img = $('mirrorRemoteImg');
          if (img && msg.data) {
            if ($('mirrorModal').classList.contains('hidden')) {
              openMirrorModal();
            }
            img.src = msg.data;
            img.classList.remove('hidden');
            $('mirrorVideo').classList.add('hidden');
            $('mirrorPlaceholder').classList.add('hidden');
            mirrorRxFrames++;
            const secs = Math.max(0.2, (performance.now() - mirrorRxStart) / 1000);
            $('mirrorFpsBadge').textContent = `RECEIVING ${msg.w || '?'}x${msg.h || '?'} · ${(mirrorRxFrames / secs).toFixed(1)} fps`;
            mirrorRxNotified = true;
          }
        }
        break;
      case 'mirror_stopped':
        if (!mirrorStream) {
          const img = $('mirrorRemoteImg');
          if (img) { img.src = ''; img.classList.add('hidden'); }
          $('mirrorPlaceholder').classList.remove('hidden');
          $('mirrorFpsBadge').textContent = 'Host stopped mirroring';
          mirrorRxFrames = 0;
          mirrorRxNotified = false;
        }
        break;
    }
  }

  // Data loaders
  async function apiJson(url, opts) {
    const res = await fetch(url, opts);
    return res.json();
  }

  async function loadAll() {
    await Promise.all([
      loadStatus(),
      loadDevices(),
      loadLiveScan(),
      loadTransfers(),
      loadClipboard(),
      loadNamedActions(),
      loadRules(),
      loadAutomationLogs(),
    ]);
    refreshPairingStatus();
  }

  async function loadLiveScan() {
    try {
      const r = await apiJson('/api/discovery/scan');
      const w = r.wifi || {};
      const wifiLine = w.connected
        ? `Wi-Fi: <strong>${escapeHtml(w.ssid || 'Connected')}</strong> · ${escapeHtml(w.band || '?')} · ${escapeHtml(w.radio_type || '?')} · Signal <strong>${w.signal_pct ?? '?'}%</strong> · Rx/Tx <strong>${w.rx_mbps ?? '?'}/${w.tx_mbps ?? '?'} Mbps</strong>`
        : `Wi-Fi: ${escapeHtml(w.raw_note || 'Not connected')}`;
      const ifaces = (r.interfaces || []).filter(i => i.kind !== 'Loopback').map(i => `${escapeHtml(i.kind)}: ${escapeHtml(i.ip)}`).join(' · ');
      $('liveWifiInfo').innerHTML = `${wifiLine}<br><span class="mono">${ifaces || 'No non-loopback interfaces detected'}</span>`;

      const items = [];
      for (const p of (r.oconnect_peers || [])) {
        items.push(`
          <div class="item-row">
            <div class="item-main">
              <div class="item-title">${escapeHtml(p.display_name)} <span class="pill pill-ok">O-Connect Beacon</span></div>
              <div class="item-sub mono">${escapeHtml(p.ip)}:${p.port} · ${escapeHtml(p.device_type)} · ${escapeHtml(p.device_id)}</div>
            </div>
          </div>
        `);
      }
      for (const h of (r.nearby_hints || [])) {
        items.push(`
          <div class="item-row">
            <div class="item-main">
              <div class="item-title">${escapeHtml(h.label)} <span class="pill pill-subtle">${escapeHtml(h.source)}</span></div>
              <div class="item-sub mono">${escapeHtml(h.address)} · ${escapeHtml(h.status)}</div>
            </div>
          </div>
        `);
      }
      $('liveScanList').innerHTML = items.length
        ? items.join('')
        : `<div class="empty-sm">No nearby devices detected in this scan.</div>`;
    } catch {}
  }
  $('btnScanNow').onclick = () => { loadLiveScan(); toast('Scanning network & nearby devices…'); };

  async function loadStatus() {
    try {
      const data = await apiJson('/api/status');
      $('hostDeviceId').textContent = data.identity.device_id;
      $('localClientId').textContent = client.id;
      $('heroDeviceName').textContent = data.identity.display_name;
      $('heroDeviceMeta').textContent = `${data.telemetry.os_name} · ${data.telemetry.primary_ip}:${data.telemetry.port}`;
      $('metricPaired').textContent = data.paired_count;
      $('readinessLabel').textContent = `${data.online_count} ready · ${data.paired_count} registered`;
      renderTelemetry(data.telemetry);
    } catch {}
  }

  function renderTelemetry(t) {
    if (!t) return;
    $('metricCpu').textContent = `${t.cpu_usage_pct.toFixed(1)}%`;
    $('metricRam').textContent = `${t.ram_used_gb.toFixed(1)}/${t.ram_total_gb.toFixed(1)} GB`;
    $('infoOs').textContent = t.os_name;
    $('infoCpu').textContent = t.cpu_model.slice(0, 28);
    $('infoIp').textContent = t.primary_ip;
    $('infoPort').textContent = t.port;
  }

  async function loadDevices() {
    const list = await apiJson('/api/devices');
    $('metricPaired').textContent = list.length;
    const online = list.filter(d => d.reachability === 'Ready').length;
    $('readinessLabel').textContent = `${online} ready · ${list.length} registered`;

    const el = $('deviceList');
    if (!list.length) {
      el.innerHTML = `<div class="empty-state">No devices registered yet. Click <strong>Pair device</strong> to scan QR or enter a 6-digit PIN.</div>`;
      return;
    }
    el.innerHTML = list.map(d => {
      const pillCls = d.reachability === 'Ready' ? 'pill-ok' : d.reachability === 'Paused' ? 'pill-warn' : 'pill-offline';
      const ping = d.ping_ms ? `${d.ping_ms.toFixed(1)} ms` : '—';
      return `
        <div class="item-row">
          <div class="item-main">
            <div class="item-title">${escapeHtml(d.display_name)} <span class="pill ${pillCls}" style="margin-left:6px"><span class="dot"></span>${escapeHtml(d.reachability)}</span></div>
            <div class="item-sub mono">${escapeHtml(d.device_id)} · ${escapeHtml(d.last_route)} · Ping ${ping} · Permanent: ${d.permanent_reconnect ? 'ON' : 'OFF'}</div>
          </div>
          <div class="btn-row">
            <button class="btn btn-soft" onclick="window._pingPeer('${escapeHtml(d.device_id)}')">Ping</button>
            <button class="btn btn-danger" onclick="window._revokePeer('${escapeHtml(d.device_id)}')">Forget</button>
          </div>
        </div>
      `;
    }).join('');
  }

  window._pingPeer = async (id) => {
    await apiJson(`/api/devices/${encodeURIComponent(id)}/ping`, { method: 'POST' });
    toast('Ping sent');
  };
  window._revokePeer = async (id) => {
    if (!confirm('Forget this device and revoke its permanent trust?')) return;
    await apiJson(`/api/devices/${encodeURIComponent(id)}`, { method: 'DELETE' });
    if (id === client.id) localStorage.removeItem('oc_paired_host');
    loadDevices();
    toast('Device revoked');
  };

  // Pairing
  async function refreshPairingStatus() {
    try {
      const st = await apiJson('/api/pairing/active');
      if (st.active) {
        currentPin = st.pin_code;
        pinExpiresAt = Date.now() + st.expires_in_secs * 1000;
        $('pinDisplay').textContent = `PIN: ${st.pin_code}`;
        $('qrImage').src = `/api/pairing/qr.svg?t=${encodeURIComponent(st.pin_code)}`;
        if (st.peer_pending) {
          $('sasConfirmBox').classList.remove('hidden');
          $('sasCodeDisplay').textContent = st.sas_code;
          $('sasPeerInfo').textContent = `${st.peer_name} (${st.peer_type}) waiting for confirmation`;
        } else {
          $('sasConfirmBox').classList.add('hidden');
        }
      } else {
        await createNewPin();
      }
    } catch {}
  }

  async function createNewPin() {
    const res = await apiJson('/api/pairing/new', { method: 'POST' });
    currentPin = res.pin_code;
    pinExpiresAt = Date.now() + (res.expires_in_secs || 120) * 1000;
    $('pinDisplay').textContent = `PIN: ${res.pin_code}`;
    $('qrImage').src = `/api/pairing/qr.svg?t=${encodeURIComponent(res.pin_code)}`;
    $('sasConfirmBox').classList.add('hidden');
  }

  setInterval(() => {
    if (!pinExpiresAt) return;
    const rem = Math.max(0, Math.floor((pinExpiresAt - Date.now()) / 1000));
    $('pinCountdown').textContent = rem > 0 ? `Expires in ${rem}s (monotonic TTL)` : 'Expired — click New QR / PIN';
  }, 1000);

  $('btnNewPin').onclick = createNewPin;
  $('btnAcceptSas').onclick = async () => {
    if (!currentPin) return;
    const res = await apiJson('/api/pairing/confirm', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ pin_code: currentPin, accept: true }),
    });
    if (res.ok) {
      $('sasConfirmBox').classList.add('hidden');
      toast('Permanent trust established!');
      loadDevices();
    } else {
      toast(res.error || 'Confirm failed');
    }
  };
  $('btnRejectSas').onclick = async () => {
    if (!currentPin) return;
    await apiJson('/api/pairing/confirm', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ pin_code: currentPin, accept: false }),
    });
    $('sasConfirmBox').classList.add('hidden');
    toast('Pairing declined');
  };

  $('btnJoinPin').onclick = async () => {
    const pin = $('joinPinInput').value.trim();
    const name = $('joinNameInput').value.trim() || client.name;
    if (!pin) return;
    const nonce = Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, '0')).join('');
    const res = await apiJson('/api/pairing/join', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        pin_code: pin,
        peer_id: client.id,
        peer_name: name,
        peer_type: isMobileMode() ? 'android' : 'windows',
        peer_public_key_hex: client.pk,
        peer_nonce: nonce,
      }),
    });
    if (res.ok) {
      localStorage.setItem('oc_paired_host', res.host_device_id);
      localStorage.setItem('oc_client_name', name);
      $('joinStatus').textContent = `Compare SAS code ${res.sas_code} on PC and click Confirm & Pair.`;
      toast(`SAS code: ${res.sas_code}`);
    } else {
      $('joinStatus').textContent = res.error || 'Join failed';
    }
  };

  // Pre-fill real user-agent device name hint if empty
  if (!$('joinNameInput').value) {
    $('joinNameInput').value = client.name || detectRealDeviceLabel();
  }

  // Real Camera QR Scanner (BarcodeDetector API)
  let qrStream = null;
  let qrTimer = null;
  $('btnScanQrCam').onclick = async () => {
    if (!('BarcodeDetector' in window)) {
      $('joinStatus').textContent = 'This browser lacks BarcodeDetector. Enter the 6-digit PIN manually or use your system Camera app to scan the QR.';
      return;
    }
    try {
      qrStream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } });
      const video = $('qrVideo');
      video.srcObject = qrStream;
      await video.play();
      video.classList.remove('hidden');
      $('btnStopQrCam').classList.remove('hidden');
      const detector = new BarcodeDetector({ formats: ['qr_code'] });
      qrTimer = setInterval(async () => {
        try {
          const codes = await detector.detect(video);
          if (codes && codes.length) {
            const raw = codes[0].rawValue || '';
            const m = raw.match(/pair=([0-9\-]+)/);
            if (m) {
              $('joinPinInput').value = m[1];
              toast(`Scanned PIN: ${m[1]}`);
              stopQrCam();
            }
          }
        } catch {}
      }, 300);
    } catch (e) {
      $('joinStatus').textContent = `Camera unavailable: ${e.message || 'permission denied'}`;
    }
  };
  function stopQrCam() {
    clearInterval(qrTimer);
    if (qrStream) { qrStream.getTracks().forEach(t => t.stop()); qrStream = null; }
    $('qrVideo').classList.add('hidden');
    $('btnStopQrCam').classList.add('hidden');
  }
  $('btnStopQrCam').onclick = stopQrCam;

  // Prefill ?pair=PIN from QR code scan
  if (params.get('pair')) {
    $('joinPinInput').value = params.get('pair');
    switchView('settings');
  }

  // Diagnostics
  $('btnRunDiagnostics').onclick = async () => {
    const d = await apiJson('/api/diagnostics');
    const box = $('diagResult');
    box.classList.remove('hidden');
    box.innerHTML = `
      <div><strong>${escapeHtml(d.link_status)}</strong> · <span class="mono">${escapeHtml(d.primary_url)}</span></div>
      <div class="hint mt-8">${escapeHtml(d.advice)}</div>
      <div class="hint mt-8">BLAKE3: <strong>${d.driver_checks.blake3_hashing.status}</strong> · SQLite WAL: <strong>${d.driver_checks.sqlite_wal_ledger.status}</strong></div>
      <div class="hint">IddCx Extend: <strong>${d.driver_checks.virtual_display_iddcx.status}</strong> · ViGEmBus: <strong>${d.driver_checks.virtual_xinput_vigembus.status}</strong></div>
    `;
  };

  // Media & quick actions
  document.querySelectorAll('[data-media]').forEach(btn => {
    btn.onclick = async () => {
      await apiJson('/api/media/action', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: btn.dataset.media }),
      });
    };
  });
  document.querySelectorAll('[data-action]').forEach(btn => {
    btn.onclick = () => runNamedAction(btn.dataset.action);
  });
  async function runNamedAction(actionId) {
    const res = await apiJson('/api/automation/run-action', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action_id: actionId }),
    });
    toast(res.message || (res.ok ? 'Done' : 'Failed'));
    loadAutomationLogs();
  }

  $('btnRingPrimary').onclick = () => runNamedAction('ring_device');
  $('tileLockPc').onclick = () => runNamedAction('lock_pc');
  $('tileQuickClip').onclick = async () => {
    const res = await apiJson('/api/clipboard/pull-os', { method: 'POST' });
    toast(res.ok ? 'Pulled PC clipboard metadata' : (res.error || 'Empty clipboard'));
    loadClipboard();
  };
  // Live Screen Mirror Modal (PC broadcasts getDisplayMedia frames over WebSocket; Mobile views live!)
  let mirrorStream = null;
  let mirrorTxTimer = null;
  let mirrorRxFrames = 0;
  let mirrorRxStart = 0;
  let mirrorRxNotified = false;
  const mirrorCanvas = document.createElement('canvas');

  function openMirrorModal() {
    $('mirrorModal').classList.remove('hidden');
    if (!mirrorStream) {
      mirrorRxFrames = 0;
      mirrorRxStart = performance.now();
    }
  }
  function stopMirror() {
    clearInterval(mirrorTxTimer);
    mirrorTxTimer = null;
    if (mirrorStream) {
      mirrorStream.getTracks().forEach(t => t.stop());
      mirrorStream = null;
      if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'mirror_stopped' }));
      }
    }
    const vid = $('mirrorVideo');
    if (vid) { vid.srcObject = null; vid.classList.add('hidden'); }
    const img = $('mirrorRemoteImg');
    if (img) { img.src = ''; img.classList.add('hidden'); }
    $('mirrorPlaceholder').classList.remove('hidden');
    $('btnStartMirror').classList.remove('hidden');
    $('btnStopMirror').classList.add('hidden');
    $('mirrorFpsBadge').textContent = 'Stopped';
  }
  function closeMirrorModal() {
    if (mirrorStream) stopMirror();
    $('mirrorModal').classList.add('hidden');
  }
  $('tileMirrorInfo').onclick = openMirrorModal;
  $('btnCloseMirror').onclick = closeMirrorModal;
  $('btnStartMirror').onclick = async () => {
    if (!navigator.mediaDevices || !navigator.mediaDevices.getDisplayMedia) {
      $('mirrorFpsBadge').textContent = 'Host only (use PC to broadcast)';
      toast('Keep this modal open on Mobile while Windows PC taps Start Mirror.');
      return;
    }
    try {
      mirrorStream = await navigator.mediaDevices.getDisplayMedia({
        video: { frameRate: { ideal: 15, max: 30 } },
        audio: false,
      });
      const vid = $('mirrorVideo');
      vid.srcObject = mirrorStream;
      await vid.play();
      vid.classList.remove('hidden');
      $('mirrorRemoteImg').classList.add('hidden');
      $('mirrorPlaceholder').classList.add('hidden');
      $('btnStartMirror').classList.add('hidden');
      $('btnStopMirror').classList.remove('hidden');

      const track = mirrorStream.getVideoTracks()[0];
      const s = track.getSettings ? track.getSettings() : {};
      $('mirrorFpsBadge').textContent = `Broadcasting ${s.width || '?'}x${s.height || '?'}…`;
      track.addEventListener('ended', stopMirror);

      // Stream scaled JPEG frames to connected mobile devices over WebSocket (~10 fps, adaptive)
      const ctx = mirrorCanvas.getContext('2d');
      mirrorTxTimer = setInterval(() => {
        if (!mirrorStream || !vid.videoWidth || !ws || ws.readyState !== WebSocket.OPEN) return;
        // Backpressure guard so slow Wi-Fi doesn't bloat memory
        if (ws.bufferedAmount > 512 * 1024) return;
        const maxW = 960;
        const scale = Math.min(1, maxW / vid.videoWidth);
        const w = Math.round(vid.videoWidth * scale);
        const h = Math.round(vid.videoHeight * scale);
        mirrorCanvas.width = w;
        mirrorCanvas.height = h;
        ctx.drawImage(vid, 0, 0, w, h);
        const data = mirrorCanvas.toDataURL('image/jpeg', 0.6);
        ws.send(JSON.stringify({ type: 'mirror_frame', w, h, data }));
      }, 100);
    } catch (e) {
      $('mirrorFpsBadge').textContent = 'Cancelled';
      toast('Screen mirror cancelled or blocked: ' + (e.message || 'permission denied'));
    }
  };
  $('btnStopMirror').onclick = stopMirror;
  $('btnSnapshotMirror').onclick = () => {
    const vid = $('mirrorVideo');
    const img = $('mirrorRemoteImg');
    if (mirrorStream && vid.videoWidth) {
      const c = document.createElement('canvas');
      c.width = vid.videoWidth;
      c.height = vid.videoHeight;
      c.getContext('2d').drawImage(vid, 0, 0);
      const a = document.createElement('a');
      a.href = c.toDataURL('image/png');
      a.download = `o-connect-snapshot-${Date.now()}.png`;
      a.click();
      toast('Snapshot saved!');
    } else if (img && !img.classList.contains('hidden') && img.src) {
      const a = document.createElement('a');
      a.href = img.src;
      a.download = `o-connect-snapshot-${Date.now()}.jpg`;
      a.click();
      toast('Snapshot saved!');
    } else {
      toast('No active mirror frame to snapshot.');
    }
  };

  // File Transfers (BLAKE3 verified)
  async function uploadFiles(fileList) {
    if (!fileList || !fileList.length) return;
    $('uploadStatus').textContent = `Uploading ${fileList.length} file(s)…`;
    const fd = new FormData();
    fd.append('peer_id', client.id);
    fd.append('peer_name', client.name);
    for (const f of fileList) fd.append('file', f, f.name);
    const res = await fetch('/api/transfers/upload', { method: 'POST', body: fd });
    const data = await res.json();
    if (data.ok) {
      $('uploadStatus').textContent = `Saved & BLAKE3-verified ${data.transfers.length} file(s).`;
      loadTransfers();
    } else {
      $('uploadStatus').textContent = data.error || 'Upload failed';
    }
  }

  $('fileInput').onchange = (e) => uploadFiles(e.target.files);
  const dz = $('dropzone');
  dz.ondragover = (e) => { e.preventDefault(); dz.classList.add('dragover'); };
  dz.ondragleave = () => dz.classList.remove('dragover');
  dz.ondrop = (e) => { e.preventDefault(); dz.classList.remove('dragover'); uploadFiles(e.dataTransfer.files); };
  $('btnOpenDownloads').onclick = () => apiJson('/api/transfers/open-folder', { method: 'POST' });
  $('btnClearHistory').onclick = async () => {
    await apiJson('/api/transfers/clear-history', { method: 'POST' });
    loadTransfers();
  };

  async function loadTransfers() {
    const list = await apiJson('/api/transfers');
    const el = $('transferList');
    if (!list.length) {
      el.innerHTML = `<div class="empty-sm">No transfers yet.</div>`;
      return;
    }
    el.innerHTML = list.map(t => `
      <div class="item-row">
        <div class="item-main">
          <div class="item-title">${escapeHtml(t.filename)} <span class="pill pill-ok">${escapeHtml(t.status)}</span></div>
          <div class="item-sub mono">${fmtBytes(t.total_bytes)} · ${escapeHtml(t.peer_name)} · BLAKE3: ${escapeHtml((t.blake3_hash || '').slice(0, 12))}…</div>
        </div>
        <a class="btn btn-soft" href="/api/files/download/${encodeURIComponent(t.filename)}">Download</a>
      </div>
    `).join('');
  }

  // Safe clipboard copy helper (works on HTTPS, localhost, AND plain HTTP LAN URLs)
  async function copyTextFallback(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {}
    }
    try {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.focus();
      ta.select();
      const ok = document.execCommand('copy');
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }

  // Metadata-first Clipboard
  $('btnSendClip').onclick = async () => {
    let text = $('clipTextInput').value;
    // If input box is empty, try reading the device clipboard directly
    if (!text) {
      if (navigator.clipboard && navigator.clipboard.readText) {
        try {
          text = await navigator.clipboard.readText();
        } catch {
          toast('Browser blocked automatic clipboard read. Paste into the box above, then tap Send clipboard.', 6000);
          $('clipTextInput').focus();
          return;
        }
      } else {
        toast('Paste text into the box above, then tap Send clipboard.', 5000);
        $('clipTextInput').focus();
        return;
      }
    }
    if (!text) {
      toast('Clipboard is empty. Copy something or type in the box first.');
      return;
    }
    try {
      const res = await apiJson('/api/clipboard', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          origin_device_id: client.id,
          origin_name: client.name || detectRealDeviceLabel(),
          text,
          write_os: true,
        }),
      });
      if (!res || !res.ok) {
        toast(res?.error || 'Failed to send clipboard');
        return;
      }
      $('clipTextInput').value = '';
      await loadClipboard();
      toast('Sent to Windows clipboard & synced!');
    } catch (e) {
      toast('Send clipboard failed: ' + (e.message || 'network error'));
    }
  };
  $('btnPullOsClip').onclick = async () => {
    const res = await apiJson('/api/clipboard/pull-os', { method: 'POST' });
    toast(res.ok ? 'Pulled from PC clipboard' : (res.error || 'Failed'));
    loadClipboard();
  };
  $('btnClearClip').onclick = async () => {
    await apiJson('/api/clipboard', { method: 'DELETE' });
    loadClipboard();
  };

  async function loadClipboard() {
    const list = await apiJson('/api/clipboard');
    const el = $('clipboardList');
    if (!list.length) {
      el.innerHTML = `<div class="empty-sm">No clipboard items yet.</div>`;
      return;
    }
    el.innerHTML = list.map(c => `
      <div class="item-row">
        <div class="item-main">
          <div class="item-title">${escapeHtml(c.preview)}</div>
          <div class="item-sub mono">${escapeHtml(c.origin_name)} · ${escapeHtml(c.content_type)} · ${fmtBytes(c.byte_size)}</div>
        </div>
        <button class="btn btn-soft" onclick="window._copyClip('${escapeHtml(c.op_id)}')">Copy</button>
      </div>
    `).join('');
  }
  window._copyClip = async (opId) => {
    const res = await apiJson(`/api/clipboard/${encodeURIComponent(opId)}/payload`);
    if (res.ok && res.text) {
      const copied = await copyTextFallback(res.text);
      toast(copied ? 'Copied full text to this device!' : 'Fetched text — browser blocked auto-copy.');
    } else {
      toast(res.error || 'Clipboard item expired');
    }
  };

  // Remote Keyboard Bridge
  async function sendText(pressEnter) {
    const text = $('remoteTextInput').value;
    if (!text) return;
    const res = await apiJson('/api/input/text', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ text, press_enter: pressEnter, peer_id: client.id }),
    });
    $('inputAckText').textContent = res.ok ? `Accepted by agent (${pressEnter ? 'with Enter' : 'no Enter'}).` : (res.error || 'Error');
    if (res.ok) $('remoteTextInput').value = '';
  }
  $('btnSendText').onclick = () => sendText(false);
  $('btnSendTextEnter').onclick = () => sendText(true);
  $('btnReleaseKeys').onclick = () => {
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: 'key_release_all' }));
    toast('Released all remote modifiers');
  };

  // Virtual Gamepad / Touch Joystick
  $('deadzoneSlider').oninput = (e) => { $('deadzoneVal').textContent = `${e.target.value}%`; };
  function emitGamepad(lx, ly) {
    const dz = Number($('deadzoneSlider').value) / 100;
    const fx = Math.abs(lx) < dz ? 0 : lx;
    const fy = Math.abs(ly) < dz ? 0 : ly;
    const state = {
      type: 'gamepad',
      peer_id: client.id,
      left_x: Number(fx.toFixed(2)),
      left_y: Number(fy.toFixed(2)),
      right_x: 0,
      right_y: 0,
      lt: gpButtons.has('LT') ? 1 : 0,
      rt: gpButtons.has('RT') ? 1 : 0,
      buttons: Array.from(gpButtons),
      deadzone: dz,
      polling_hz: 60,
      updated_at: new Date().toISOString(),
    };
    renderGamepadTelemetry(state);
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(state));
  }
  function renderGamepadTelemetry(s) {
    if (!s) return;
    $('gpLeftStick').textContent = `${s.left_x.toFixed(2)}, ${s.left_y.toFixed(2)}`;
    $('gpTriggers').textContent = `${s.lt.toFixed(1)} / ${s.rt.toFixed(1)}`;
    $('gpButtons').textContent = s.buttons.length ? s.buttons.join(', ') : 'None';
  }

  document.querySelectorAll('[data-gp-btn]').forEach(btn => {
    const name = btn.dataset.gpBtn;
    const down = (e) => { e.preventDefault(); gpButtons.add(name); btn.classList.add('pressed'); emitGamepad(0, 0); };
    const up = (e) => { e.preventDefault(); gpButtons.delete(name); btn.classList.remove('pressed'); emitGamepad(0, 0); };
    btn.addEventListener('pointerdown', down);
    btn.addEventListener('pointerup', up);
    btn.addEventListener('pointerleave', up);
  });

  const pad = $('leftStickPad');
  const knob = $('leftStickKnob');
  let draggingStick = false;
  function updateStick(clientX, clientY) {
    const r = pad.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const maxR = r.width / 2 - 24;
    let dx = clientX - cx;
    let dy = clientY - cy;
    const dist = Math.hypot(dx, dy);
    if (dist > maxR) { dx = (dx / dist) * maxR; dy = (dy / dist) * maxR; }
    knob.style.transform = `translate(${dx}px, ${dy}px)`;
    emitGamepad(dx / maxR, dy / maxR);
  }
  pad.addEventListener('pointerdown', (e) => { draggingStick = true; pad.setPointerCapture(e.pointerId); updateStick(e.clientX, e.clientY); });
  pad.addEventListener('pointermove', (e) => { if (draggingStick) updateStick(e.clientX, e.clientY); });
  pad.addEventListener('pointerup', () => { draggingStick = false; knob.style.transform = 'translate(0px, 0px)'; emitGamepad(0, 0); });

  // Automation Studio
  async function loadNamedActions() {
    const actions = await apiJson('/api/automation/actions');
    $('ruleAction').innerHTML = actions.map(a => `<option value="${escapeHtml(a.action_id)}">${escapeHtml(a.label)} (${a.risk})</option>`).join('');
  }

  async function loadRules() {
    const rules = await apiJson('/api/automation/rules');
    const el = $('rulesList');
    if (!rules.length) {
      el.innerHTML = `<div class="empty-sm">No automation rules yet.</div>`;
      return;
    }
    el.innerHTML = rules.map(r => `
      <div class="item-row">
        <div class="item-main">
          <div class="item-title">${escapeHtml(r.name)} <span class="pill ${r.enabled ? 'pill-ok' : 'pill-subtle'}">${r.enabled ? 'Enabled' : 'Paused'}</span></div>
          <div class="item-sub">${escapeHtml(r.description || '')} · Trigger: <code class="mono">${escapeHtml(r.trigger_type)}</code> → Action: <code class="mono">${escapeHtml(r.action_id)}</code> · Runs: ${r.run_count}</div>
        </div>
        <div class="btn-row">
          <button class="btn btn-soft" onclick="window._runRule('${escapeHtml(r.rule_id)}')">Run</button>
          <button class="btn btn-danger" onclick="window._delRule('${escapeHtml(r.rule_id)}')">Delete</button>
        </div>
      </div>
    `).join('');
  }
  window._runRule = async (id) => {
    const res = await apiJson(`/api/automation/rules/${encodeURIComponent(id)}/run`, { method: 'POST' });
    toast(res.message || 'Rule executed');
    loadRules();
    loadAutomationLogs();
  };
  window._delRule = async (id) => {
    await apiJson(`/api/automation/rules/${encodeURIComponent(id)}`, { method: 'DELETE' });
    loadRules();
  };

  $('ruleForm').onsubmit = async (e) => {
    e.preventDefault();
    const rule = {
      rule_id: '',
      name: $('ruleName').value.trim(),
      description: $('ruleDesc').value.trim(),
      trigger_type: $('ruleTrigger').value,
      trigger_peer_id: null,
      condition_json: null,
      action_id: $('ruleAction').value,
      action_params: {},
      requires_confirm: false,
      enabled: true,
      last_run_at: null,
      run_count: 0,
      created_at: '',
    };
    const res = await apiJson('/api/automation/rules', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(rule),
    });
    if (res.ok) {
      $('ruleForm').reset();
      loadRules();
      toast('Automation rule saved');
    } else {
      toast(res.error || 'Failed to save rule');
    }
  };

  async function loadAutomationLogs() {
    const logs = await apiJson('/api/automation/logs');
    const html = !logs.length
      ? `<div class="empty-sm">No runs recorded yet.</div>`
      : logs.slice(0, 12).map(l => `
          <div class="item-row">
            <div class="item-main">
              <div class="item-title">${escapeHtml(l.action_id)} <span class="pill ${l.status === 'ok' ? 'pill-ok' : 'pill-warn'}">${escapeHtml(l.status)}</span></div>
              <div class="item-sub">${escapeHtml(l.message)} · <span class="mono">${escapeHtml(l.trigger_type)}</span></div>
            </div>
          </div>
        `).join('');
    $('automationLogList').innerHTML = html;
    $('hubActivity').innerHTML = logs.slice(0, 5).map(l => `
      <div class="kv-row"><span>${escapeHtml(l.message.slice(0, 42))}</span><span class="pill pill-subtle">${escapeHtml(l.status)}</span></div>
    `).join('') || `<div class="empty-sm">Waiting for events…</div>`;
  }

  // Boot
  connectWs();
  loadAll();
})();
