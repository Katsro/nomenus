package astl.nomenus.game;

import android.app.Activity;
import android.os.Build;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;

/**
 * 宿主壳对 Rust 的完整控制面。
 *
 * 这里只做一件 Java 才能做的事：把窗口撑到物理屏幕边界（含刘海/挖孔），
 * 并把「被挖掉的那块」量出来告诉 Rust —— 渲染本身不碰。
 */
public final class Host {

    /** 安全区（屏幕被刘海/状态栏吃掉的部分），单位 px。 */
    public interface SafeArea {
        void onSafeAreaChanged(int top, int left, int bottom, int right);
    }

    private Host() {
    }

    /**
     * 铺满整块屏幕：状态栏/导航栏透明覆盖，内容延伸到刘海区域。
     * API 30+ 用 ALWAYS，28/29 用 SHORT_EDGES。
     */
    public static void applyFullscreen(Activity activity) {
        Window window = activity.getWindow();

        window.addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        View decor = window.getDecorView();
        decor.setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_FULLSCREEN);

        applyCutoutMode(window);
    }

    /** 刘海区域也要被 Surface 盖住，否则游戏画面会在屏幕中间留一条黑边。 */
    private static void applyCutoutMode(Window window) {
        WindowManager.LayoutParams lp = window.getAttributes();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            lp.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            lp.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        } else {
            return;
        }
        window.setAttributes(lp);
    }

    /**
     * 把安全区变化接到回调上。
     *
     * Surface 现在铺到了刘海下面，Rust 必须知道哪一块不能放 UI，
     * 否则血条/按钮会被挖孔挡住。
     */
    public static void installSafeAreaListener(View root, SafeArea cb) {
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            int top = 0, left = 0, bottom = 0, right = 0;

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                android.graphics.Insets bars =
                        insets.getInsets(WindowInsets.Type.systemBars()
                                | WindowInsets.Type.displayCutout());
                top = bars.top;
                left = bars.left;
                bottom = bars.bottom;
                right = bars.right;
            } else {
                top = insets.getSystemWindowInsetTop();
                left = insets.getSystemWindowInsetLeft();
                bottom = insets.getSystemWindowInsetBottom();
                right = insets.getSystemWindowInsetRight();
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    android.view.DisplayCutout cut = insets.getDisplayCutout();
                    if (cut != null) {
                        top = Math.max(top, cut.getSafeInsetTop());
                        left = Math.max(left, cut.getSafeInsetLeft());
                        bottom = Math.max(bottom, cut.getSafeInsetBottom());
                        right = Math.max(right, cut.getSafeInsetRight());
                    }
                }
            }

            cb.onSafeAreaChanged(top, left, bottom, right);
            return insets;
        });
        root.requestApplyInsets();
    }
}
