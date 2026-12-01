# 计划书 01：移植 eubuleus 的 nomilis 脚本层

状态：第 1、2 步完成（2026-12-01 起持续更新）；第 3 步起待做。
目标：nomenus 有自己的 `.nls` 脚本层，语法与 eubuleus 一致，能力只覆盖 nomenus 现有的东西。

## 一、目标与非目标

**要**：词法、翻译器、签名表、解释器、名字表、管子、存档打印这七件结构完整搬过来，
语法 100% 兼容 nomilis，以后加指令只加表行 + 一个 match 臂。

**不要**：模型、体素、genrule、实体/关节、粒子介质、多语言表、58 格 cfg。
这些是 eubuleus 的世界观，nomenus 现在一样都没有。搬过来就是 228 行表里 200 行是死的。

## 二、与 eubuleus 的差异

| 维度 | eubuleus | nomenus |
|---|---|---|
| 世界 | 128³ 块环，y 128 块 | **单层高**：xz 无限，y 只有视觉挤出 |
| 相机 | 透视，逐像素主射线 | **正交俯视**，射线方向是常量 |
| 平台 | Windows 桌面，stdin 控制台 | Android，无 stdin，事件来自触摸/DNA |
| 文件 | `std::fs` 直连 | **经 Java 宿主**：公共存档目录 + 私有 config |
| 线程 | 读线程 + 主线程 | Java UI 线程 + 逻辑线程 + 渲染线程 |

## 三、模块划分

```
src/script/
  lexer.rs       153 行  原样搬（只认空白/字符串/括号/注释）
  signatures.rs  ~230 行  机制照搬，表内容改成 nomenus 的 20-30 行
  translator.rs  ~600 行  骨架照搬，去掉 model/voxel/genrule 分支
  executor.rs    ~500 行  骨架照搬，去掉实体/粒子/语言分支
  book.rs        ~200 行  名字铸造，照搬
  tube.rs         66 行  四条有界通道，照搬
  disk.rs        ~250 行  打印器 + 解析器共用同一张表，照搬
  mod.rs          ——     boot 脚本 + 入口
```

## 四、数据结构（保留原样）

```rust
pub struct Code { pub inst: Vec<Inst>, pub top: Vec<u32> }
pub struct Inst { pub lit: Vec<u32>, pub call: Vec<Call>, pub row: u16 }
```

一份树形 IR，顶层顺序执行，嵌套靠 `call` 里的下标。**不要改成字节码**——
23 条指令的树遍历已经够快，改字节码等于把翻译器重写一遍。

签名表保持 `Row { cmd, name, sig }` 的形态，`Sig { ret, rc, slots, bits }` 同时喂：

- 翻译期：逐格收参数、核返回族
- 执行期：子节点返回值落到父节点哪几格
- 打印期：反向还原成源码（存档就是脚本）
- 将来 GPU 化：每族摊成多少字

**这是整套设计里最值钱的一条：一行签名 = 一条指令的完整括号。**
丢了它，翻译器、执行器、打印器三份会各自漂移。

## 五、线程模型

eubuleus 实际只有两个线程（读 stdin + 主线程），重活在 GPU。nomenus 改成三个：

```
Java UI 线程 ──JNI──> 逻辑线程（脚本 VM + 世界 + ECS）──> 渲染线程（Vulkan）
```

- **逻辑线程**：拥有 `State`、`Book`、`ChunkMap`、ECS `World`。脚本只在这里跑。
- **渲染线程**：已有的那条。只读它需要的快照（光源数组、区块脏表、光照贴图）。
- **通道**（照搬 `tube.rs` 的四条，改为两条）：

| 通道 | 容量 | 方向 | 内容 |
|---|---|---|---|
| `event` | 256 | UI → 逻辑 | 触摸/按键/存档事件 |
| `launch` | 1024 | 逻辑 → 渲染 | 粒子批次、区块重建请求 |
| `cmd` | 64 | UI → 逻辑 | 控制台一行脚本（调试用） |

全部有界、满了阻塞不丢条。**脚本永远不直接碰渲染线程的状态**，跟 eubuleus 一样。

## 六、Android 文件接口

**Rust 一侧不碰 `/sdcard`**。分层存储、SAF、权限都在 Java 侧，Rust 只收路径和字节。

Java 侧要提供（`Host.java`）：

| 方法 | 用途 |
|---|---|
| `savesDir()` | 公共存档目录绝对路径（优先 app-specific external，免权限） |
| `listSaves()` | 返回存档文件名列表 |
| `readText(path)` / `writeText(path, s)` | 存档读写 |
| `privateDir()` | `filesDir`，放 `config.nls` |
| `takeOpenUri()` | 冷启动时通过「打开方式」进来的 `content://` URI，读成字节 |

打开方式：给 `.nls` 注册 `ACTION_VIEW` + `intent-filter`，
冷启动与已启动两种情况都要处理（`onNewIntent`）。

## 七、分步计划

| 步 | 内容 | 验收 |
|---|---|---|
| 1 ✅ | `lexer.rs` + `Code`/`Inst` + `signatures` 骨架（9 行表） | `$log hi` 能跑，打印 `hi` |
| 2 ✅ | `translator.rs` 递归下降（`{ }` 子调用、族校验） | 缺参数/多参数/类型错各有明确报错 |
| 3 | `executor.rs` 骨架（`set/get/arith/cast/log`） | 能在脚本里算 `(3+4)*2` 并 `$log` |
| 4 | `book.rs` + `disk.rs`（打印器） | **存→读→逐字相等**的往返测试 |
| 5 | `tube.rs` + Java 文件接口 + 打开方式 | 手机上点开一个 `.nls` 能执行 |

每步可独立构建，不要求前一步完美。第 4 步的往返测试是硬门槛——打印器和解析器
必须共用同一张表，不能各写一份。

## 八、待定项（各有默认值，不反对就按默认走）

**1. 语法要不要 100% 兼容 nomilis？**
默认：**要**。`$` 开头、空格分词、`{}` 折行、`#` 注释、Q16 定点原样保留。
理由：以后两边的脚本能互拷，而且你已经在用 nomilis，肌肉记忆不用重建。

**2. Q16 定点要不要换成 f32？**
默认：**保留 Q16**。现在 CPU 侧用 f32 更舒服，但一旦光照挪去 compute shader，
Q16 的整数一致性就是刚需（taly 的 `q16` 相减自带环上近向那套）。现在换掉，
将来 GPU 化要重写一遍数值口径。

**3. 存档格式：纯脚本，还是脚本 + 二进制编辑层？**
默认：**纯脚本**。nomenus 的世界是无限程序生成，存档只存「与生成结果不同的部分」，
这个 delta 用脚本写（`$data edit x z tile`）比二进制省事，而且天然可读、可 diff、
可以直接用「打开方式」执行。等 delta 大到几千条再考虑二进制旁表。

**4. 第一版表里放多少条指令？**
默认：**24 条**，只覆盖 nomenus 现有的：
`log set get del arith cast if judge func load save data tube text cfg`。

**5. 存档扩展名？**
默认：**`.nls`**。语言叫 nomilis，扩展名跟着走。不与 eubuleus 的 `.tls` 共用，
互拷脚本改个后缀即可。
