package astl.nomenus.game;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.MotionEvent;
import android.view.SurfaceView;
import android.view.View;
import android.widget.FrameLayout;

/**
 * 唯一的宿主职责：铺一个全屏 SurfaceView，把 Surface 交给 Rust。
 * 这里不创建任何 EGL / Vulkan 上下文，渲染全部在 Rust(ash) 侧完成。
 *
 * 窗口层面的整屏、刘海、安全区都委托给 {@link Host}。
 */
public class MainActivity extends Activity implements SurfaceHolder.Callback, Host.SafeArea {

    private SurfaceView surfaceView;
    private Ui ui;

    // ---- Rust 侧入口 ----
    private static native void nativeSurfaceCreated(Surface surface, int width, int height);

    private static native void nativeSurfaceChanged(int width, int height);

    private static native void nativeSurfaceDestroyed();

    /** 安全区变化：px，top/left/bottom/right。 */
    private static native void nativeSafeAreaChanged(int top, int left, int bottom, int right);

    /** 一根手指按下/移动（down=true）或抬起（down=false）。坐标是 Surface 像素。 */
    private static native void nativePointer(int id, float x, float y, boolean down);

    /** 全部手指丢失（ACTION_CANCEL / 切后台）。 */
    private static native void nativeClearPointers();

    /** 私有目录，`/so` 热更落盘用。 */
    private static native void nativeSetPaths(String filesDir);

    /** 收一批字节，交给 Rust 处理，返回要写回去的字节。协议由 Rust 认识。 */
    static native byte[] nativeServe(byte[] request);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        Host.applyFullscreen(this);

        nativeSetPaths(getFilesDir().getAbsolutePath());
        if (BuildConfig.DEBUG) {
            DebugServer.start();
            startForegroundService(new Intent(this, KeepAlive.class));
        }

        surfaceView = new SurfaceView(this);
        surfaceView.getHolder().addCallback(this);

        FrameLayout stage = new FrameLayout(this);
        stage.addView(surfaceView, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        ui = new Ui(this);
        stage.addView(ui.root(), new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        setContentView(stage);
        Host.installSafeAreaListener(stage, this);

        // 只有 HUD 页面时触摸才往下走
        surfaceView.setOnTouchListener(this::onTouch);

        // 状态栏被系统临时拉出来后，回到沉浸模式
        getWindow().getDecorView().setOnSystemUiVisibilityChangeListener(
                visibility -> {
                    if ((visibility & View.SYSTEM_UI_FLAG_FULLSCREEN) == 0) {
                        Host.applyFullscreen(this);
                    }
                });
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            Host.applyFullscreen(this);
        }
    }

    // ---- 触摸 ----

    /**
     * 多指：ACTION_MOVE 一次性带上所有指针，逐根上报；抬起只报离开的那根。
     */
    private boolean onTouch(View v, MotionEvent e) {
        if (ui != null && !ui.gameInput()) {
            return false;
        }
        switch (e.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_POINTER_DOWN:
            case MotionEvent.ACTION_MOVE: {
                final int n = e.getPointerCount();
                for (int i = 0; i < n; i++) {
                    nativePointer(e.getPointerId(i), e.getX(i), e.getY(i), true);
                }
                break;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP: {
                final int i = e.getActionIndex();
                nativePointer(e.getPointerId(i), e.getX(i), e.getY(i), false);
                break;
            }
            case MotionEvent.ACTION_CANCEL: {
                nativeClearPointers();
                break;
            }
        }
        return true;
    }

    // ---- Host.SafeArea ----

    @Override
    public void onSafeAreaChanged(int top, int left, int bottom, int right) {
        nativeSafeAreaChanged(top, left, bottom, right);
    }

    // ---- SurfaceHolder.Callback ----

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        Surface s = holder.getSurface();
        if (s != null && s.isValid()) {
            nativeSurfaceCreated(s, surfaceView.getWidth(), surfaceView.getHeight());
        }
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        nativeSurfaceChanged(width, height);
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        nativeSurfaceDestroyed();
    }

    @Override
    protected void onPause() {
        super.onPause();
        nativeSurfaceDestroyed();
    }
}
