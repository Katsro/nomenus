# nomenus

Android 上最小的「宿主 + Rust/Vulkan」样板：**Java 只给一块全屏 Surface，
其余全部在 Rust 侧用 [ash](https://crates.io/crates/ash) 完成。**

## 结构

```
android/app/src/main/java/com/nomenus/MainActivity.java
    SurfaceView（全屏）→ SurfaceHolder.Callback → JNI
src/lib.rs
    Java_com_nomenus_MainActivity_nativeSurfaceCreated(Surface, w, h)
      ├─ ANativeWindow_fromSurface  → 原生窗口指针
      ├─ vkCreateAndroidSurfaceKHR  → VkSurfaceKHR
      ├─ 选物理设备 / 队列族（图形 + 呈现）
      ├─ 建 device、swapchain、render pass、framebuffer
      └─ 渲染线程：acquire → 清屏 → submit → present
```

Java 侧不打游戏循环、不碰 EGL、不建 Vulkan 上下文，只负责三件事：
把 Surface 交出去、尺寸变化时通知、销毁时收尸。

## 宿主接口

宿主壳只提供两样东西：**一块铺满物理屏幕的 Surface**，和**安全区**。

### 1. 整屏（`Host.applyFullscreen`）

```java
window.addFlags(FLAG_FULLSCREEN);
decor.setSystemUiVisibility(IMMERSIVE_STICKY
    | LAYOUT_STABLE | LAYOUT_HIDE_NAVIGATION | LAYOUT_FULLSCREEN
    | HIDE_NAVIGATION | FULLSCREEN);
```

关键是第三段：`layoutInDisplayCutoutMode`
- API 30+ → `LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS`
- API 28/29 → `LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES`

少了它，Surface 只铺到「安全区」边界，刘海两侧会是黑边。

### 2. 安全区（`Host.SafeArea`）

Surface 铺到刘海下面以后，画面有一块会被物理挖掉。宿主把这块量出来，
通过接口回调交给 Rust：

```java
public interface SafeArea {
    void onSafeAreaChanged(int top, int left, int bottom, int right);
}
```

MainActivity 实现它并转发到 JNI：

| 方向 | 通道 |
|---|---|
| Java → Rust | `nativeSafeAreaChanged(t, l, b, r)` |
| Rust 侧读取 | `nomenus::safe_area() -> (i32, i32, i32, i32)` |

`systemBars | displayCutout` 的 insets 求和（API 30+），低版本对
`DisplayCutout` 的各条 safeInset 取 `max`。

## JNI 契约

| Java | Rust |
|---|---|
| `nativeSurfaceCreated(Surface, int w, int h)` | 起渲染线程，建 Vulkan 上下文 |
| `nativeSurfaceChanged(int w, int h)` | 发 `Resize`，重建交换链 |
| `nativeSurfaceDestroyed()` | 发 `Quit`，join 线程，释放窗口 |
| `nativeSafeAreaChanged(t,l,b,r)` | 存进 `SAFE_AREA`，渲染层随时可读 |

`nativeSurfaceDestroyed` 会等渲染线程退出后才返回 —— SurfaceHolder 的
约定是回调返回前窗口仍有效，所以顺序不能反。

## 构建

CI 里跑（[.github/workflows/android.yml](.github/workflows/android.yml)）：

```bash
cargo ndk -t arm64-v8a -t armeabi-v7a \
  -o android/app/src/main/jniLibs build --release
cd android && ./gradlew assembleDebug
```

产物：`android/app/build/outputs/apk/debug/app-debug.apk`

## 现在能看到的

屏幕是被 Vulkan 清出来的、随时间渐变的全屏颜色，60fps。没有三角形、
没有着色器 —— 这一版只验证 Surface 到上屏的链路。

下一步可选：加一个顶点缓冲画三角形、把渲染循环改成 `Choreographer`
驱动、或者接 `SurfaceView` 之外的外接纹理。
