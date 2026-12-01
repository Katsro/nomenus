package astl.nomenus.game;

import android.app.Application;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;

/**
 * 决定这次进程加载哪一份 native 库。
 *
 * 顺序：私有目录里热更下来的 `libgame.so`（仅 debug）→ 退回 APK 里的 `libnomenus`。
 * 已加载的 .so 卸不掉，所以热更的语义是「下次启动换一份」，不是原地替换。
 */
public class App extends Application {

    static final String HOT_LIB = "libgame.so";
    static boolean nativeReady;

    @Override
    public void onCreate() {
        super.onCreate();

        if (BuildConfig.DEBUG) {
            File hot = new File(getFilesDir(), HOT_LIB);
            if (looksLikeElf(hot)) {
                try {
                    System.load(hot.getAbsolutePath());
                    nativeReady = true;
                    android.util.Log.i("nomenus", "loaded hot lib " + hot.length() + " bytes");
                } catch (Throwable e) {
                    android.util.Log.e("nomenus", "hot lib rejected: " + e);
                }
            }
        }

        if (!nativeReady) {
            System.loadLibrary("nomenus");
            nativeReady = true;
        }
    }

    /** 只看 ELF 魔数与长度：更深的校验在 Rust 侧，这里只需挡住明显不是库的文件。 */
    private static boolean looksLikeElf(File f) {
        if (!f.isFile() || f.length() < 4096) {
            return false;
        }
        try (FileInputStream in = new FileInputStream(f)) {
            byte[] m = new byte[4];
            if (in.read(m) != 4) {
                return false;
            }
            return m[0] == 0x7F && m[1] == 'E' && m[2] == 'L' && m[3] == 'F';
        } catch (IOException e) {
            return false;
        }
    }
}
