package com.okonnects.app;

import android.Manifest;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Vibrator;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.util.Base64;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.HttpURLConnection;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * 100% Native Android Application: O-Konnect-S
 * Matches the Galleon-Con.fig Device Hub design with zero WebView,
 * full offline support, Dual Mode (Offline LAN/USB/BT + Online Registered-Device Remote Server),
 * real-time hardware/network/battery telemetry, and Android 15/16 safe-area insets.
 */
public class MainActivity extends Activity {
    private static final int DEFAULT_PORT = 45820;
    private static final int DISCOVERY_PORT = 45821;
    private static final int REQ_PICK_FILE = 2001;
    private static final int REQ_PERMS = 2002;

    private static final String PREFS = "okonnects_native_v1";
    private static final String KEY_CLIENT_ID = "client_id";
    private static final String KEY_CLIENT_PK = "client_pk";
    private static final String KEY_MODE = "dual_mode";
    private static final String KEY_LAN_URL = "lan_url";
    private static final String KEY_REMOTE_URL = "remote_url";
    private static final String KEY_AUTH_TOKEN = "auth_token";
    private static final String KEY_PAIRED_HOST_ID = "paired_host_id";
    private static final String KEY_PAIRED_HOST_NAME = "paired_host_name";

    // Exact palette decoded directly from Galleon-Con.fig (1,094 nodes)
    private static final int C_BG = Color.parseColor("#FAF9FE");
    private static final int C_CARD = Color.parseColor("#FFFFFF");
    private static final int C_HERO_END = Color.parseColor("#F3F3FA");
    private static final int C_BLUE_TILE = Color.parseColor("#B0C7F9");
    private static final int C_BLUE_SOFT = Color.parseColor("#DBE2F9");
    private static final int C_PILL_BG = Color.parseColor("#EDEDF6");
    private static final int C_BORDER = Color.parseColor("#E0E2ED");
    private static final int C_NAVY = Color.parseColor("#29406A");
    private static final int C_INK = Color.parseColor("#2F323A");
    private static final int C_MUTED = Color.parseColor("#5C5F68");
    private static final int C_PRIMARY = Color.parseColor("#495F8B");
    private static final int C_OK_BG = Color.parseColor("#CEEAD6");
    private static final int C_OK = Color.parseColor("#0D652D");
    private static final int C_WARN_BG = Color.parseColor("#FEEFC3");
    private static final int C_WARN = Color.parseColor("#7A4100");
    private static final int C_ERR_BG = Color.parseColor("#FEECEC");
    private static final int C_ERR = Color.parseColor("#B91C1C");

    private final ExecutorService bg = Executors.newCachedThreadPool();
    private final Handler ui = new Handler(Looper.getMainLooper());
    private SharedPreferences prefs;

    private String clientId;
    private String clientPkHex;
    private String dualMode = "auto";
    private String activeBaseUrl = null;
    private String activeRouteLabel = "Offline";
    private WsClient wsClient;
    private long lastPingSentMs = 0;
    private long lastPingRttMs = -1;
    private volatile boolean udpRunning = false;
    private DatagramSocket udpSocket;
    private WifiManager.MulticastLock multicastLock;
    private final Map<String, String> discoveredPcs = new LinkedHashMap<>();

    // Mirror state
    private Bitmap lastMirrorBitmap = null;
    private int mirrorFrameCount = 0;
    private long mirrorStartMs = 0;

    // Header & nav
    private TextView headerTitle, headerSub, modePill, rttBadge;
    private final View[] pages = new View[5];
    private final LinearLayout[] tabBtns = new LinearLayout[5];
    private final TextView[] tabIcons = new TextView[5];
    private final TextView[] tabLabels = new TextView[5];
    private int currentTab = 0;

    // Hub hero & telemetry pills
    private TextView heroHostName, heroHostMeta;
    private TextView pillCpu, pillRam, pillPing, pillBattery;
    private TextView readinessPill;
    private TextView phoneModelTxt, phoneNetTxt, phoneWifiTxt, phoneIpTxt, btStatusTxt;
    private LinearLayout hubDiscoveredList;

    // Mirror
    private ImageView mirrorImageView;
    private TextView mirrorStatusText;

    // Files & Clipboard
    private EditText clipInput;
    private TextView filesStatusText;
    private LinearLayout transfersList, clipboardList;

    // Input & Auto
    private EditText remoteTypeInput;
    private TextView inputStatusText, gamepadStatusText;
    private LinearLayout rulesList;

    // Mode & Pair
    private TextView modeStatusText, pairStatusText, sasBoxText;
    private EditText remoteUrlInput, pinInput;
    private Button btnModeAuto, btnModeOffline, btnModeOnline;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        prefs = getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        ensureIdentity();
        dualMode = prefs.getString(KEY_MODE, "auto");

