# nomenus

Android 上的 Vulkan 体素游戏宿主。**Java 提供四样东西：全屏 Surface、安全区、触摸事件、原生 UI 页面栈**，
其余（实例、交换链、管线、渲染循环、脚本）全在 Rust + ash。包名 `astl.nomenus.game`。

这份文件只写行为规范与不变量。目录树、文件清单、代码现状住在注释里 —— 写在这里的事实会过期。

## 硬规矩

- **用户当面的要求是最高准则**。与这份文件、记忆、惯例冲突时，按他当下说的做，并顺手把冲突的旧规矩改掉。
- **按他给的步子一步步来，不擅作主张**。觉得哪里不合理就摊开说、由他定，不顺手「我觉得对」也改掉。
- **注释只写现状**：不变量、顺序要求、魔数的单位与含义、为什么单开一支。不写日期，不写「改动前」，
  不写已删东西的墓碑，不复述代码已经写明的事。
- **注释里的中文只进注释**。程序说出口的一切（屏幕上的字、日志、报错）一律 ASCII。
- **一份信息只留一个规范表示**：同一个数只留一个名字。
- **开发不管向前兼容**：不留分支、不写兼容层、不留别名。
- **行动先行**：能动手的立刻动手；数值问题不口算，查代码或写脚本取真数。

## 构建 / 验收

本机没有 Android 工具链，**出包只能走 GitHub Actions ⇒ 推送就是构建**。

- 改完 Rust/Java/着色器：`cargo check` 过一遍 → commit → push → `gh run watch <id>`
- 失败了先看 `gh run view <id> --log-failed`，不要猜
- 改着色器要重编 SPIR-V：`glslangValidator -V shaders/ui.vert -o shaders/ui.vert.spv`（`.spv` 进仓库）
- **视觉验收归用户**：不自己截图、不自己读图。改完只报版本号和改了哪几处，停下让他看
- 汇报三条：run 结论 / APK 版本号与路径 / 改了哪几个文件

## 不变量（违反必炸）

- **包名与 JNI 符号必须同时改**：`astl.nomenus.game` ⇄ `Java_astl_nomenus_game_MainActivity_*`。
  只改一处，APK 装得上、一碰触摸就 `UnsatisfiedLinkError`。
- **签名密钥固定**：`android/nomenus.keystore`（PKCS12，别名 `nomenus`）。换钥匙 ⇒ 覆盖安装报签名冲突，
  已装用户必须卸载重装。
- **versionCode 只能增**：CI 用 `github.run_number`。降级安装会被系统直接拒。
- **Vulkan 的 NDC 是 y 向下为正**：像素 y 直接 `2y/h - 1`，绝不能写 `1 - ...`（那是 GL 口径，画面上下翻转）。
- **横屏靠合成器转，缓冲是竖的**：真机 `currentTransform = ROTATE_90`，交换链与帧缓冲按
  `1272x2800` 建，内容的逻辑坐标仍是横屏 `2800x1272`。顶点着色器按 `ROT` 把逻辑坐标转进缓冲
  （`1` = 顺时针 90°）。**只改着色器不够**，尺寸也必须一起交换，否则按错误尺寸光栅化。
  运行期可用调试通道 `nomenus.rot(n)` 切映射（0 原样 / 1 顺 90 / 2 逆 90 / 3 转置）。
- **坐标口径只有一份**：触摸坐标 = Surface 像素 = 着色器里的像素。不引入第二个单位（dp/density 已删除）。
- **脚本是 Lua（5.4，vendored）**，扩展名 `.lua`。沙箱是白名单：`_ENV` 只有
  `math`/`string`/`table`/少量基函数和 `nomenus` 表；写全局直接报错；单次执行 50 ms 预算。
- **脚本只注册数据、不改世界**：`nomenus.tile{}` / `nomenus.light{}` 收表、校验、交给 Rust；
  帧循环内绝不调用 Lua。
- **世界 xz 在 65536 格回绕**（4096 块 × 16 格），y 不回绕。块号打包 `x12 | y4 | z12`。
  任何「世界坐标相减」都必须先绕到最近的一向，否则跨回绕点会差出 65520。
  渲染与光照一律先换成**相机相对**坐标再进 f32。
- **宿主壳不做逻辑**：Java 只搬字节/坐标/生命周期/画页面，协议、路由、脚本、世界状态全在 Rust。
  UI 只管「显示哪一页」和「触摸要不要往下传」，不做任何游戏判断。
  本地读数服务器就是例子 —— Java 收一批字节交给 `nativeServe`，Python 侧看到的 HTTP 由 Rust 认。
- **按钮只认上升沿**：`ACTION_MOVE` 会带同一个 id 重复报按下，靠 `pointer_known(id)` 区分
  「新按下」与「还在拖」，否则每动一下就重触发一次。
- **实例 kind 是封闭枚举**：`0` 实心圆 / `1` 摇杆弧 / `2` 摇杆头 / `3` 文字矩形。
  加新类型要同时改 `shaders/ui.frag` 与 Rust 侧的实例组装。

## 已知的坑

- `android-actions/setup-android@v3` 会去装已下架的 `tools` 包 ⇒ 别用，直接调 runner 自带 SDK
- `sdkmanager` 不在 `PATH`，要 `find` 出绝对路径再写进 `$GITHUB_PATH`
- Gradle 里 `versionCode (...) ` 不加 `=` 会被 Groovy 当方法调用 ⇒ `Value is null`
- 每次构建都是干净 runner，默认 debug keystore 每次都不同 ⇒ 必须显式 `signingConfig`
- `cargo ndk` 只产出 `.so`，APK 由 Gradle 装配；`jniLibs` 不进版本库
- **装完新 APK 要清热更库**：启动顺序是「`filesDir/libgame.so` 优先」，旧热更库会盖掉新包里的代码。
  先 `DELETE /so` 或直接 `hotpush` 到同一版本，否则你会对着旧 .so 调试而毫无察觉
- 读数服务器单批转发上限 16 MiB、空闲 200ms 即认为收完；传大文件必须带 `X-Len`，
  否则可能被悄悄截断（`.so` 被截断后 `System.load` 会失败并静默退回自带库）

## git

- 一次可工作的改动一次提交。主题行写「做了什么」，正文写「为什么」。
- 推送即触发构建；纯文档改动不触发（workflow 里的 `paths-ignore`）。
