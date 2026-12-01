package astl.nomenus.game;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;

/**
 * 本地读数服务器：只绑 127.0.0.1，不对外。
 *
 * GET  /readout  取走环形缓冲里的日志（取走即清空）
 * POST /cmd      把请求体当一行 nomilis 执行
 * GET  /ping     探活
 *
 * 用裸 Socket 手写最小 HTTP，不引依赖。
 */
public final class DebugServer {

    public static final int PORT = 7431;

    private static volatile boolean running;

    private DebugServer() {
    }

    public static void start() {
        if (running) {
            return;
        }
        running = true;
        Thread t = new Thread(DebugServer::accept, "debug-http");
        t.setDaemon(true);
        t.start();
    }

    private static void accept() {
        try (ServerSocket ss = new ServerSocket(PORT, 8, InetAddress.getByName("127.0.0.1"))) {
            while (true) {
                try (Socket s = ss.accept()) {
                    handle(s);
                } catch (IOException ignored) {
                    // 单个连接出错不影响服务，继续 accept
                }
            }
        } catch (IOException e) {
            android.util.Log.e("nomenus", "debug server: " + e);
        }
    }

    private static void handle(Socket s) throws IOException {
        s.setSoTimeout(2000);
        BufferedReader in = new BufferedReader(
                new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));

        String req = in.readLine();
        if (req == null) {
            return;
        }

        int len = 0;
        String line;
        while ((line = in.readLine()) != null && !line.isEmpty()) {
            String lower = line.toLowerCase();
            if (lower.startsWith("content-length:")) {
                try {
                    len = Integer.parseInt(line.substring(15).trim());
                } catch (NumberFormatException ignored) {
                    len = 0;
                }
            }
        }

        String body = "";
        if (len > 0) {
            char[] buf = new char[len];
            int off = 0;
            while (off < len) {
                int r = in.read(buf, off, len - off);
                if (r < 0) {
                    break;
                }
                off += r;
            }
            body = new String(buf, 0, off);
        }

        String[] parts = req.split(" ");
        String method = parts.length > 0 ? parts[0] : "";
        String path = parts.length > 1 ? parts[1] : "/";

        int code = 200;
        String payload;
        if (path.startsWith("/readout")) {
            payload = MainActivity.nativeTakeReadouts();
        } else if (path.startsWith("/cmd") && "POST".equals(method)) {
            payload = MainActivity.nativeRunLine(body.trim());
        } else if (path.startsWith("/ping")) {
            payload = "nomenus alive\n";
        } else {
            code = 404;
            payload = "no such path\n";
        }

        byte[] b = payload.getBytes(StandardCharsets.UTF_8);
        OutputStream out = s.getOutputStream();
        String head = "HTTP/1.1 " + code + " OK\r\n"
                + "Content-Type: text/plain; charset=utf-8\r\n"
                + "Content-Length: " + b.length + "\r\n"
                + "Connection: close\r\n\r\n";
        out.write(head.getBytes(StandardCharsets.US_ASCII));
        out.write(b);
        out.flush();
    }
}
