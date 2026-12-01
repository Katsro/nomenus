package com.nomenus;

import android.app.Activity;
import android.os.Bundle;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;

/**
 * 唯一的宿主职责：铺一个全屏 SurfaceView，把 Surface 交给 Rust。
 * 这里不创建任何 EGL / Vulkan 上下文，渲染全部在 Rust(ash) 侧完成。
 *
 * 窗口层面的整屏、刘海、安全区都委托给 {@link Host}。
 */
public class MainActivity extends Activity implements SurfaceHolder.Callback, Host.SafeArea {

    static {
        System.loadLibrary("nomenus");
    }

    private SurfaceView surfaceView;

    // ---- Rust 侧入口 ----
    private static native void nativeSurfaceCreated(Surface surface, int width, int height);

    private static native void nativeSurfaceChanged(int width, int height);

    private static native void nativeSurfaceDestroyed();

    /** 安全区变化：px，top/left/bottom/right。 */
    private static native void nativeSafeAreaChanged(int top, int left, int bottom, int right);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        Host.applyFullscreen(this);

        surfaceView = new SurfaceView(this);
        surfaceView.getHolder().addCallback(this);

        setContentView(surfaceView);
        Host.installSafeAreaListener(surfaceView, this);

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
