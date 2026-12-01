package astl.nomenus.game;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;

/**
 * 本地端口转发：只绑 127.0.0.1，把收到的字节原样交给 Rust，再把 Rust 的回包写回去。
 *
 * 这里不解析协议、不认识路径、不做路由 —— 那是 Rust 的事。
 * 「一次请求」按空闲 50ms 或 64 KiB 封顶判定，与协议无关。
 */
public final class DebugServer {

    public static final int PORT = 7431;

    private static final int IDLE_MS = 200;
    private static final int MAX_BYTES = 16 << 20;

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
                    serve(s);
                } catch (IOException ignored) {
                    // 单条连接出错不影响服务
                }
            }
        } catch (IOException e) {
            android.util.Log.e("nomenus", "debug server: " + e);
        }
    }

    private static void serve(Socket s) throws IOException {
        s.setSoTimeout(IDLE_MS);
        InputStream in = s.getInputStream();
        ByteArrayOutputStream buf = new ByteArrayOutputStream();

        byte[] chunk = new byte[4096];
        try {
            while (buf.size() < MAX_BYTES) {
                int n = in.read(chunk);
                if (n < 0) {
                    break;
                }
                buf.write(chunk, 0, n);
            }
        } catch (SocketTimeoutException idle) {
            // 空闲即认为这一批字节收完了
        }

        if (buf.size() == 0) {
            return;
        }

        byte[] resp = MainActivity.nativeServe(buf.toByteArray());
        if (resp == null) {
            return;
        }
        OutputStream out = s.getOutputStream();
        out.write(resp);
        out.flush();
    }
}