        requestRuntimePermissionsIfNeeded();
        buildRootUi();
        refreshLocalStats();
        startUdpDiscovery();
        startAutoConnectLoop();
        handleShareIntent(getIntent());
    }

    private void ensureIdentity() {
        clientId = prefs.getString(KEY_CLIENT_ID, null);
        clientPkHex = prefs.getString(KEY_CLIENT_PK, null);
        SecureRandom rng = new SecureRandom();
        if (clientId == null) {
            byte[] b = new byte[4];
            rng.nextBytes(b);
            clientId = "ok-" + bytesToHex(b);
            prefs.edit().putString(KEY_CLIENT_ID, clientId).apply();
        }
        if (clientPkHex == null) {
            byte[] pk = new byte[32];
            rng.nextBytes(pk);
            clientPkHex = bytesToHex(pk);
            prefs.edit().putString(KEY_CLIENT_PK, clientPkHex).apply();
        }
    }

    private void requestRuntimePermissionsIfNeeded() {
        List<String> req = new ArrayList<>();
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            req.add(Manifest.permission.ACCESS_FINE_LOCATION);
        }
        if (Build.VERSION.SDK_INT >= 31) {
            if (checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) {
                req.add(Manifest.permission.BLUETOOTH_CONNECT);
            }
        }
        if (!req.isEmpty()) {
            requestPermissions(req.toArray(new String[0]), REQ_PERMS);
        }
    }

    // ==================== NATIVE GALLEON-CON UI ====================

    private void buildRootUi() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(C_BG);

        // Top Header (exact Galleon-Con.fig 390px Android proportions — zero text overlap!)
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.VERTICAL);
        header.setPadding(dp(16), dp(12), dp(16), dp(10));
        header.setBackgroundColor(C_BG);

        LinearLayout titleBar = new LinearLayout(this);
        titleBar.setOrientation(LinearLayout.HORIZONTAL);
        titleBar.setGravity(Gravity.CENTER_VERTICAL);

        TextView brandDot = makeText("O", 16, C_NAVY, true);
        brandDot.setGravity(Gravity.CENTER);
        brandDot.setBackground(roundRect(C_BLUE_TILE, 999, Color.TRANSPARENT));
        LinearLayout.LayoutParams bdLp = new LinearLayout.LayoutParams(dp(34), dp(34));
        bdLp.rightMargin = dp(10);
        titleBar.addView(brandDot, bdLp);

        headerTitle = makeSingleLine("O-Konnect-S", 20, C_INK, true);
        titleBar.addView(headerTitle, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        modePill = makePill("● Offline", C_ERR_BG, C_ERR);
        titleBar.addView(modePill);
        header.addView(titleBar);

        LinearLayout statusRow = new LinearLayout(this);
        statusRow.setOrientation(LinearLayout.HORIZONTAL);
        statusRow.setGravity(Gravity.CENTER_VERTICAL);
        statusRow.setPadding(0, dp(8), 0, 0);

        headerSub = makeSingleLine("Local bridge · Zero cloud", 11.5f, C_MUTED, false);
        statusRow.addView(headerSub, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        rttBadge = makeSingleLine("-- ms", 11.5f, C_INK, true);
        rttBadge.setTypeface(Typeface.MONOSPACE);
        rttBadge.setBackground(roundRect(C_CARD, 999, C_BORDER));
        rttBadge.setPadding(dp(10), dp(4), dp(10), dp(4));
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        rlp.rightMargin = dp(8);
        statusRow.addView(rttBadge, rlp);

        Button pairTopBtn = makeSolidBtn("Pair", C_PRIMARY, Color.WHITE, v -> switchTab(4));
        pairTopBtn.setPadding(dp(14), dp(4), dp(14), dp(4));
        pairTopBtn.setMinHeight(dp(32));
        pairTopBtn.setMinimumHeight(dp(32));
        pairTopBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        statusRow.addView(pairTopBtn, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, dp(32)));

        header.addView(statusRow);
        root.addView(header);

        // Content Frame
        FrameLayout contentContainer = new FrameLayout(this);
        pages[0] = buildHubPage();
        pages[1] = buildMirrorPage();
        pages[2] = buildFilesPage();
        pages[3] = buildInputPage();
        pages[4] = buildModePairPage();
        for (int i = 0; i < pages.length; i++) {
            pages[i].setVisibility(i == 0 ? View.VISIBLE : View.GONE);
            contentContainer.addView(pages[i], new FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        }
        root.addView(contentContainer, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        // Bottom Navigation Bar (exact Galleon-Con style: icon over label, soft blue active highlight)
        View bdiv = new View(this);
        bdiv.setBackgroundColor(C_BORDER);
        root.addView(bdiv, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)));

        LinearLayout nav = new LinearLayout(this);
        nav.setOrientation(LinearLayout.HORIZONTAL);
        nav.setBackgroundColor(C_CARD);
        nav.setPadding(dp(6), dp(6), dp(6), dp(8));

        String[] icons = {"▣", "⧉", "▤", "◈", "⚙"};
        String[] labels = {"Devices", "Mirror", "Files", "Input", "Settings"};
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            LinearLayout tab = new LinearLayout(this);
            tab.setOrientation(LinearLayout.VERTICAL);
            tab.setGravity(Gravity.CENTER);
            tab.setPadding(dp(2), dp(6), dp(2), dp(6));
            tab.setBackground(roundRect(i == 0 ? C_BLUE_SOFT : Color.TRANSPARENT, 999, Color.TRANSPARENT));

            TextView ic = makeSingleLine(icons[i], 15, i == 0 ? C_NAVY : C_MUTED, true);
            ic.setGravity(Gravity.CENTER);
            TextView lb = makeSingleLine(labels[i], 10.5f, i == 0 ? C_NAVY : C_MUTED, true);
            lb.setGravity(Gravity.CENTER);
            lb.setPadding(0, dp(2), 0, 0);

            tab.addView(ic);
            tab.addView(lb);
            tab.setOnClickListener(v -> switchTab(idx));

            tabBtns[i] = tab;
            tabIcons[i] = ic;
            tabLabels[i] = lb;
            nav.addView(tab, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        }
        root.addView(nav);

        // Android 15/16 Safe Area Insets (prevents overlap with notch/cutout and 3-button nav bar!)
        root.setFitsSystemWindows(true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                Insets bars = insets.getInsets(
                        WindowInsets.Type.systemBars()
                                | WindowInsets.Type.displayCutout()
                                | WindowInsets.Type.ime()
                );
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return insets;
            });
        }
        setContentView(root);
        root.requestApplyInsets();
    }

    private void switchTab(int idx) {
        currentTab = idx;
        String[] titles = {"O-Konnect-S", "Live Mirror", "Files & Clip", "Input & Auto", "Settings & Pair"};
        headerTitle.setText(titles[idx]);
        for (int i = 0; i < pages.length; i++) {
            pages[i].setVisibility(i == idx ? View.VISIBLE : View.GONE);
            tabBtns[i].setBackground(roundRect(i == idx ? C_BLUE_SOFT : Color.TRANSPARENT, 999, Color.TRANSPARENT));
            tabIcons[i].setTextColor(i == idx ? C_NAVY : C_MUTED);
            tabLabels[i].setTextColor(i == idx ? C_NAVY : C_MUTED);
        }
        if (idx == 0) refreshLocalStats();
        if (idx == 2 && activeBaseUrl != null) { loadTransfers(); loadClipboard(); }
        if (idx == 3 && activeBaseUrl != null) loadRules();
    }

    // ==================== TAB 1: DEVICE HUB (MATCHES SCREENSHOT!) ====================

    private View buildHubPage() {
        ScrollView sv = new ScrollView(this);
        sv.setFillViewport(true);
        LinearLayout col = makePageColumn();

        // Hero Host Card (exact Galleon-Con.fig: #F3F3FA, r=28, pad=18, #B0C7F9 avatar, r=16 inner white metric boxes)
        LinearLayout hero = new LinearLayout(this);
        hero.setOrientation(LinearLayout.VERTICAL);
        hero.setPadding(dp(18), dp(18), dp(18), dp(18));
        hero.setBackground(roundRect(C_HERO_END, 28, C_BORDER));

        // Top avatar + host name row
        LinearLayout hRow = new LinearLayout(this);
        hRow.setOrientation(LinearLayout.HORIZONTAL);
        hRow.setGravity(Gravity.CENTER_VERTICAL);

        TextView avatar = makeText("PC", 15, C_NAVY, true);
        avatar.setGravity(Gravity.CENTER);
        avatar.setBackground(roundRect(C_BLUE_TILE, 16, Color.TRANSPARENT));
        LinearLayout.LayoutParams avLp = new LinearLayout.LayoutParams(dp(46), dp(46));
        avLp.rightMargin = dp(12);
        hRow.addView(avatar, avLp);

        LinearLayout hInfo = new LinearLayout(this);
        hInfo.setOrientation(LinearLayout.VERTICAL);
        heroHostName = makeSingleLine("Searching PC…", 18, C_INK, true);
        heroHostMeta = makeSingleLine("Listening on LAN (UDP 45821) & USB", 12, C_MUTED, false);
        hInfo.addView(heroHostName);
        hInfo.addView(heroHostMeta);
        hRow.addView(hInfo, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        hero.addView(hRow);

        // Ring device + Retry now pill buttons
        LinearLayout btnRow = new LinearLayout(this);
        btnRow.setOrientation(LinearLayout.HORIZONTAL);
        btnRow.setPadding(0, dp(12), 0, dp(12));
        btnRow.addView(makeSoftBtn("Ring device", v -> runAction("ring_device")), btnLp(true));
        btnRow.addView(makeSoftBtn("Retry now", v -> {
            refreshLocalStats();
            probeAndConnect();
            Toast.makeText(this, "Scanning LAN, USB & Remote Server…", Toast.LENGTH_SHORT).show();
        }), btnLp(false));
        hero.addView(btnRow);

        // 2x2 Telemetry Pills Grid (exact match to screenshot!)
        LinearLayout gridRow1 = new LinearLayout(this);
        gridRow1.setOrientation(LinearLayout.HORIZONTAL);
        pillCpu = addMetricBox(gridRow1, "CPU WORKLOAD", "--%", true);
        pillRam = addMetricBox(gridRow1, "MEMORY USED", "-- GB", false);
        hero.addView(gridRow1);

        LinearLayout gridRow2 = new LinearLayout(this);
        gridRow2.setOrientation(LinearLayout.HORIZONTAL);
        gridRow2.setPadding(0, dp(8), 0, 0);
        pillPing = addMetricBox(gridRow2, "LINK PING", "-- ms", true);
        pillBattery = addMetricBox(gridRow2, "PHONE BATTERY", "--%", false);
        hero.addView(gridRow2);

        col.addView(hero, cardLp());

        // Cross-device actions card (Galleon-Con r=28 outer, r=16 tiles, 12-13sp zero-overlap!)
        LinearLayout actionsCard = makeCard(C_CARD, 28);
        LinearLayout aHead = new LinearLayout(this);
        aHead.setOrientation(LinearLayout.HORIZONTAL);
        aHead.setGravity(Gravity.CENTER_VERTICAL);
        aHead.setPadding(0, 0, 0, dp(10));
        aHead.addView(makeSingleLine("Cross-device actions", 16, C_INK, true),
                new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        readinessPill = makePill("Offline", C_PILL_BG, C_MUTED);
        aHead.addView(readinessPill);
        actionsCard.addView(aHead);

        LinearLayout tRow1 = new LinearLayout(this);
        tRow1.setOrientation(LinearLayout.HORIZONTAL);
        tRow1.addView(makeActionTile("Live Mirror", "View PC screen live", C_BLUE_TILE, true, v -> switchTab(1)), btnLp(true));
        tRow1.addView(makeActionTile("Instant File Drop", "BLAKE3 verified transfer", C_CARD, false, v -> switchTab(2)), btnLp(false));
        actionsCard.addView(tRow1);

        LinearLayout tRow2 = new LinearLayout(this);
        tRow2.setOrientation(LinearLayout.HORIZONTAL);
        tRow2.setPadding(0, dp(8), 0, 0);
        tRow2.addView(makeActionTile("Keyboard & Pad", "Type & control PC", C_CARD, false, v -> switchTab(3)), btnLp(true));
        tRow2.addView(makeActionTile("Lock PC", "Owner-approved lock", C_CARD, false, v -> runAction("lock_pc")), btnLp(false));
        actionsCard.addView(tRow2);

        LinearLayout tRow3 = new LinearLayout(this);
        tRow3.setOrientation(LinearLayout.HORIZONTAL);
        tRow3.setPadding(0, dp(8), 0, 0);
        tRow3.addView(makeActionTile("Play / Pause", "Toggle PC media", C_CARD, false, v -> sendMedia("play_pause")), btnLp(true));
        tRow3.addView(makeActionTile("Dual Mode", "LAN / Online Server", C_CARD, false, v -> switchTab(4)), btnLp(false));
        actionsCard.addView(tRow3);

        col.addView(actionsCard, cardLp());

        // This Phone (Real-Time) structured card
        LinearLayout phoneCard = makeCard(C_CARD, 28);
        phoneCard.addView(makeText("This Phone (Real-Time)", 16, C_NAVY, true));
        phoneModelTxt = addKvRow(phoneCard, "Device", Build.MANUFACTURER + " " + Build.MODEL);
        phoneNetTxt = addKvRow(phoneCard, "Network", "Checking…");
        phoneWifiTxt = addKvRow(phoneCard, "Wi-Fi", "Checking…");
        phoneIpTxt = addKvRow(phoneCard, "Local IP", "Checking…");
        addKvRow(phoneCard, "Client ID", clientId);
        col.addView(phoneCard, cardLp());

        // Discovered PCs (UDP 45821)
        LinearLayout discCard = makeCard(C_CARD, 28);
        discCard.addView(makeText("Nearby PCs (UDP 45821)", 16, C_NAVY, true));
        hubDiscoveredList = new LinearLayout(this);
        hubDiscoveredList.setOrientation(LinearLayout.VERTICAL);
        hubDiscoveredList.setPadding(0, dp(8), 0, 0);
        hubDiscoveredList.addView(makeText("Listening on Wi-Fi LAN (works offline without internet)…", 12, C_MUTED, false));
        discCard.addView(hubDiscoveredList);
        col.addView(discCard, cardLp());

        // Paired Bluetooth Devices (Real)
        LinearLayout btCard = makeCard(C_CARD, 28);
        btCard.addView(makeText("Paired Bluetooth Devices", 16, C_NAVY, true));
        btStatusTxt = makeText("Checking Bluetooth…", 12.5f, C_MUTED, false);
        btStatusTxt.setPadding(0, dp(6), 0, 0);
        btCard.addView(btStatusTxt);
        col.addView(btCard, cardLp());

        sv.addView(col);
        return sv;
    }

    private TextView addMetricBox(LinearLayout row, String label, String initialVal, boolean marginRight) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(12), dp(10), dp(12), dp(10));
        box.setBackground(roundRect(C_CARD, 16, C_BORDER));

        TextView lbl = makeSingleLine(label, 10, C_MUTED, true);
        TextView val = makeSingleLine(initialVal, 13.5f, C_INK, true);
        val.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        val.setPadding(0, dp(3), 0, 0);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val.setAutoSizeTextTypeUniformWithConfiguration(10, 14, 1, TypedValue.COMPLEX_UNIT_SP);
        }
        box.addView(lbl);
        box.addView(val);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        if (marginRight) lp.rightMargin = dp(8);
        row.addView(box, lp);
        return val;
    }

    private LinearLayout makeActionTile(String title, String sub, int bgCol, boolean highlight, View.OnClickListener click) {
        LinearLayout tile = new LinearLayout(this);
        tile.setOrientation(LinearLayout.VERTICAL);
        tile.setPadding(dp(12), dp(12), dp(12), dp(12));
        tile.setBackground(roundRect(bgCol, 16, highlight ? C_BLUE_TILE : C_BORDER));
        TextView t = makeSingleLine(title, 13, C_INK, true);
        TextView s = makeSingleLine(sub, 11, C_MUTED, false);
        s.setPadding(0, dp(2), 0, 0);
        tile.addView(t);
        tile.addView(s);
        tile.setOnClickListener(click);
        return tile;
    }

    private TextView addKvRow(LinearLayout parent, String key, String val) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setPadding(0, dp(6), 0, dp(6));
        TextView k = makeSingleLine(key, 12, C_MUTED, false);
        TextView v = makeSingleLine(val, 12, C_INK, true);
        v.setGravity(Gravity.END);
        row.addView(k, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.75f));
        row.addView(v, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.5f));
        parent.addView(row);
        return v;
    }

    // ==================== TAB 2: LIVE MIRROR ====================

    private View buildMirrorPage() {
        LinearLayout col = makePageColumn();
        LinearLayout headCard = makeCard(C_BLUE_TILE, 16);
        mirrorStatusText = makeText("Waiting for PC screen mirror stream…", 15, C_NAVY, true);
        TextView hint = makeText("Offline LAN/USB: direct local stream. Different network: uses Online Server mode. Extend Display needs a signed Windows IddCx driver.", 12, C_MUTED, false);
        hint.setPadding(0, dp(4), 0, dp(10));
        headCard.addView(mirrorStatusText);
        headCard.addView(hint);
        LinearLayout bRow = new LinearLayout(this);
        bRow.setOrientation(LinearLayout.HORIZONTAL);
        bRow.addView(makeSolidBtn("Save Snapshot", C_PRIMARY, Color.WHITE, v -> saveMirrorSnapshot()), btnLp(true));
        bRow.addView(makeSoftBtn("Clear Screen", v -> clearMirrorView()), btnLp(false));
        headCard.addView(bRow);
        col.addView(headCard, cardLp());

        FrameLayout stage = new FrameLayout(this);
        stage.setBackground(roundRect(Color.parseColor("#0F172A"), 14, C_BORDER));
        mirrorImageView = new ImageView(this);
        mirrorImageView.setScaleType(ImageView.ScaleType.FIT_CENTER);
        stage.addView(mirrorImageView, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        col.addView(stage, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));
        return col;
    }

    // ==================== TAB 3: FILES & CLIPBOARD ====================

    private View buildFilesPage() {
        ScrollView sv = new ScrollView(this);
        LinearLayout col = makePageColumn();

        LinearLayout clipCard = makeCard(C_BLUE_TILE, 16);
        clipCard.addView(makeText("Shared Clipboard", 16, C_NAVY, true));
        clipInput = new EditText(this);
        clipInput.setHint("Paste or type text to send to PC clipboard");
        clipInput.setBackground(roundRect(C_CARD, 10, C_BORDER));
        clipInput.setPadding(dp(12), dp(10), dp(12), dp(10));
        LinearLayout.LayoutParams cip = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        cip.topMargin = dp(8);
        clipCard.addView(clipInput, cip);

        LinearLayout crow = new LinearLayout(this);
        crow.setOrientation(LinearLayout.HORIZONTAL);
        crow.setPadding(0, dp(8), 0, 0);
        crow.addView(makeSolidBtn("Send Clipboard", C_PRIMARY, Color.WHITE, v -> sendPhoneClipboard()), btnLp(true));
        crow.addView(makeSoftBtn("Pull PC Clip", v -> pullPcClipboard()), btnLp(false));
        clipCard.addView(crow);

        clipboardList = new LinearLayout(this);
        clipboardList.setOrientation(LinearLayout.VERTICAL);
        clipboardList.setPadding(0, dp(8), 0, 0);
        clipCard.addView(clipboardList);
        col.addView(clipCard, cardLp());

        LinearLayout fileCard = makeCard(C_CARD, 16);
        fileCard.addView(makeText("Send File (BLAKE3 Verified)", 16, C_NAVY, true));
        filesStatusText = makeText("Send any real file straight to PC Downloads.", 12, C_MUTED, false);
        filesStatusText.setPadding(0, dp(4), 0, dp(10));
        fileCard.addView(filesStatusText);
        fileCard.addView(makeSolidBtn("Pick & Send File to PC", C_PRIMARY, Color.WHITE, v -> pickFileToSend()));
        transfersList = new LinearLayout(this);
        transfersList.setOrientation(LinearLayout.VERTICAL);
        transfersList.setPadding(0, dp(10), 0, 0);
        fileCard.addView(transfersList);
        col.addView(fileCard, cardLp());

        sv.addView(col);
        return sv;
    }

    // ==================== TAB 4: INPUT & AUTOMATION ====================

    private View buildInputPage() {
        ScrollView sv = new ScrollView(this);
        LinearLayout col = makePageColumn();

        LinearLayout typeCard = makeCard(C_BLUE_TILE, 16);
        typeCard.addView(makeText("Type on Windows PC", 16, C_NAVY, true));
        remoteTypeInput = new EditText(this);
        remoteTypeInput.setHint("Text to type on PC (never logged)");
        remoteTypeInput.setBackground(roundRect(C_CARD, 10, C_BORDER));
        remoteTypeInput.setPadding(dp(12), dp(10), dp(12), dp(10));
        LinearLayout.LayoutParams tip = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        tip.topMargin = dp(8);
        typeCard.addView(remoteTypeInput, tip);
        LinearLayout trow = new LinearLayout(this);
        trow.setOrientation(LinearLayout.HORIZONTAL);
        trow.setPadding(0, dp(8), 0, 0);
        trow.addView(makeSolidBtn("Send Text", C_PRIMARY, Color.WHITE, v -> sendRemoteText(false)), btnLp(true));
        trow.addView(makeSolidBtn("Send + Enter", C_NAVY, Color.WHITE, v -> sendRemoteText(true)), btnLp(false));
        typeCard.addView(trow);
        inputStatusText = makeText("", 12, C_MUTED, false);
        inputStatusText.setPadding(0, dp(6), 0, 0);
        typeCard.addView(inputStatusText);
        col.addView(typeCard, cardLp());

        LinearLayout gpCard = makeCard(C_CARD, 16);
        gpCard.addView(makeText("Gamepad Buttons", 16, C_NAVY, true));
        gamepadStatusText = makeText("Live WebSocket stream (ViGEmBus needed for system XInput).", 12, C_MUTED, false);
        gamepadStatusText.setPadding(0, dp(4), 0, dp(8));
        gpCard.addView(gamepadStatusText);
        LinearLayout abxy = new LinearLayout(this);
        abxy.setOrientation(LinearLayout.HORIZONTAL);
        for (String b : new String[]{"A", "B", "X", "Y", "LB", "RB"}) {
            Button btn = makeSoftBtn(b, null);
            btn.setOnTouchListener((v, ev) -> {
                if (ev.getAction() == MotionEvent.ACTION_DOWN) sendGamepadButton(b, true);
                else if (ev.getAction() == MotionEvent.ACTION_UP || ev.getAction() == MotionEvent.ACTION_CANCEL)
                    sendGamepadButton(b, false);
                return false;
            });
            LinearLayout.LayoutParams bl = new LinearLayout.LayoutParams(0, dp(46), 1f);
            bl.rightMargin = dp(4);
            abxy.addView(btn, bl);
        }
        gpCard.addView(abxy);
        col.addView(gpCard, cardLp());

        LinearLayout autoCard = makeCard(C_CARD, 16);
        autoCard.addView(makeText("Automation Rules", 16, C_NAVY, true));
        rulesList = new LinearLayout(this);
        rulesList.setOrientation(LinearLayout.VERTICAL);
        rulesList.setPadding(0, dp(8), 0, 0);
        rulesList.addView(makeText("Connect to PC to load rules.", 12, C_MUTED, false));
        autoCard.addView(rulesList);
        col.addView(autoCard, cardLp());

        sv.addView(col);
        return sv;
    }

    // ==================== TAB 5: DUAL MODE & PAIRING ====================

    private View buildModePairPage() {
        ScrollView sv = new ScrollView(this);
        LinearLayout col = makePageColumn();

        LinearLayout modeCard = makeCard(C_BLUE_TILE, 16);
        modeCard.addView(makeText("Dual Connection Mode", 16, C_NAVY, true));
        modeStatusText = makeText("Choose how O-Konnect-S connects to your PC:", 12, C_MUTED, false);
        modeStatusText.setPadding(0, dp(4), 0, dp(8));
        modeCard.addView(modeStatusText);

        LinearLayout mrow = new LinearLayout(this);
        mrow.setOrientation(LinearLayout.HORIZONTAL);
        btnModeAuto = makeSoftBtn("Auto", v -> setDualMode("auto"));
        btnModeOffline = makeSoftBtn("Offline LAN", v -> setDualMode("offline"));
        btnModeOnline = makeSoftBtn("Online", v -> setDualMode("online"));
        mrow.addView(btnModeAuto, btnLp(true));
        mrow.addView(btnModeOffline, btnLp(true));
        mrow.addView(btnModeOnline, btnLp(false));
        modeCard.addView(mrow);

        remoteUrlInput = new EditText(this);
        remoteUrlInput.setHint("Online PC Server URL (different network)");
        remoteUrlInput.setText(prefs.getString(KEY_REMOTE_URL, ""));
        remoteUrlInput.setBackground(roundRect(C_CARD, 10, C_BORDER));
        remoteUrlInput.setPadding(dp(12), dp(10), dp(12), dp(10));
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        rlp.topMargin = dp(10);
        modeCard.addView(remoteUrlInput, rlp);

        LinearLayout srow = new LinearLayout(this);
        srow.setOrientation(LinearLayout.HORIZONTAL);
        srow.setPadding(0, dp(8), 0, 0);
        srow.addView(makeSolidBtn("Save Server", C_PRIMARY, Color.WHITE, v -> {
            prefs.edit().putString(KEY_REMOTE_URL, remoteUrlInput.getText().toString().trim()).apply();
            probeAndConnect();
        }), btnLp(true));
        srow.addView(makeSolidBtn("USB 127.0.0.1", C_NAVY, Color.WHITE,
                v -> connectToHost("http://127.0.0.1:" + DEFAULT_PORT, "USB Wired")), btnLp(false));
        modeCard.addView(srow);
        col.addView(modeCard, cardLp());
        updateModeButtons();

        LinearLayout pairCard = makeCard(C_CARD, 16);
        pairCard.addView(makeText("Permanent Pairing", 16, C_NAVY, true));
        pairStatusText = makeText("Device ID: " + clientId, 12, C_MUTED, false);
        pairStatusText.setPadding(0, dp(4), 0, dp(8));
        pairCard.addView(pairStatusText);

        pinInput = new EditText(this);
        pinInput.setHint("Enter 6-digit PIN from Windows");
        pinInput.setBackground(roundRect(C_BG, 10, C_BORDER));
        pinInput.setPadding(dp(12), dp(10), dp(12), dp(10));
        pairCard.addView(pinInput);

        sasBoxText = makeText("", 14, C_PRIMARY, true);
        sasBoxText.setPadding(0, dp(8), 0, dp(8));
        pairCard.addView(sasBoxText);

        LinearLayout prow = new LinearLayout(this);
        prow.setOrientation(LinearLayout.HORIZONTAL);
        prow.addView(makeSolidBtn("Join with PIN", C_PRIMARY, Color.WHITE, v -> joinWithPin()), btnLp(true));
        prow.addView(makeSolidBtn("Forget PC", C_ERR_BG, C_ERR, v -> forgetPairedPc()), btnLp(false));
        pairCard.addView(prow);
        col.addView(pairCard, cardLp());

        sv.addView(col);
        return sv;
    }

    private void updateModeButtons() {
        btnModeAuto.setBackground(roundRect("auto".equals(dualMode) ? C_PRIMARY : C_CARD, 10, C_BORDER));
        btnModeAuto.setTextColor("auto".equals(dualMode) ? Color.WHITE : C_NAVY);
        btnModeOffline.setBackground(roundRect("offline".equals(dualMode) ? C_PRIMARY : C_CARD, 10, C_BORDER));
        btnModeOffline.setTextColor("offline".equals(dualMode) ? Color.WHITE : C_NAVY);
        btnModeOnline.setBackground(roundRect("online".equals(dualMode) ? C_PRIMARY : C_CARD, 10, C_BORDER));
        btnModeOnline.setTextColor("online".equals(dualMode) ? Color.WHITE : C_NAVY);
    }

    private void setDualMode(String m) {
        dualMode = m;
        prefs.edit().putString(KEY_MODE, m).apply();
        updateModeButtons();
        modeStatusText.setText("Active mode: " + m.toUpperCase(Locale.US) + ". Re-probing…");
        probeAndConnect();
    }

    // ==================== REAL-TIME STATS & NETWORKING ====================

    private void refreshLocalStats() {
        bg.execute(() -> {
            DeviceStats.Snapshot s = DeviceStats.collect(this);
            ui.post(() -> {
                String bat = s.batteryPct >= 0 ? (s.batteryPct + "%" + (s.charging ? " ⚡" : "")) : "—";
                String wifi = s.wifiLinkMbps > 0
                        ? (s.wifiSsid + " · " + s.wifiLinkMbps + " Mbps")
                        : s.wifiSsid;
                pillBattery.setText(bat);
                phoneModelTxt.setText(s.model + " · " + s.androidVersion);
                phoneNetTxt.setText(s.networkType);
                phoneWifiTxt.setText(wifi);
                phoneIpTxt.setText(s.localIp);
                if (!s.pairedBluetooth.isEmpty()) {
                    StringBuilder sb = new StringBuilder();
                    for (String bt : s.pairedBluetooth) sb.append("• ").append(bt).append("\n");
                    btStatusTxt.setText(sb.toString().trim());
                } else {
                    btStatusTxt.setText(s.bluetoothNote);
                }
            });
        });
    }

    private void startUdpDiscovery() {
        if (udpRunning) return;
        udpRunning = true;
        try {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null && multicastLock == null) {
                multicastLock = wm.createMulticastLock("okonnects_udp");
                multicastLock.setReferenceCounted(false);
                multicastLock.acquire();
            }
        } catch (Exception ignored) {}

        bg.execute(() -> {
            try {
                udpSocket = new DatagramSocket(DISCOVERY_PORT);
                udpSocket.setBroadcast(true);
                byte[] buf = new byte[2048];
                while (udpRunning) {
                    DatagramPacket pkt = new DatagramPacket(buf, buf.length);
                    udpSocket.receive(pkt);
                    String raw = new String(pkt.getData(), 0, pkt.getLength(), StandardCharsets.UTF_8);
                    JSONObject obj = new JSONObject(raw);
                    if (!"OCONNECT-BEACON-V1".equals(obj.optString("magic"))) continue;
                    String ip = pkt.getAddress().getHostAddress();
                    int port = obj.optInt("port", DEFAULT_PORT);
                    String name = obj.optString("display_name", "PC");
                    String url = "http://" + ip + ":" + port;
                    boolean isNew = !discoveredPcs.containsKey(url);
                    discoveredPcs.put(url, name);
                    if (isNew) {
                        ui.post(() -> {
                            renderDiscoveredPcs();
                            if (activeBaseUrl == null && !"online".equals(dualMode)) {
                                connectToHost(url, "Offline LAN");
                            }
                        });
                    }
                }
            } catch (Exception ignored) {
            } finally {
                udpRunning = false;
            }
        });
    }

    private void renderDiscoveredPcs() {
        hubDiscoveredList.removeAllViews();
        if (discoveredPcs.isEmpty()) {
            hubDiscoveredList.addView(makeText("No UDP beacons heard yet. Ensure same Wi-Fi/hotspot.", 12, C_MUTED, false));
            return;
        }
        for (Map.Entry<String, String> e : discoveredPcs.entrySet()) {
            String url = e.getKey();
            String name = e.getValue();
            Button b = makeSolidBtn(name + " · " + url.replace("http://", ""), C_BLUE_TILE, C_NAVY,
                    v -> connectToHost(url, "Offline LAN"));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = dp(6);
            hubDiscoveredList.addView(b, lp);
        }
    }

    private void startAutoConnectLoop() {
        probeAndConnect();
        ui.postDelayed(new Runnable() {
            @Override
            public void run() {
                if (wsClient != null && wsClient.isConnected()) {
                    lastPingSentMs = System.currentTimeMillis();
                    wsClient.sendText("{\"type\":\"ping\",\"ts\":" + lastPingSentMs + "}");
                } else {
                    probeAndConnect();
                }
                refreshLocalStats();
                ui.postDelayed(this, 5000);
            }
        }, 5000);
    }

    private void probeAndConnect() {
        bg.execute(() -> {
            if (!"online".equals(dualMode)) {
                if (isPortOpen("127.0.0.1", DEFAULT_PORT, 350)) {
                    ui.post(() -> connectToHost("http://127.0.0.1:" + DEFAULT_PORT, "USB Wired"));
                    return;
                }
                String savedLan = prefs.getString(KEY_LAN_URL, null);
                if (savedLan != null && isUrlReachable(savedLan, 700)) {
                    ui.post(() -> connectToHost(savedLan, "Offline LAN"));
                    return;
                }
                for (String url : discoveredPcs.keySet()) {
                    if (isUrlReachable(url, 700)) {
                        ui.post(() -> connectToHost(url, "Offline LAN"));
                        return;
                    }
                }
            }
            if (!"offline".equals(dualMode)) {
                String remote = prefs.getString(KEY_REMOTE_URL, "").trim();
                if (!remote.isEmpty()) {
                    if (!remote.startsWith("http")) remote = "http://" + remote;
                    String token = prefs.getString(KEY_AUTH_TOKEN, "");
                    if (verifyRemoteServerAuth(remote, clientId, token)) {
                        final String rUrl = remote;
                        ui.post(() -> connectToHost(rUrl, "Online Server"));
                        return;
                    }
                }
            }
            ui.post(() -> {
                setModePill("● Offline", C_ERR_BG, C_ERR);
                readinessPill.setText("Offline");
            });
        });
    }

    private boolean verifyRemoteServerAuth(String baseUrl, String devId, String token) {
        try {
            String url = baseUrl.replaceAll("/+$", "") + "/api/remote/auth-check?device_id=" + devId + "&token=" + token;
            HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(1500);
            c.setReadTimeout(1500);
            return c.getResponseCode() == 200;
        } catch (Exception e) {
            return false;
        }
    }

    private void connectToHost(String baseUrl, String routeLabel) {
        activeBaseUrl = baseUrl.replaceAll("/+$", "");
        activeRouteLabel = routeLabel;
        if (routeLabel.contains("LAN")) prefs.edit().putString(KEY_LAN_URL, activeBaseUrl).apply();
        int bgCol = routeLabel.contains("Online") ? C_WARN_BG : C_OK_BG;
        int fgCol = routeLabel.contains("Online") ? C_WARN : C_OK;
        setModePill("● " + routeLabel, bgCol, fgCol);
        readinessPill.setText("Ready");
        fetchHostStatus();
        loadTransfers();
        loadClipboard();
        loadRules();
        connectWebSocket(activeBaseUrl);
    }

    private void connectWebSocket(String baseUrl) {
        if (wsClient != null) wsClient.close();
        String wsUrl = baseUrl.replaceFirst("^https://", "wss://").replaceFirst("^http://", "ws://")
                + "/ws?device_id=" + clientId;
        wsClient = new WsClient(wsUrl, new WsClient.Listener() {
            @Override
            public void onOpen() {
                lastPingSentMs = System.currentTimeMillis();
                wsClient.sendText("{\"type\":\"ping\",\"ts\":" + lastPingSentMs + "}");
                DeviceStats.Snapshot s = DeviceStats.collect(MainActivity.this);
                try {
                    JSONObject hello = new JSONObject();
                    hello.put("type", "hello_peer");
                    hello.put("device_id", clientId);
                    hello.put("route", activeRouteLabel);
                    if (s.batteryPct >= 0) hello.put("battery_pct", s.batteryPct);
                    hello.put("charging", s.charging);
                    if (lastPingRttMs >= 0) hello.put("ping_ms", lastPingRttMs);
                    wsClient.sendText(hello.toString());
                } catch (Exception ignored) {}
            }

            @Override
            public void onMessage(String text) {
                try {
                    JSONObject msg = new JSONObject(text);
                    String type = msg.optString("type");
                    switch (type) {
                        case "pong":
                            if (lastPingSentMs > 0) {
                                lastPingRttMs = Math.max(1, System.currentTimeMillis() - lastPingSentMs);
                                final String p = lastPingRttMs + " ms";
                                ui.post(() -> {
                                    rttBadge.setText(p);
                                    pillPing.setText(p);
                                });
                            }
                            break;
                        case "telemetry":
                            JSONObject t = msg.optJSONObject("telemetry");
                            if (t != null) ui.post(() -> renderPcTelemetry(t));
                            break;
                        case "mirror_frame":
                            handleMirrorFrame(msg);
                            break;
                        case "mirror_stopped":
                            ui.post(MainActivity.this::clearMirrorView);
                            break;
                        case "device_paired":
                            if (clientId.equals(msg.optString("device_id"))) {
                                String tok = msg.optString("auth_token", "");
                                if (!tok.isEmpty()) prefs.edit().putString(KEY_AUTH_TOKEN, tok).apply();
                                ui.post(() -> {
                                    sasBoxText.setText("Permanently paired! Remote token saved.");
                                    Toast.makeText(MainActivity.this, "Permanently paired!", Toast.LENGTH_LONG).show();
                                });
                            }
                            break;
                        case "clipboard_meta":
                            ui.post(MainActivity.this::loadClipboard);
                            break;
                        case "ring":
                            ui.post(() -> {
                                Vibrator v = (Vibrator) getSystemService(Context.VIBRATOR_SERVICE);
                                if (v != null) v.vibrate(400);
                                Toast.makeText(MainActivity.this, "Ring: " + msg.optString("message"), Toast.LENGTH_LONG).show();
                            });
                            break;
                        case "notification":
                            ui.post(() -> Toast.makeText(MainActivity.this,
                                    msg.optString("title") + ": " + msg.optString("body"), Toast.LENGTH_SHORT).show());
                            break;
                    }
                } catch (Exception ignored) {}
            }

            @Override
            public void onClose(String reason) {
                ui.post(() -> setModePill("● Offline", C_ERR_BG, C_ERR));
            }
        });
        wsClient.connect();
    }

    private void handleMirrorFrame(JSONObject msg) {
        String dataUrl = msg.optString("data", "");
        int idx = dataUrl.indexOf(",");
        if (idx < 0) return;
        byte[] bytes = Base64.decode(dataUrl.substring(idx + 1), Base64.DEFAULT);
        Bitmap bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.length);
        if (bmp == null) return;
        if (mirrorStartMs == 0) mirrorStartMs = System.currentTimeMillis();
        mirrorFrameCount++;
        double secs = Math.max(0.2, (System.currentTimeMillis() - mirrorStartMs) / 1000.0);
        String stat = String.format(Locale.US, "LIVE %dx%d · %.1f fps (%s)",
                msg.optInt("w", bmp.getWidth()), msg.optInt("h", bmp.getHeight()),
                mirrorFrameCount / secs, activeRouteLabel);
        lastMirrorBitmap = bmp;
        ui.post(() -> {
            if (currentTab != 1) switchTab(1);
            mirrorImageView.setImageBitmap(bmp);
            mirrorStatusText.setText(stat);
        });
    }

    private void clearMirrorView() {
        mirrorImageView.setImageDrawable(null);
        mirrorFrameCount = 0;
        mirrorStartMs = 0;
        mirrorStatusText.setText("PC stopped mirroring.");
    }

    private void saveMirrorSnapshot() {
        if (lastMirrorBitmap == null) {
            Toast.makeText(this, "No mirror frame yet.", Toast.LENGTH_SHORT).show();
            return;
        }
        try {
            String path = MediaStore.Images.Media.insertImage(
                    getContentResolver(), lastMirrorBitmap, "O-Konnect-S-" + System.currentTimeMillis(), "Mirror snapshot");
            Toast.makeText(this, path != null ? "Snapshot saved to Gallery!" : "Save failed.", Toast.LENGTH_SHORT).show();
        } catch (Exception e) {
            Toast.makeText(this, "Snapshot error: " + e.getMessage(), Toast.LENGTH_SHORT).show();
        }
    }

    // ==================== PC API CALLS ====================

    private void fetchHostStatus() {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                String json = httpGet(activeBaseUrl + "/api/status");
                JSONObject obj = new JSONObject(json);
                JSONObject id = obj.optJSONObject("identity");
                JSONObject t = obj.optJSONObject("telemetry");
                if (id != null) {
                    prefs.edit()
                            .putString(KEY_PAIRED_HOST_ID, id.optString("device_id"))
                            .putString(KEY_PAIRED_HOST_NAME, id.optString("display_name"))
                            .apply();
                }
                if (t != null) ui.post(() -> renderPcTelemetry(t));
            } catch (Exception ignored) {}
        });
    }

    private void renderPcTelemetry(JSONObject t) {
        heroHostName.setText(t.optString("host_name", "PC"));
        heroHostMeta.setText(t.optString("os_name", "Windows") + " · " + t.optString("primary_ip", "?") + ":" + t.optInt("port", DEFAULT_PORT));
        pillCpu.setText(String.format(Locale.US, "%.1f%%", t.optDouble("cpu_usage_pct", 0)));
        pillRam.setText(String.format(Locale.US, "%.1f/%.1f GB", t.optDouble("ram_used_gb", 0), t.optDouble("ram_total_gb", 0)));
        if (lastPingRttMs >= 0) {
            String p = lastPingRttMs + " ms";
            rttBadge.setText(p);
            pillPing.setText(p);
        }
    }

    private void runAction(String actionId) {
        if (activeBaseUrl == null) { Toast.makeText(this, "Not connected to PC", Toast.LENGTH_SHORT).show(); return; }
        bg.execute(() -> {
            try {
                JSONObject b = new JSONObject();
                b.put("action_id", actionId);
                JSONObject r = new JSONObject(httpPost(activeBaseUrl + "/api/automation/run-action", b.toString()));
                ui.post(() -> Toast.makeText(this, r.optString("message", "Done"), Toast.LENGTH_SHORT).show());
            } catch (Exception e) {
                ui.post(() -> Toast.makeText(this, "Action failed: " + e.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    private void sendMedia(String action) {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                httpPost(activeBaseUrl + "/api/media/action", "{\"action\":\"" + action + "\"}");
            } catch (Exception ignored) {}
        });
    }

    private void sendPhoneClipboard() {
        String text = clipInput.getText().toString();
        if (text.isEmpty()) {
            ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null && cm.hasPrimaryClip() && cm.getPrimaryClip().getItemCount() > 0) {
                CharSequence cs = cm.getPrimaryClip().getItemAt(0).coerceToText(this);
                if (cs != null) text = cs.toString();
            }
        }
        if (text.isEmpty()) {
            Toast.makeText(this, "Clipboard is empty.", Toast.LENGTH_SHORT).show();
            return;
        }
        final String payload = text;
        if (activeBaseUrl == null) { Toast.makeText(this, "Not connected to PC", Toast.LENGTH_SHORT).show(); return; }
        bg.execute(() -> {
            try {
                JSONObject b = new JSONObject();
                b.put("origin_device_id", clientId);
                b.put("origin_name", Build.MODEL);
                b.put("text", payload);
                b.put("write_os", true);
                httpPost(activeBaseUrl + "/api/clipboard", b.toString());
                ui.post(() -> {
                    clipInput.setText("");
                    Toast.makeText(this, "Sent to Windows clipboard!", Toast.LENGTH_SHORT).show();
                    loadClipboard();
                });
            } catch (Exception e) {
                ui.post(() -> Toast.makeText(this, "Clipboard error: " + e.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    private void pullPcClipboard() {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                JSONObject r = new JSONObject(httpPost(activeBaseUrl + "/api/clipboard/pull-os", "{}"));
                if (r.optBoolean("ok")) {
                    JSONObject meta = r.optJSONObject("meta");
                    if (meta != null) fetchAndCopyClip(meta.optString("op_id"));
                }
                ui.post(this::loadClipboard);
            } catch (Exception ignored) {}
        });
    }

    private void fetchAndCopyClip(String opId) {
        bg.execute(() -> {
            try {
                JSONObject r = new JSONObject(httpGet(activeBaseUrl + "/api/clipboard/" + opId + "/payload"));
                String txt = r.optString("text", "");
                ui.post(() -> {
                    ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                    if (cm != null) {
                        cm.setPrimaryClip(ClipData.newPlainText("O-Konnect-S", txt));
                        Toast.makeText(this, "Copied to phone clipboard!", Toast.LENGTH_SHORT).show();
                    }
                });
            } catch (Exception ignored) {}
        });
    }

    private void loadClipboard() {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                JSONArray arr = new JSONArray(httpGet(activeBaseUrl + "/api/clipboard"));
                ui.post(() -> {
                    clipboardList.removeAllViews();
                    for (int i = 0; i < Math.min(arr.length(), 8); i++) {
                        JSONObject c = arr.optJSONObject(i);
                        if (c == null) continue;
                        String opId = c.optString("op_id");
                        Button b = makeSoftBtn(c.optString("preview") + " · Copy", v -> fetchAndCopyClip(opId));
                        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
                        lp.topMargin = dp(6);
                        clipboardList.addView(b, lp);
                    }
                });
            } catch (Exception ignored) {}
        });
    }

    private void pickFileToSend() {
        if (activeBaseUrl == null) { Toast.makeText(this, "Connect to PC first", Toast.LENGTH_SHORT).show(); return; }
        Intent i = new Intent(Intent.ACTION_GET_CONTENT);
        i.setType("*/*");
        startActivityForResult(Intent.createChooser(i, "Select file to send to PC"), REQ_PICK_FILE);
    }

    private void uploadUri(Uri uri) {
        bg.execute(() -> {
            try {
                String fname = "phone-file.bin";
                try (Cursor cur = getContentResolver().query(uri, null, null, null, null)) {
                    if (cur != null && cur.moveToFirst()) {
                        int idx = cur.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                        if (idx >= 0) fname = cur.getString(idx);
                    }
                }
                String boundary = "----OKonnectS" + System.currentTimeMillis();
                HttpURLConnection conn = (HttpURLConnection) new URL(activeBaseUrl + "/api/transfers/upload").openConnection();
                conn.setRequestMethod("POST");
                conn.setDoOutput(true);
                conn.setRequestProperty("Content-Type", "multipart/form-data; boundary=" + boundary);
                try (OutputStream os = conn.getOutputStream(); InputStream is = getContentResolver().openInputStream(uri)) {
                    os.write(("--" + boundary + "\r\nContent-Disposition: form-data; name=\"peer_id\"\r\n\r\n" + clientId + "\r\n").getBytes(StandardCharsets.UTF_8));
                    os.write(("--" + boundary + "\r\nContent-Disposition: form-data; name=\"peer_name\"\r\n\r\n" + Build.MODEL + "\r\n").getBytes(StandardCharsets.UTF_8));
                    os.write(("--" + boundary + "\r\nContent-Disposition: form-data; name=\"file\"; filename=\"" + fname + "\"\r\nContent-Type: application/octet-stream\r\n\r\n").getBytes(StandardCharsets.UTF_8));
                    byte[] buf = new byte[16384];
                    int n;
                    while ((n = is.read(buf)) > 0) os.write(buf, 0, n);
                    os.write(("\r\n--" + boundary + "--\r\n").getBytes(StandardCharsets.UTF_8));
                }
                int code = conn.getResponseCode();
                ui.post(() -> {
                    filesStatusText.setText(code == 200 ? "Sent & BLAKE3-verified on PC!" : "Upload failed HTTP " + code);
                    loadTransfers();
                });
            } catch (Exception e) {
                ui.post(() -> filesStatusText.setText("Upload error: " + e.getMessage()));
            }
        });
    }

    private void loadTransfers() {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                JSONArray arr = new JSONArray(httpGet(activeBaseUrl + "/api/transfers"));
                ui.post(() -> {
                    transfersList.removeAllViews();
                    for (int i = 0; i < Math.min(arr.length(), 10); i++) {
                        JSONObject t = arr.optJSONObject(i);
                        if (t == null) continue;
                        TextView tv = makeText("• " + t.optString("filename") + " · " + t.optLong("total_bytes") + " B · " + t.optString("status"), 12, C_INK, false);
                        tv.setPadding(0, dp(4), 0, dp(4));
                        transfersList.addView(tv);
                    }
                });
            } catch (Exception ignored) {}
        });
    }

    private void sendRemoteText(boolean enter) {
        String txt = remoteTypeInput.getText().toString();
        if (txt.isEmpty() || activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                JSONObject b = new JSONObject();
                b.put("text", txt);
                b.put("press_enter", enter);
                b.put("peer_id", clientId);
                httpPost(activeBaseUrl + "/api/input/text", b.toString());
                ui.post(() -> {
                    remoteTypeInput.setText("");
                    inputStatusText.setText("Accepted by PC input helper.");
                });
            } catch (Exception e) {
                ui.post(() -> inputStatusText.setText("Typing failed: " + e.getMessage()));
            }
        });
    }

    private void sendGamepadButton(String name, boolean pressed) {
        if (wsClient == null || !wsClient.isConnected()) return;
        try {
            JSONObject g = new JSONObject();
            g.put("type", "gamepad");
            g.put("peer_id", clientId);
            g.put("left_x", 0);
            g.put("left_y", 0);
            g.put("right_x", 0);
            g.put("right_y", 0);
            g.put("lt", "LT".equals(name) && pressed ? 1 : 0);
            g.put("rt", "RT".equals(name) && pressed ? 1 : 0);
            JSONArray btns = new JSONArray();
            if (pressed) btns.put(name);
            g.put("buttons", btns);
            g.put("deadzone", 0.08);
            g.put("polling_hz", 60);
            g.put("updated_at", "");
            wsClient.sendText(g.toString());
        } catch (Exception ignored) {}
    }

    private void loadRules() {
        if (activeBaseUrl == null) return;
        bg.execute(() -> {
            try {
                JSONArray arr = new JSONArray(httpGet(activeBaseUrl + "/api/automation/rules"));
                ui.post(() -> {
                    rulesList.removeAllViews();
                    for (int i = 0; i < arr.length(); i++) {
                        JSONObject r = arr.optJSONObject(i);
                        if (r == null) continue;
                        String id = r.optString("rule_id");
                        Button b = makeSoftBtn("▶ " + r.optString("name"), v -> bg.execute(() -> {
                            try {
                                httpPost(activeBaseUrl + "/api/automation/rules/" + id + "/run", "{}");
                                ui.post(() -> Toast.makeText(this, "Ran: " + r.optString("name"), Toast.LENGTH_SHORT).show());
                            } catch (Exception ignored) {}
                        }));
                        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
                        lp.bottomMargin = dp(6);
                        rulesList.addView(b, lp);
                    }
                });
            } catch (Exception ignored) {}
        });
    }

    private void joinWithPin() {
        String pin = pinInput.getText().toString().trim();
        if (pin.isEmpty() || activeBaseUrl == null) {
            Toast.makeText(this, "Connect to PC & enter 6-digit PIN", Toast.LENGTH_SHORT).show();
            return;
        }
        bg.execute(() -> {
            try {
                byte[] n = new byte[16];
                new SecureRandom().nextBytes(n);
                JSONObject b = new JSONObject();
                b.put("pin_code", pin);
                b.put("peer_id", clientId);
                b.put("peer_name", Build.MANUFACTURER + " " + Build.MODEL);
                b.put("peer_type", "android");
                b.put("peer_public_key_hex", clientPkHex);
                b.put("peer_nonce", bytesToHex(n));
                JSONObject r = new JSONObject(httpPost(activeBaseUrl + "/api/pairing/join", b.toString()));
                ui.post(() -> sasBoxText.setText(r.optBoolean("ok")
                        ? "SAS CODE: " + r.optString("sas_code") + "\nConfirm on Windows PC!"
                        : r.optString("error", "Pairing failed")));
            } catch (Exception e) {
                ui.post(() -> sasBoxText.setText("Error: " + e.getMessage()));
            }
        });
    }

    private void forgetPairedPc() {
        prefs.edit().remove(KEY_AUTH_TOKEN).remove(KEY_PAIRED_HOST_ID).remove(KEY_LAN_URL).apply();
        sasBoxText.setText("Local trust cleared.");
        Toast.makeText(this, "Cleared paired PC info.", Toast.LENGTH_SHORT).show();
    }

    private void handleShareIntent(Intent intent) {
        if (intent != null && Intent.ACTION_SEND.equals(intent.getAction()) && "text/plain".equals(intent.getType())) {
            String txt = intent.getStringExtra(Intent.EXTRA_TEXT);
            if (txt != null && !txt.isEmpty()) {
                clipInput.setText(txt);
                switchTab(2);
                if (activeBaseUrl != null) sendPhoneClipboard();
            }
        }
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_PICK_FILE && res == RESULT_OK && data != null && data.getData() != null) {
            uploadUri(data.getData());
        }
    }

    // ==================== HTTP & STYLE HELPERS ====================

    private boolean isPortOpen(String host, int port, int timeoutMs) {
        try (Socket s = new Socket()) {
            s.connect(new InetSocketAddress(host, port), timeoutMs);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    private boolean isUrlReachable(String baseUrl, int timeoutMs) {
        try {
            URL u = new URL(baseUrl);
            int p = u.getPort() > 0 ? u.getPort() : ("https".equalsIgnoreCase(u.getProtocol()) ? 443 : 80);
            return isPortOpen(u.getHost(), p, timeoutMs);
        } catch (Exception e) {
            return false;
        }
    }

    private String httpGet(String url) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(3000);
        c.setReadTimeout(4000);
        try (BufferedReader br = new BufferedReader(new InputStreamReader(c.getInputStream(), StandardCharsets.UTF_8))) {
            StringBuilder sb = new StringBuilder();
            String line;
            while ((line = br.readLine()) != null) sb.append(line);
            return sb.toString();
        }
    }

    private String httpPost(String url, String jsonBody) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setRequestMethod("POST");
        c.setConnectTimeout(3000);
        c.setReadTimeout(5000);
        c.setDoOutput(true);
        c.setRequestProperty("Content-Type", "application/json");
        try (OutputStream os = c.getOutputStream()) {
            os.write(jsonBody.getBytes(StandardCharsets.UTF_8));
        }
        InputStream is = c.getResponseCode() >= 400 ? c.getErrorStream() : c.getInputStream();
        try (BufferedReader br = new BufferedReader(new InputStreamReader(is, StandardCharsets.UTF_8))) {
            StringBuilder sb = new StringBuilder();
            String line;
            while ((line = br.readLine()) != null) sb.append(line);
            return sb.toString();
        }
    }

    private void setModePill(String text, int bgCol, int fgCol) {
        modePill.setText(text);
        modePill.setTextColor(fgCol);
        modePill.setBackground(roundRect(bgCol, 999, Color.TRANSPARENT));
    }

    private LinearLayout makePageColumn() {
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(dp(16), dp(4), dp(16), dp(18));
        return col;
    }

    private LinearLayout makeCard(int bgCol, int radius) {
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL);
        c.setPadding(dp(16), dp(14), dp(16), dp(14));
        c.setBackground(roundRect(bgCol, radius, C_BORDER));
        return c;
    }

    private LinearLayout.LayoutParams cardLp() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = dp(12);
        return lp;
    }

    private LinearLayout.LayoutParams btnLp(boolean marginRight) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, dp(42), 1f);
        if (marginRight) lp.rightMargin = dp(8);
        return lp;
    }

    private TextView makeSingleLine(String t, float sp, int col, boolean bold) {
        TextView tv = makeText(t, sp, col, bold);
        tv.setSingleLine(true);
        tv.setMaxLines(1);
        tv.setEllipsize(android.text.TextUtils.TruncateAt.END);
        tv.setIncludeFontPadding(false);
        return tv;
    }

    private TextView makeText(String t, float sp, int col, boolean bold) {
        TextView tv = new TextView(this);
        tv.setText(t);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(col);
        if (bold) tv.setTypeface(null, Typeface.BOLD);
        return tv;
    }

    private TextView makePill(String t, int bgCol, int fgCol) {
        TextView tv = makeSingleLine(t, 11.5f, fgCol, true);
        tv.setPadding(dp(11), dp(5), dp(11), dp(5));
        tv.setBackground(roundRect(bgCol, 999, Color.TRANSPARENT));
        return tv;
    }

    private Button makeSolidBtn(String label, int bgCol, int fgCol, View.OnClickListener click) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setSingleLine(true);
        b.setMaxLines(1);
        b.setEllipsize(android.text.TextUtils.TruncateAt.END);
        b.setIncludeFontPadding(false);
        b.setMinHeight(dp(40));
        b.setMinimumHeight(dp(40));
        b.setPadding(dp(12), dp(6), dp(12), dp(6));
        b.setTextColor(fgCol);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        b.setTypeface(null, Typeface.BOLD);
        b.setBackground(roundRect(bgCol, 999, Color.TRANSPARENT));
        if (click != null) b.setOnClickListener(click);
        return b;
    }

    private Button makeSoftBtn(String label, View.OnClickListener click) {
        Button b = makeSolidBtn(label, C_PILL_BG, C_INK, click);
        b.setBackground(roundRect(C_PILL_BG, 999, Color.TRANSPARENT));
        return b;
    }

    private GradientDrawable roundRect(int fill, int radiusDp, int stroke) {
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadius(dp(radiusDp));
        if (stroke != Color.TRANSPARENT) gd.setStroke(dp(1), stroke);
        return gd;
    }

    private GradientDrawable gradientCard(int startCol, int endCol, int radiusDp, int stroke) {
        GradientDrawable gd = new GradientDrawable(
                GradientDrawable.Orientation.TL_BR, new int[]{startCol, endCol});
        gd.setCornerRadius(dp(radiusDp));
        gd.setStroke(dp(1), stroke);
        return gd;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private static String bytesToHex(byte[] b) {
        StringBuilder sb = new StringBuilder();
        for (byte x : b) sb.append(String.format("%02x", x));
        return sb.toString();
    }

    @Override
    protected void onDestroy() {
        udpRunning = false;
        if (wsClient != null) wsClient.close();
        if (udpSocket != null) { try { udpSocket.close(); } catch (Exception ignored) {} }
        if (multicastLock != null && multicastLock.isHeld()) { try { multicastLock.release(); } catch (Exception ignored) {} }
        bg.shutdownNow();
        super.onDestroy();
    }
}
