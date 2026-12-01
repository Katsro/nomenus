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

## 绘制：一个四边形 + SDF

所有 UI 都是同一个实例化四边形，形状在片元着色器里用有符号距离裁出来：

```
顶点缓冲：6 个角点 [-1,1]²                  (binding 0, VERTEX)
实例缓冲：每实例 8 个 f32                    (binding 1, INSTANCE)
          a_shape = (x, y, 半径px, 类型)
          a_extra = (方向x, 方向y, 幅度, 保留)
push constant：vec2 屏幕像素
```

类型 0 = 实心圆（触点 / 摇杆边缘点），类型 1 = 摇杆环。

### 摇杆（照搬 TALY 的 Lua 画法）

Lua 那边是 `drawArc` 画一条几乎整圈的弧、再用 `drawPoint` 画边缘点：

```lua
a0 = atan2(v1[2], v1[1])            -- 拖动角度
p.setAlpha(a1 * 128)                -- 幅度越小越淡
c.drawArc(r0, r1, a0 + a1*40, 360 - a1*80, false, width = 30 - a1*15)
c.drawPoint(v0 + v1*80, width = 80 - a1*30)
```

Rust 侧等价实现（`shaders/ui.frag`）：

```glsl
float mid  = 80.0;                 // 弧半径
float halfw = stroke * 0.5;        // stroke = 30 - 15*mag
float sdf = (abs(delta) >= h)
    ? abs(d_px - R) - halfw                      // 环带
    : min(length(p-e1), length(p-e2)) - halfw;   // 圆头端帽
float a = (1.0 - smoothstep(-aa, aa, sdf)) * (mag * 0.502);
```

尺寸全部用**像素**，和 Lua 对齐：

| 元素 | Lua | Rust |
|---|---|---|
| 弧半径 | `v0 ± 80` | 80 px |
| 描边 | `30 - a1*15` | 同 |
| 边缘点直径 | `80 - a1*30` | 半径 40→25 |
| 透明度 | `setAlpha(a1*128)` | `mag * 128/255` |
| 缺口 | `360 - a1*80` 扫角 | 半角 `40° × mag` |
| 抗锯齿 | Canvas 默认 1px | `fwidth` 1px（不做柔化） |
| 端帽 `Cap.ROUND` | 弧两端是圆头 | 缺口内改用「到两端点的距离 − 半描边」 |

### 手指分配

| 落点 | 行为 |
|---|---|
| 左半屏，左摇杆空闲 | 开启左摇杆（移动） |
| 右半屏，右摇杆空闲 | 开启右摇杆（视角） |
| 摇杆已占用 | 该手指变成 32px 触点圆 |

摇杆方向做指数平滑 `cur += (target - cur) * 0.35`，对应 Lua 的
`t:mix(e, 0.8)`。渲染代码通过 `nomenus::joystick(i) -> (f32, f32)`
读当前方向，长度 ∈ [0,1]。

### 坐标系

Vulkan 的 NDC **y 向下为正**（framebuffer 原点左上，`y_ndc = -1` 是屏幕顶部），
和 OpenGL / Android Canvas 相反。顶点着色器里像素 y 直接乘加，不能写
`1.0 - y`，否则整个画面上下翻转（对称的图形看不出来，带方向的手势会立刻暴露）。

另一种做法是把 viewport 高度设成负数（Vulkan 1.1 核心，无需扩展），
数学上等价；这里选改着色器，少一个隐式约定。

### 改着色器

```
glslangValidator -V shaders/ui.vert -o shaders/ui.vert.spv
glslangValidator -V shaders/ui.frag -o shaders/ui.frag.spv
```

`.spv` 提交进仓库，`include_bytes!` 直接编进 `.so`，CI 不需要装 glslang。

## 文字

字体是 **Cozette 6×13**（MIT，见 [THIRD_PARTY.md](THIRD_PARTY.md)），
ASCII 32–126 已经转成 1bpp 位图数组放在 `src/cozette.rs`：

```rust
pub static GLYPHS: [[u8; 13]; 95];   // 每个 u8 的 bit0..5 = 一行 6 列
```

渲染时**不需要纹理**：每个亮点直接生成一个像素大小的矩形实例，
复用同一个管线（kind = 3）。一行 30 个字大约 500 个实例，
一次 `cmd_draw` 就画完，开销可以忽略。

```rust
push_text(&mut inst, "NOMENUS", 20.0, top, 3.0, color);
```

`scale` 是整数倍（1/2/3…），非整数会让像素错位。行高 = `13 * scale`。

## 版本号

每次构建由 CI 生成，写进 `build.gradle`：

```
VERSION_CODE = github.run_number                 -- 单调递增
VERSION_NAME = 1.<run_number>.<yyyyMMddHHmm>
```

`versionCode` 只增不减，否则覆盖安装会被 `INSTALL_FAILED_VERSION_DOWNGRADE`
拒掉。产物按版本命名：`nomenus-1.42.202612010945.apk`。

## 构建

CI 里跑（[.github/workflows/android.yml](.github/workflows/android.yml)）：

```bash
cargo ndk -t arm64-v8a -t armeabi-v7a \
  -o android/app/src/main/jniLibs build --release
cd android && ./gradlew assembleDebug
```

产物：`android/app/build/outputs/apk/debug/app-debug.apk`

## 现在能看到的

深色底，左半屏按下出现移动摇杆、右半屏出现视角摇杆（带缺口的白环 +
边缘点），第三根手指落在别处会画一个 32px 的金色圆点。

左上角是 Cozette 渲染的文字：`NOMENUS` 标题、`COZETTE 6X13`、
以及实时的 `FPS nn  TOUCH n`。
