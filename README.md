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

### 3. 触摸（`nativePointer`）

`SurfaceView` 接 `MotionEvent`，按指针 id 逐根转给 Rust：

| MotionEvent | 转成 |
|---|---|
| `ACTION_DOWN` / `POINTER_DOWN` / `MOVE` | 对每个 pointer 调 `nativePointer(id, x, y, true)` |
| `ACTION_UP` / `POINTER_UP` | 只对离开的那根调 `nativePointer(id, x, y, false)` |
| `ACTION_CANCEL` | `nativeClearPointers()` |

Rust 侧是一张 `Vec<Pointer>`（`Mutex` 保护），最多 16 个。渲染线程每帧
拷进实例缓冲，一个指针画一个圆。

坐标直接用 View 像素，和 Swapchain 像素一一对应 —— 因为 SurfaceView
铺满整屏，没有额外的缩放或偏移。

## 绘制：实例化一个四边形

圆不是几何体，是**一个四边形 + 片元着色器里 `length(local) > 1` 就 discard**：

```
顶点缓冲：6 个角点，覆盖 [-1,1]²      （binding 0, VERTEX 速率）
实例缓冲：每指 4 个 f32 (x, y, 半径, 0) （binding 1, INSTANCE 速率）
push constant：vec2 屏幕像素尺寸
顶点着色器：px = center + corner * radius → NDC
片元着色器：d = length(corner); discard if d>1; alpha = 1-smoothstep(0.9,1,d)
```

所以一次 `cmd_draw(6, pointer_count)` 就画完所有手指，GPU 侧没有
per-circle 的 draw call。

半径写死在 `src/lib.rs` 的 `TOUCH_RADIUS = 32.0`（像素）。

### 改着色器

```
glslangValidator -V shaders/touch.vert -o shaders/touch.vert.spv
glslangValidator -V shaders/touch.frag -o shaders/touch.frag.spv
```

`.spv` 提交进仓库，`include_bytes!` 直接编进 `.so`，CI 不需要装 glslang。

## JNI 契约

| Java | Rust |
|---|---|
| `nativeSurfaceCreated(Surface, int w, int h)` | 起渲染线程，建 Vulkan 上下文 |
| `nativeSurfaceChanged(int w, int h)` | 发 `Resize`，重建交换链 |
| `nativeSurfaceDestroyed()` | 发 `Quit`，join 线程，释放窗口 |
| `nativeSafeAreaChanged(t,l,b,r)` | 存进 `SAFE_AREA`，渲染层随时可读 |
| `nativePointer(id,x,y,down)` | 按下/移动/抬起，写进 `TOUCH` 表 |
| `nativeClearPointers()` | 清空（CANCEL / 切后台） |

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

深色底 + 每个按住的手指一个 32px 的金色半透明圆，多指同时有效。
