package com.okonnects.app;

import android.util.Base64;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;

import javax.net.ssl.SSLSocketFactory;

/**
 * Pure-Java lightweight RFC 6455 WebSocket client (zero third-party dependencies).
 * Works over offline LAN (ws://), USB adb reverse (ws://127.0.0.1), and online remote (wss:// or ws://).
 */
public class WsClient {

    public interface Listener {
        void onOpen();
        void onMessage(String text);
        void onClose(String reason);
    }

    private final URI uri;
    private final Listener listener;
    private Socket socket;
    private OutputStream out;
    private volatile boolean running = false;
    private final Object writeLock = new Object();
    private final SecureRandom rng = new SecureRandom();

    public WsClient(String url, Listener listener) {
        this.uri = URI.create(url);
        this.listener = listener;
    }

    public boolean isConnected() {
        return running && socket != null && !socket.isClosed();
    }

    public void connect() {
        running = true;
        new Thread(() -> {
            try {
                boolean tls = "wss".equalsIgnoreCase(uri.getScheme());
                String host = uri.getHost();
                int port = uri.getPort();
                if (port <= 0) port = tls ? 443 : 80;
                String path = uri.getRawPath();
                if (path == null || path.isEmpty()) path = "/";
                if (uri.getRawQuery() != null) path += "?" + uri.getRawQuery();

                if (tls) {
                    socket = SSLSocketFactory.getDefault().createSocket();
                    socket.connect(new InetSocketAddress(host, port), 4500);
                } else {
                    socket = new Socket();
                    socket.connect(new InetSocketAddress(host, port), 3500);
                }
                socket.setTcpNoDelay(true);
                out = socket.getOutputStream();
                InputStream rawIn = new BufferedInputStream(socket.getInputStream(), 65536);

                byte[] keyBytes = new byte[16];
                rng.nextBytes(keyBytes);
                String wsKey = Base64.encodeToString(keyBytes, Base64.NO_WRAP);

                String req = "GET " + path + " HTTP/1.1\r\n"
                        + "Host: " + host + ":" + port + "\r\n"
                        + "Upgrade: websocket\r\n"
                        + "Connection: Upgrade\r\n"
                        + "Sec-WebSocket-Key: " + wsKey + "\r\n"
                        + "Sec-WebSocket-Version: 13\r\n\r\n";
                out.write(req.getBytes(StandardCharsets.US_ASCII));
                out.flush();

                // Read HTTP 101 response headers
                ByteArrayOutputStream hdrBuf = new ByteArrayOutputStream();
                int prev = 0, curr;
                int state = 0;
                while ((curr = rawIn.read()) != -1) {
                    hdrBuf.write(curr);
                    if (state == 0 && curr == '\r') state = 1;
                    else if (state == 1 && curr == '\n') state = 2;
                    else if (state == 2 && curr == '\r') state = 3;
                    else if (state == 3 && curr == '\n') break;
                    else state = (curr == '\r') ? 1 : 0;
                    prev = curr;
                }
                String hdr = hdrBuf.toString("US-ASCII");
                if (!hdr.contains("101")) {
                    throw new Exception("Handshake rejected: " + hdr.split("\r\n")[0]);
                }

                listener.onOpen();
                DataInputStream dis = new DataInputStream(rawIn);
                ByteArrayOutputStream fragBuf = new ByteArrayOutputStream();

                while (running) {
                    int b1 = dis.readUnsignedByte();
                    int b2 = dis.readUnsignedByte();
                    boolean fin = (b1 & 0x80) != 0;
                    int opcode = b1 & 0x0F;
                    boolean masked = (b2 & 0x80) != 0;
                    long len = b2 & 0x7F;
                    if (len == 126) {
                        len = dis.readUnsignedShort();
                    } else if (len == 127) {
                        len = dis.readLong();
                    }
                    byte[] mask = null;
                    if (masked) {
                        mask = new byte[4];
                        dis.readFully(mask);
                    }
                    if (len > 10 * 1024 * 1024) {
                        throw new Exception("Frame too large");
                    }
                    byte[] payload = new byte[(int) len];
                    dis.readFully(payload);
                    if (masked && mask != null) {
                        for (int i = 0; i < payload.length; i++) {
                            payload[i] ^= mask[i & 3];
                        }
                    }

                    if (opcode == 0x8) { // Close
                        break;
                    } else if (opcode == 0x9) { // Ping -> Pong
                        sendFrame(0xA, payload);
                    } else if (opcode == 0x1 || opcode == 0x0) { // Text or continuation
                        fragBuf.write(payload);
                        if (fin) {
                            String txt = fragBuf.toString("UTF-8");
                            fragBuf.reset();
                            listener.onMessage(txt);
                        }
                    }
                }
            } catch (Exception e) {
                if (running) listener.onClose(e.getMessage() != null ? e.getMessage() : "disconnected");
            } finally {
                closeInternal();
            }
        }, "oconnects-ws").start();
    }

    public void sendText(String text) {
        if (!running || out == null) return;
        new Thread(() -> sendFrame(0x1, text.getBytes(StandardCharsets.UTF_8))).start();
    }

    private void sendFrame(int opcode, byte[] payload) {
        synchronized (writeLock) {
            try {
                if (out == null || !running) return;
                out.write(0x80 | opcode);
                int len = payload.length;
                if (len <= 125) {
                    out.write(0x80 | len);
                } else if (len <= 65535) {
                    out.write(0x80 | 126);
                    out.write((len >> 8) & 0xFF);
                    out.write(len & 0xFF);
                } else {
                    out.write(0x80 | 127);
                    for (int i = 7; i >= 0; i--) {
                        out.write((len >> (8 * i)) & 0xFF);
                    }
                }
                byte[] mask = new byte[4];
                rng.nextBytes(mask);
                out.write(mask);
                byte[] masked = new byte[len];
                for (int i = 0; i < len; i++) {
                    masked[i] = (byte) (payload[i] ^ mask[i & 3]);
                }
                out.write(masked);
                out.flush();
            } catch (Exception e) {
                close();
            }
        }
    }

    public void close() {
        running = false;
        closeInternal();
    }

    private void closeInternal() {
        running = false;
        try { if (socket != null) socket.close(); } catch (Exception ignored) {}
        socket = null;
        out = null;
    }
}
