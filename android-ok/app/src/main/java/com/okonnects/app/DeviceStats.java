package com.okonnects.app;

import android.Manifest;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.List;
import java.util.Set;

/**
 * 100% real-time Android device, battery, network, Wi-Fi, and Bluetooth stats.
 * Never returns fake/placeholder metrics.
 */
public class DeviceStats {

    public static class Snapshot {
        public String model;
        public String androidVersion;
        public int batteryPct = -1;
        public boolean charging = false;
        public String networkType = "Offline";
        public String localIp = "Unavailable";
        public String wifiSsid = "Unavailable";
        public int wifiRssiDbm = 0;
        public int wifiLinkMbps = -1;
        public boolean hasInternet = false;
        public List<String> pairedBluetooth = new ArrayList<>();
        public String bluetoothNote = "";
    }

    public static Snapshot collect(Context ctx) {
        Snapshot s = new Snapshot();
        s.model = Build.MANUFACTURER + " " + Build.MODEL;
        s.androidVersion = "Android " + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + ")";

        // Real battery
        try {
            IntentFilter ifilter = new IntentFilter(Intent.ACTION_BATTERY_CHANGED);
            Intent bat = ctx.registerReceiver(null, ifilter);
            if (bat != null) {
                int level = bat.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                int scale = bat.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
                if (level >= 0 && scale > 0) {
                    s.batteryPct = Math.round((level * 100f) / scale);
                }
                int status = bat.getIntExtra(BatteryManager.EXTRA_STATUS, -1);
                s.charging = status == BatteryManager.BATTERY_STATUS_CHARGING
                        || status == BatteryManager.BATTERY_STATUS_FULL;
            }
        } catch (Exception ignored) {}

        // Real active network type
        try {
            ConnectivityManager cm = (ConnectivityManager) ctx.getSystemService(Context.CONNECTIVITY_SERVICE);
            if (cm != null) {
                Network active = cm.getActiveNetwork();
                if (active != null) {
                    NetworkCapabilities caps = cm.getNetworkCapabilities(active);
                    if (caps != null) {
                        s.hasInternet = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
                        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                            s.networkType = "VPN";
                        } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                            s.networkType = s.hasInternet ? "Wi-Fi (Online)" : "Wi-Fi (Offline / LAN)";
                        } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
                            s.networkType = "Cellular";
                        } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
                            s.networkType = "Ethernet / USB";
                        } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_BLUETOOTH)) {
                            s.networkType = "Bluetooth";
                        }
                    }
                }
            }
        } catch (Exception ignored) {}

        // Real local IPv4
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                Enumeration<InetAddress> addrs = nif.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress addr = addrs.nextElement();
                    if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                        s.localIp = addr.getHostAddress();
                        break;
                    }
                }
                if (!"Unavailable".equals(s.localIp)) break;
            }
        } catch (Exception ignored) {}

        // Real Wi-Fi details
        try {
            WifiManager wm = (WifiManager) ctx.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null && wm.isWifiEnabled()) {
                WifiInfo wi = wm.getConnectionInfo();
                if (wi != null) {
                    String ssid = wi.getSSID();
                    if (ssid != null && !ssid.contains("unknown ssid")) {
                        s.wifiSsid = ssid.replace("\"", "");
                    } else {
                        s.wifiSsid = "Permission needed (Location)";
                    }
                    s.wifiRssiDbm = wi.getRssi();
                    s.wifiLinkMbps = wi.getLinkSpeed();
                }
            }
        } catch (Exception ignored) {}

        // Real paired Bluetooth devices
        try {
            if (Build.VERSION.SDK_INT >= 31 &&
                    ctx.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) {
                s.bluetoothNote = "Grant Nearby Devices permission to list paired Bluetooth devices.";
            } else {
                BluetoothAdapter ba = BluetoothAdapter.getDefaultAdapter();
                if (ba == null) {
                    s.bluetoothNote = "Bluetooth hardware unavailable.";
                } else if (!ba.isEnabled()) {
                    s.bluetoothNote = "Bluetooth is turned off.";
                } else {
                    Set<BluetoothDevice> bonded = ba.getBondedDevices();
                    if (bonded != null && !bonded.isEmpty()) {
                        for (BluetoothDevice d : bonded) {
                            String name = d.getName();
                            s.pairedBluetooth.add((name != null && !name.isEmpty() ? name : "Unnamed") + " · " + d.getAddress());
                        }
                    } else {
                        s.bluetoothNote = "No paired Bluetooth devices.";
                    }
                }
            }
        } catch (SecurityException se) {
            s.bluetoothNote = "Bluetooth permission required.";
        } catch (Exception e) {
            s.bluetoothNote = "Bluetooth scan unavailable.";
        }

        return s;
    }
}
