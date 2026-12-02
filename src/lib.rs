//! nomenus —— 最小 Android 宿主。
//!
//! Java 侧只提供三样东西：一块铺满物理屏幕的 Surface、安全区、触摸事件；
//! 窗口、Vulkan 实例、交换链、渲染管线全部在这里（ash）。
//!
//! 当前画面：深色底 + 每个按下的手指画一个半径 32px 的圆（多指同时）。

#![allow(non_snake_case)]

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
#[cfg(target_os = "android")]
use std::ffi::CString;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod cozette;
mod gpu;
mod lua_host;
mod debug;
mod eval;
mod input;
mod scene;
mod ui;
mod world;

use ash::vk;
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jobject};
use jni::JNIEnv;

#[cfg(target_os = "android")]
#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: jobject) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_print(prio: i32, tag: *const c_char, fmt: *const c_char, ...) -> i32;
}

const LOG_INFO: i32 = 4;
const LOG_ERROR: i32 = 6;

/// 本地读数服务器要取的日志环形缓冲，满了丢最旧的。
const LOG_RING_CAP: usize = 256;
static LOG_RING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// 当前地形：程序 + 算好的区块 + 版本号。
///
/// 注册时**当场在调用线程算好**并写在这里；渲染线程每帧比版本号，变了就换上。
/// 这样帧循环停过（切后台销毁 surface）也不丢——重新起来读到的就是最新那版。
static CURRENT_TERRAIN: Mutex<Option<(eval::Program, world::Chunk)>> = Mutex::new(None);
static TERRAIN_VER: AtomicI32 = AtomicI32::new(0);

/// 帧计数，用来判断渲染线程是否还在跑。
static FRAMES: AtomicI32 = AtomicI32::new(0);

pub fn set_terrain(prog: eval::Program) {
    let chunk = world::Chunk::generate(&prog, 0);
    let mut cells = 0;
    for y in 0..world::SIDE {
        for z in 0..world::SIDE {
            for x in 0..world::SIDE {
                if chunk.get(x, y, z) != 0 {
                    cells += 1;
                }
            }
        }
    }
    let w = chunk.pack();
    log(
        LOG_INFO,
        &format!(
            "terrain cpu: {cells} solid cells, w0={:08x} w1={:08x}",
            w[0], w[1]
        ),
    );
    *CURRENT_TERRAIN.lock().unwrap_or_else(|e| e.into_inner()) = Some((prog, chunk));
    TERRAIN_VER.fetch_add(1, Ordering::Relaxed);
}

/// 版本变了就取一份新的（顺便拿到程序）。
fn take_terrain(seen: i32) -> Option<(i32, eval::Program, world::Chunk)> {
    let v = TERRAIN_VER.load(Ordering::Relaxed);
    if v == seen {
        return None;
    }
    let cur = CURRENT_TERRAIN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|(p, c)| (p.clone(), c.clone()));
    cur.map(|(p, c)| (v, p, c))
}

/// 当前选中的格子，打包成 `x | z << 16`，-1 表示没选。
static PICK: AtomicI32 = AtomicI32::new(-1);

pub fn pick_tile() -> Option<(i32, i32)> {
    let v = PICK.load(Ordering::Relaxed);
    if v < 0 {
        None
    } else {
        Some((v & 0xFFFF, (v >> 16) & 0xFFFF))
    }
}

pub fn set_pick(t: Option<(i32, i32)>) {
    let packed = match t {
        Some((x, z)) => x | (z << 16),
        None => -1,
    };
    PICK.store(packed, Ordering::Relaxed);
}

/// 本帧的逻辑屏幕尺寸，触摸命中判定要用。
static LOGICAL_W: AtomicI32 = AtomicI32::new(0);
static LOGICAL_H: AtomicI32 = AtomicI32::new(0);

/// 逻辑坐标进缓冲的映射方式。0 原样 / 1 顺 90 / 2 逆 90 / 3 转置。
/// 运行期可改（调试通道 `nomenus.rot(n)`），启动时按 surface transform 定初值。
static ROT: AtomicI32 = AtomicI32::new(0);

/// 调试通道用：改映射方式并记一行日志。
pub fn set_rot(mode: i32) {
    ROT.store(mode, Ordering::Relaxed);
}

thread_local! {
    /// Lua 宿主是 `!Send` 的，绑在调试服务器的线程上；同一线程内跨 `/cmd` 保留。
    static LUA: std::cell::RefCell<Option<lua_host::Host>> = const { std::cell::RefCell::new(None) };
}

fn ring_push(line: &str) {
    let mut ring = LOG_RING.lock().unwrap_or_else(|e| e.into_inner());
    if ring.len() == LOG_RING_CAP {
        ring.pop_front();
    }
    ring.push_back(line.to_string());
}

/// 普通触点圆的半径（像素）。
const TOUCH_RADIUS: f32 = 32.0;
/// 摇杆弧半径（像素）—— 对应 Lua 的 v0±80。
const ARC_RADIUS: f32 = 80.0;
/// 弧的描边宽度（像素），随幅度收窄到 15。
const ARC_STROKE: f32 = 30.0;
const ARC_STROKE_TAPER: f32 = 15.0;
/// 边缘点半径（像素），随幅度缩到 25。
const KNOB_RADIUS: f32 = 40.0;
const KNOB_TAPER: f32 = 15.0;
/// 四边形要盖住 弧半径 + 半个描边
const ARC_OUTER: f32 = ARC_RADIUS + ARC_STROKE * 0.5;
/// 最多同时跟几根手指（Android 一般 10，留点余量）。
const MAX_POINTERS: usize = 16;
/// 实例上限：手指 + 每个摇杆的「环」和「点」。
const MAX_INSTANCES: usize = 4096;

/// 当前 Surface 宽度（像素），用来决定手指落在左半屏还是右半屏。
static SCREEN_W: AtomicI32 = AtomicI32::new(0);


fn log(prio: i32, msg: &str) {
    #[cfg(target_os = "android")]
    {
        let tag = c"nomenus";
        let fmt = c"%s";
        let body = CString::new(msg).unwrap_or_default();
        unsafe { __android_log_print(prio, tag.as_ptr(), fmt.as_ptr(), body.as_ptr()) };
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = prio;
        eprintln!("{msg}");
    }
    ring_push(msg);
}

/// 桌面构建只用于跑单测，没有原生窗口。
#[cfg(target_os = "android")]
unsafe fn win_from_surface(env: *mut c_void, surface: jobject) -> *mut c_void {
    ANativeWindow_fromSurface(env, surface)
}
#[cfg(not(target_os = "android"))]
unsafe fn win_from_surface(_env: *mut c_void, _surface: jobject) -> *mut c_void {
    std::ptr::null_mut()
}

#[cfg(target_os = "android")]
unsafe fn win_release(w: *mut c_void) {
    ANativeWindow_release(w)
}
#[cfg(not(target_os = "android"))]
unsafe fn win_release(_w: *mut c_void) {}

macro_rules! logi {
    ($($t:tt)*) => { log(LOG_INFO, &format!($($t)*)) };
}
macro_rules! loge {
    ($($t:tt)*) => { log(LOG_ERROR, &format!($($t)*)) };
}

// ---------------------------------------------------------------- 控制通道

enum Cmd {
    Resize(u32, u32),
    Quit,
}

struct Ctl {
    tx: Sender<Cmd>,
    handle: JoinHandle<()>,
}

static CTL: Mutex<Option<Ctl>> = Mutex::new(None);

fn stop(ctl: Ctl) {
    let _ = ctl.tx.send(Cmd::Quit);
    let _ = ctl.handle.join();
}

// ---------------------------------------------------------------- 触摸

#[derive(Clone, Copy)]
struct Pointer {
    id: i32,
    x: f32,
    y: f32,
}

static TOUCH: Mutex<Vec<Pointer>> = Mutex::new(Vec::new());

/// 一个虚拟摇杆：按下点固定，方向是「手指 - 按下点」。
#[derive(Clone, Copy)]
struct Stick {
    active: bool,
    id: i32,
    sx: f32,
    sy: f32,
    /// 目标方向，长度 ∈ [0,1]
    tx: f32,
    ty: f32,
    /// 平滑后的方向（对应 Lua 里 t:mix(e, 0.8)）
    cx: f32,
    cy: f32,
}

impl Stick {
    const fn new() -> Self {
        Self {
            active: false,
            id: -1,
            sx: 0.0,
            sy: 0.0,
            tx: 0.0,
            ty: 0.0,
            cx: 0.0,
            cy: 0.0,
        }
    }

    fn begin(&mut self, id: i32, x: f32, y: f32) {
        self.active = true;
        self.id = id;
        self.sx = x;
        self.sy = y;
        self.tx = 0.0;
        self.ty = 0.0;
        self.cx = 0.0;
        self.cy = 0.0;
    }

    fn track(&mut self, x: f32, y: f32) {
        let r = ARC_RADIUS;
        let dx = x - self.sx;
        let dy = y - self.sy;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-3 {
            self.tx = 0.0;
            self.ty = 0.0;
            return;
        }
        // 超出圆盘就钳到 1
        let k = (len / r).min(1.0) / len;
        self.tx = dx * k;
        self.ty = dy * k;
    }

    fn release(&mut self) {
        self.active = false;
        self.tx = 0.0;
        self.ty = 0.0;
    }

    fn smooth(&mut self) {
        self.cx += (self.tx - self.cx) * 0.35;
        self.cy += (self.ty - self.cy) * 0.35;
    }

    fn mag(&self) -> f32 {
        (self.cx * self.cx + self.cy * self.cy).sqrt()
    }
}

static STICKS: Mutex<[Stick; 2]> = Mutex::new([Stick::new(), Stick::new()]);

/// 左半屏 = 移动摇杆，右半屏 = 视角摇杆；都占着时，多出来的手指画圆点。
fn touch_apply(id: i32, x: f32, y: f32, down: bool) {
    let mut sticks = STICKS.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = TOUCH.lock().unwrap_or_else(|e| e.into_inner());

    if down {
        if let Some(s) = sticks.iter_mut().find(|s| s.active && s.id == id) {
            s.track(x, y);
            return;
        }
        if let Some(p) = list.iter_mut().find(|p| p.id == id) {
            p.x = x;
            p.y = y;
            return;
        }
        let half = SCREEN_W.load(Ordering::Relaxed) as f32 * 0.5;
        let idx = if half > 0.0 && x < half { 0 } else { 1 };
        if !sticks[idx].active {
            sticks[idx].begin(id, x, y);
        } else if list.len() < MAX_POINTERS {
            list.push(Pointer { id, x, y });
        }
    } else {
        for s in sticks.iter_mut() {
            if s.active && s.id == id {
                s.release();
            }
        }
        list.retain(|p| p.id != id);
    }
}

/// 给游戏逻辑用：第 i 个摇杆的当前方向，长度 ∈ [0,1]。
pub fn joystick(i: usize) -> (f32, f32) {
    let sticks = STICKS.lock().unwrap_or_else(|e| e.into_inner());
    match sticks.get(i) {
        Some(s) if s.active => (s.cx, s.cy),
        _ => (0.0, 0.0),
    }
}

// ---------------------------------------------------------------- 安全区

/// 屏幕被刘海 / 状态栏 / 导航栏吃掉的部分，单位 px。
pub struct SafeArea {
    v: [AtomicI32; 4], // top, left, bottom, right
}

impl SafeArea {
    const fn new() -> Self {
        Self {
            v: [const { AtomicI32::new(0) }; 4],
        }
    }

    fn set(&self, top: i32, left: i32, bottom: i32, right: i32) {
        self.v[0].store(top, Ordering::Relaxed);
        self.v[1].store(left, Ordering::Relaxed);
        self.v[2].store(bottom, Ordering::Relaxed);
        self.v[3].store(right, Ordering::Relaxed);
    }

    /// (top, left, bottom, right)
    pub fn get(&self) -> (i32, i32, i32, i32) {
        (
            self.v[0].load(Ordering::Relaxed),
            self.v[1].load(Ordering::Relaxed),
            self.v[2].load(Ordering::Relaxed),
            self.v[3].load(Ordering::Relaxed),
        )
    }
}

static SAFE_AREA: SafeArea = SafeArea::new();

/// 给渲染代码用：当前安全区。
pub fn safe_area() -> (i32, i32, i32, i32) {
    SAFE_AREA.get()
}

// ---------------------------------------------------------------- JNI 入口

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeSurfaceCreated(
    env: JNIEnv,
    _class: JClass,
    surface: JObject,
    width: i32,
    height: i32,
) {
    let mut guard = CTL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = guard.take() {
        stop(old);
    }

    let win = unsafe { win_from_surface(env.get_raw() as *mut c_void, surface.as_raw()) };
    if win.is_null() {
        loge!("ANativeWindow_fromSurface 返回空指针");
        return;
    }

    logi!("native stamp {STAMP}");
    let (w, h) = (width.max(1) as u32, height.max(1) as u32);
    let win_addr = win as usize;
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("nomenus-vk".into())
        .spawn(move || {
            let win = win_addr as *mut c_void;
            let _window = WindowGuard(win);
            match Renderer::new(win, w, h) {
                Ok(mut r) => {
                    let (st, sl, sb, sr) = safe_area();
                    logi!("Vulkan 就绪，安全区 {st}/{sl}/{sb}/{sr}，开始出帧");
                    r.run(rx);
                }
                Err(e) => loge!("Vulkan 初始化失败: {e}"),
            }
        })
        .expect("spawn render thread");

    *guard = Some(Ctl { tx, handle });
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeSurfaceChanged(
    _env: JNIEnv,
    _class: JClass,
    width: i32,
    height: i32,
) {
    let guard = CTL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ctl) = guard.as_ref() {
        let _ = ctl.tx.send(Cmd::Resize(width.max(1) as u32, height.max(1) as u32));
    }
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _class: JClass,
) {
    let ctl = CTL.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(ctl) = ctl {
        stop(ctl);
    }
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeSafeAreaChanged(
    _env: JNIEnv,
    _class: JClass,
    top: jint,
    left: jint,
    bottom: jint,
    right: jint,
) {
    SAFE_AREA.set(top, left, bottom, right);
    logi!("安全区 top={top} left={left} bottom={bottom} right={right}");
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativePointer(
    _env: JNIEnv,
    _class: JClass,
    id: jint,
    x: jfloat,
    y: jfloat,
    action: jint,
) {
    let (w, h) = (
        LOGICAL_W.load(Ordering::Relaxed) as f32,
        LOGICAL_H.load(Ordering::Relaxed) as f32,
    );

    match action {
        // 按下：这一刻决定这根手指归谁
        0 => {
            if w > 0.0 && ui::press(w, h, x, y) {
                input::claim(id, input::Layer::Ui);
                return;
            }
            // UI 没接住：只有 HUD 页才轮到世界
            if ui::game_input() {
                input::claim(id, input::Layer::World);
                if w > 0.0 {
                    set_pick(scene::pick(x, y, w, h));
                }
                touch_apply(id, x, y, true);
            }
        }
        // 移动：喂给按下时选中的那一层
        1 => match input::layer_of(id) {
            Some(input::Layer::Ui) => {
                if w > 0.0 {
                    ui::hover(w, h, x, y);
                }
            }
            Some(input::Layer::World) => {
                touch_apply(id, x, y, true);
            }
            None => {}
        },
        // 抬起
        2 => {
            let layer = input::layer_of(id);
            input::release(id);
            match layer {
                Some(input::Layer::Ui) => {
                    if w > 0.0 {
                        ui::release(w, h, x, y);
                    }
                    clear_touch();
                }
                Some(input::Layer::World) => touch_apply(id, x, y, false),
                None => touch_apply(id, x, y, false),
            }
        }
        _ => {}
    }
}

/// 换页时把摇杆和触点清干净，免得松手事件丢了以后一直亮着。
fn clear_touch() {
    input::clear();
    TOUCH.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut sticks = STICKS.lock().unwrap_or_else(|e| e.into_inner());
    for s in sticks.iter_mut() {
        s.release();
    }
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeClearPointers(
    _env: JNIEnv,
    _class: JClass,
) {
    clear_touch();
    ui::cancel();
    input::clear();
}

/// 取走环形缓冲。取走即清空 —— 重复取不会拿到重复行。
fn take_readouts() -> String {
    let mut ring = LOG_RING.lock().unwrap_or_else(|e| e.into_inner());
    let out = ring.iter().cloned().collect::<Vec<_>>().join("\n");
    ring.clear();
    out
}

/// 跑一段 Lua，返回这次输出（也进环形缓冲）。
fn run_line(src: &str) -> String {
    let out = LUA.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            match lua_host::Host::new() {
                Ok(h) => *slot = Some(h),
                Err(e) => return format!("error: {e}\n"),
            }
        }
        let host = slot.as_mut().expect("host just built");
        match host.run(src) {
            Ok(out) => out,
            Err(e) => format!("error: {e}\n"),
        }
    });
    ring_push(&format!("> {src}"));
    for l in out.lines() {
        ring_push(l);
    }
    out
}

/// 构建戳：CI 注入，用来确认手机上跑的是哪一次构建（热更验证靠它）。
const STAMP: &str = match option_env!("NOMENUS_STAMP") {
    Some(v) => v,
    None => "dev",
};

/// 调试通道的令牌。只在 debug 构建启动服务器，release 里这个端口不存在。
const DEBUG_TOKEN: &str = "nls-7f3a91c2";
/// 热更下来的库，下次启动由 App 优先加载。
const HOT_LIB: &str = "libgame.so";

/// 私有目录，由宿主在启动时给一次。
static FILES_DIR: Mutex<Option<String>> = Mutex::new(None);

fn authed(token: &str) -> bool {
    token == DEBUG_TOKEN
}

/// 一次最小 HTTP 往返。宿主只搬字节，协议在这里认。
fn http_serve(req: &[u8]) -> Vec<u8> {
    let split = req.windows(4).position(|w| w == b"\r\n\r\n");
    let (head, body) = match split {
        Some(i) => (&req[..i], &req[i + 4..]),
        None => (req, &[][..]),
    };

    let head = String::from_utf8_lossy(head);
    let mut lines = head.split("\r\n");
    let request = lines.next().unwrap_or("");
    let mut parts = request.split(' ');
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut token = String::new();
    let mut expect_len = 0usize;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("x-token:") {
            token = v.trim().to_string();
        } else if let Some(v) = lower.strip_prefix("x-len:") {
            expect_len = v.trim().parse().unwrap_or(0);
        }
    }

    let (code, payload) = match (method, path) {
        ("GET", p) if p.starts_with("/ping") => (200, "nomenus alive\n".to_string()),
        ("GET", p) if p.starts_with("/readout") => (200, take_readouts()),
        ("POST", p) if p.starts_with("/cmd") => {
            if !authed(&token) {
                (403, "forbidden\n".to_string())
            } else {
                let src = String::from_utf8_lossy(body);
                (200, run_line(src.trim()))
            }
        }
        ("POST", p) if p.starts_with("/so") => {
            if !authed(&token) {
                (403, "forbidden\n".to_string())
            } else if expect_len != 0 && body.len() != expect_len {
                (
                    400,
                    format!("truncated: got {} of {} bytes\n", body.len(), expect_len),
                )
            } else {
                match install_so(body) {
                    Ok(msg) => (200, msg),
                    Err(e) => (400, e),
                }
            }
        }
        ("DELETE", p) if p.starts_with("/so") => {
            if !authed(&token) {
                (403, "forbidden\n".to_string())
            } else {
                match remove_so() {
                    Ok(msg) => (200, msg),
                    Err(e) => (400, e),
                }
            }
        }
        _ => (404, "no such path\n".to_string()),
    };

    let mut out = format!(
        "HTTP/1.1 {code} OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.as_bytes().len()
    );
    out.push_str(&payload);
    out.into_bytes()
}

fn hot_lib_path() -> Result<std::path::PathBuf, String> {
    let dir = FILES_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| "no files dir\n".to_string())?;
    Ok(std::path::Path::new(&dir).join(HOT_LIB))
}

fn install_so(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 4096 {
        return Err("too small to be a library\n".into());
    }
    if &bytes[..4] != b"\x7fELF" {
        return Err("not an ELF\n".into());
    }
    let path = hot_lib_path()?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("write: {e}\n"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename: {e}\n"))?;
    Ok(format!(
        "ok: {} bytes -> {}\nrestart the app to load it\n",
        bytes.len(),
        HOT_LIB
    ))
}

fn remove_so() -> Result<String, String> {
    let path = hot_lib_path()?;
    let _ = std::fs::remove_file(&path);
    Ok("ok: hot lib removed\n".to_string())
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeSetPaths(
    mut env: JNIEnv,
    _class: JClass,
    files_dir: JString,
) {
    let dir: String = env
        .get_string(&files_dir)
        .map(|s| s.into())
        .unwrap_or_default();
    if !dir.is_empty() {
        *FILES_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    }
}

#[no_mangle]
pub extern "system" fn Java_astl_nomenus_game_MainActivity_nativeServe(
    env: JNIEnv,
    _class: JClass,
    request: jbyteArray,
) -> jbyteArray {
    let array = unsafe { JByteArray::from_raw(request) };
    let bytes = env.convert_byte_array(array).unwrap_or_default();
    let resp = http_serve(&bytes);
    env.byte_array_from_slice(&resp)
        .map(|a| a.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

struct WindowGuard(*mut c_void);

impl Drop for WindowGuard {
    fn drop(&mut self) {
        unsafe { win_release(self.0) };
    }
}

// ---------------------------------------------------------------- 显存缓冲

struct Buffer {
    buf: vk::Buffer,
    mem: vk::DeviceMemory,
    mapped: *mut u8,
}

impl Buffer {
    unsafe fn new(
        device: &ash::Device,
        mem_props: &vk::PhysicalDeviceMemoryProperties,
        size: u64,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, String> {
        let buf = device
            .create_buffer(
                &vk::BufferCreateInfo {
                    size,
                    usage,
                    sharing_mode: vk::SharingMode::EXCLUSIVE,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_buffer: {e:?}"))?;

        let req = device.get_buffer_memory_requirements(buf);
        let idx = find_memory_type(
            mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or("找不到 HOST_VISIBLE|HOST_COHERENT 的显存类型")?;

        let mem = device
            .allocate_memory(
                &vk::MemoryAllocateInfo {
                    allocation_size: req.size,
                    memory_type_index: idx,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("allocate_memory: {e:?}"))?;

        device
            .bind_buffer_memory(buf, mem, 0)
            .map_err(|e| format!("bind_buffer_memory: {e:?}"))?;

        let mapped = device
            .map_memory(mem, 0, req.size, vk::MemoryMapFlags::empty())
            .map_err(|e| format!("map_memory: {e:?}"))? as *mut u8;

        Ok(Self { buf, mem, mapped })
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        device.unmap_memory(self.mem);
        device.destroy_buffer(self.buf, None);
        device.free_memory(self.mem, None);
    }
}

fn find_memory_type(
    props: &vk::PhysicalDeviceMemoryProperties,
    filter: u32,
    want: vk::MemoryPropertyFlags,
) -> Option<u32> {
    (0..props.memory_type_count).find(|i| {
        let bit = 1u32 << i;
        filter & bit != 0 && props.memory_types[*i as usize].property_flags.contains(want)
    })
}

fn spv_words(bytes: &[u8]) -> Vec<u32> {
    let mut words = vec![0u32; bytes.len().div_ceil(4)];
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), words.as_mut_ptr() as *mut u8, bytes.len());
    }
    words
}

// ---------------------------------------------------------------- 文字

/// 往实例列表里追加一段文字。
///
/// Cozette 是 1bpp 位图，每个亮点直接变成一个像素大小的矩形，
/// 所以不需要纹理、采样器、描述符 —— 同一个管线就能画。
fn push_text(inst: &mut Vec<[f32; 12]>, text: &str, x: f32, y: f32, scale: f32, color: [f32; 4]) {
    let mut cx = x;
    for ch in text.chars() {
        let code = ch as u32;
        let idx = code.wrapping_sub(cozette::FIRST) as usize;
        if idx < cozette::COUNT {
            let glyph = &cozette::GLYPHS[idx];
            let half = scale * 0.5 + 0.5; // 多 0.5 像素，避免相邻块之间裂缝
            for (row, bits) in glyph.iter().enumerate() {
                if *bits == 0 {
                    continue;
                }
                for col in 0..cozette::W {
                    if bits & (1 << col) != 0 {
                        inst.push([
                            cx + col as f32 * scale + scale * 0.5,
                            y + row as f32 * scale + scale * 0.5,
                            half,
                            3.0,
                            0.0,
                            0.0,
                            0.0,
                            half,
                            color[0],
                            color[1],
                            color[2],
                            color[3],
                        ]);
                    }
                }
            }
        }
        cx += cozette::W as f32 * scale;
    }
}

// ---------------------------------------------------------------- 交换链

struct Chain {
    loader: ash::khr::swapchain::Device,
    swapchain: vk::SwapchainKHR,
    extent: vk::Extent2D,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
}

impl Chain {
    #[allow(clippy::too_many_arguments)]
    fn create(
        device: &ash::Device,
        physical: vk::PhysicalDevice,
        surface_loader: &ash::khr::surface::Instance,
        surface: vk::SurfaceKHR,
        instance: &ash::Instance,
        render_pass: vk::RenderPass,
        format: vk::Format,
        want: Option<vk::Extent2D>,
        old: Option<vk::SwapchainKHR>,
        quarter_turn: bool,
    ) -> Result<Self, String> {
        unsafe {
            let caps = surface_loader
                .get_physical_device_surface_capabilities(physical, surface)
                .map_err(|e| format!("surface_capabilities: {e:?}"))?;

            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                let w = want.map(|e| e.width).unwrap_or(caps.min_image_extent.width);
                let h = want
                    .map(|e| e.height)
                    .unwrap_or(caps.min_image_extent.height);
                vk::Extent2D {
                    width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };

            // ROTATE_90/270 时缓冲是竖的，图像尺寸要按朝向交换
            let extent = if quarter_turn {
                vk::Extent2D {
                    width: extent.height,
                    height: extent.width,
                }
            } else {
                extent
            };

            let mut count = caps.min_image_count + 1;
            if caps.max_image_count > 0 && count > caps.max_image_count {
                count = caps.max_image_count;
            }

            let composite = if caps
                .supported_composite_alpha
                .contains(vk::CompositeAlphaFlagsKHR::OPAQUE)
            {
                vk::CompositeAlphaFlagsKHR::OPAQUE
            } else {
                vk::CompositeAlphaFlagsKHR::INHERIT
            };

            logi!(
                "surface caps: extent {}x{} transform {:?} composite {:?}",
                caps.current_extent.width,
                caps.current_extent.height,
                caps.current_transform,
                caps.supported_composite_alpha
            );
            let loader = ash::khr::swapchain::Device::new(instance, device);
            let info = vk::SwapchainCreateInfoKHR {
                surface,
                min_image_count: count,
                image_format: format,
                image_color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
                image_extent: extent,
                image_array_layers: 1,
                image_usage: vk::ImageUsageFlags::COLOR_ATTACHMENT,
                image_sharing_mode: vk::SharingMode::EXCLUSIVE,
                pre_transform: caps.current_transform,
                composite_alpha: composite,
                present_mode: vk::PresentModeKHR::FIFO,
                clipped: vk::TRUE,
                old_swapchain: old.unwrap_or(vk::SwapchainKHR::null()),
                ..Default::default()
            };
            let swapchain = loader
                .create_swapchain(&info, None)
                .map_err(|e| format!("create_swapchain: {e:?}"))?;

            let images = loader
                .get_swapchain_images(swapchain)
                .map_err(|e| format!("get_swapchain_images: {e:?}"))?;

            let mut views = Vec::with_capacity(images.len());
            for img in &images {
                let view = device
                    .create_image_view(
                        &vk::ImageViewCreateInfo {
                            image: *img,
                            view_type: vk::ImageViewType::TYPE_2D,
                            format,
                            components: vk::ComponentMapping::default(),
                            subresource_range: vk::ImageSubresourceRange {
                                aspect_mask: vk::ImageAspectFlags::COLOR,
                                base_mip_level: 0,
                                level_count: 1,
                                base_array_layer: 0,
                                layer_count: 1,
                            },
                            ..Default::default()
                        },
                        None,
                    )
                    .map_err(|e| format!("create_image_view: {e:?}"))?;
                views.push(view);
            }

            let mut framebuffers = Vec::with_capacity(views.len());
            for view in &views {
                let fb = device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo {
                            render_pass,
                            attachment_count: 1,
                            p_attachments: view,
                            width: extent.width,
                            height: extent.height,
                            layers: 1,
                            ..Default::default()
                        },
                        None,
                    )
                    .map_err(|e| format!("create_framebuffer: {e:?}"))?;
                framebuffers.push(fb);
            }

            Ok(Self {
                loader,
                swapchain,
                extent,
                views,
                framebuffers,
            })
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        for fb in self.framebuffers.drain(..) {
            device.destroy_framebuffer(fb, None);
        }
        for v in self.views.drain(..) {
            device.destroy_image_view(v, None);
        }
        if self.swapchain != vk::SwapchainKHR::null() {
            self.loader.destroy_swapchain(self.swapchain, None);
            self.swapchain = vk::SwapchainKHR::null();
        }
    }
}

// ---------------------------------------------------------------- 渲染器

struct Gfx {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    quad: Buffer,
    instances: Buffer,
}

struct Renderer {
    instance: ash::Instance,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    render_pass: vk::RenderPass,
    format: vk::Format,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    cmd_buf: vk::CommandBuffer,
    img_available: vk::Semaphore,
    render_done: vk::Semaphore,
    in_flight: vk::Fence,
    chain: Chain,
    gfx: Gfx,
    /// 缓冲是否需要预转 90°
    quarter_turn: bool,
    /// CPU 侧的世界镜像（现在只有演示那一块）
    demo_chunk: world::Chunk,
    /// 当前生效的地形程序
    terrain: eval::Program,
    /// 已经吃进的版本号
    terrain_ver: i32,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    want: Option<vk::Extent2D>,
    start: Instant,
    last_frame: Instant,
    fps: f32,
}

impl Renderer {
    fn new(window: *mut c_void, w: u32, h: u32) -> Result<Self, String> {
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("加载 libvulkan 失败: {e}"))?;

            let app_name = c"nomenus";
            let app_info = vk::ApplicationInfo {
                p_application_name: app_name.as_ptr(),
                application_version: 1,
                p_engine_name: app_name.as_ptr(),
                engine_version: 1,
                api_version: vk::make_api_version(0, 1, 1, 0),
                ..Default::default()
            };

            let exts: [*const c_char; 2] = [
                ash::khr::surface::NAME.as_ptr(),
                ash::khr::android_surface::NAME.as_ptr(),
            ];
            let instance = entry
                .create_instance(
                    &vk::InstanceCreateInfo {
                        p_application_info: &app_info,
                        enabled_extension_count: exts.len() as u32,
                        pp_enabled_extension_names: exts.as_ptr(),
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_instance: {e:?}"))?;

            let surface_loader = ash::khr::surface::Instance::new(&entry, &instance);
            let android_loader = ash::khr::android_surface::Instance::new(&entry, &instance);
            let surface = android_loader
                .create_android_surface(
                    &vk::AndroidSurfaceCreateInfoKHR {
                        window: window as *mut vk::ANativeWindow,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_android_surface: {e:?}"))?;

            let (physical, queue_family) = pick_device(&instance, &surface_loader, surface)?;

            let priorities = [1.0f32];
            let queue_info = [vk::DeviceQueueCreateInfo {
                queue_family_index: queue_family,
                queue_count: 1,
                p_queue_priorities: priorities.as_ptr(),
                ..Default::default()
            }];
            let dev_exts: [*const c_char; 1] = [ash::khr::swapchain::NAME.as_ptr()];
            let device = instance
                .create_device(
                    physical,
                    &vk::DeviceCreateInfo {
                        queue_create_info_count: 1,
                        p_queue_create_infos: queue_info.as_ptr(),
                        enabled_extension_count: 1,
                        pp_enabled_extension_names: dev_exts.as_ptr(),
                        p_enabled_features: std::ptr::null(),
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_device: {e:?}"))?;

            let queue = device.get_device_queue(queue_family, 0);

            let quarter_turn = {
                let c = surface_loader
                    .get_physical_device_surface_capabilities(physical, surface)
                    .map_err(|e| format!("caps for transform: {e:?}"))?;
                matches!(
                    c.current_transform,
                    vk::SurfaceTransformFlagsKHR::ROTATE_90
                        | vk::SurfaceTransformFlagsKHR::ROTATE_270
                )
            };
            ROT.store(if quarter_turn { 1 } else { 0 }, Ordering::Relaxed);
            let format = pick_format(&surface_loader, physical, surface)?;
            let render_pass = create_render_pass(&device, format)?;

            let cmd_pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo {
                        flags: vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER,
                        queue_family_index: queue_family,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_command_pool: {e:?}"))?;

            let cmd_buf = device
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo {
                    command_pool: cmd_pool,
                    level: vk::CommandBufferLevel::PRIMARY,
                    command_buffer_count: 1,
                    ..Default::default()
                })
                .map_err(|e| format!("allocate_command_buffers: {e:?}"))?[0];

            let chain = Chain::create(
                &device,
                physical,
                &surface_loader,
                surface,
                &instance,
                render_pass,
                format,
                Some(vk::Extent2D {
                    width: w,
                    height: h,
                }),
                None,
                quarter_turn,
            )?;

            let mem_props = instance.get_physical_device_memory_properties(physical);
            logi!(
                "memory heaps: {} types: {}",
                mem_props.memory_heap_count,
                mem_props.memory_type_count
            );

            match gpu::smoke(&device, queue, cmd_pool, &mem_props, 1000) {
                Ok(msg) => logi!("{msg}"),
                Err(e) => loge!("compute smoke failed: {e}"),
            }

            // GPU 生成一块，与 CPU 跑同一份 eval 程序的结果逐字比对
            let terrain_src = "y == 0 ? 1 : (z == 8 && x >= 4 && x < 12 && y <= 3 ? 2 : 0)";
            let prog = eval::Program::compile(terrain_src).expect("demo terrain compiles");
            let var_idx = [prog.var("x"), prog.var("y"), prog.var("z"), prog.var("seed")];
            logi!(
                "terrain prog: {} insts, vars x={} y={} z={}",
                prog.code.len(),
                var_idx[0],
                var_idx[1],
                var_idx[2]
            );

            match gpu::gen_chunk(
                &device,
                queue,
                cmd_pool,
                &mem_props,
                &prog.encode(),
                var_idx,
                0,
            ) {
                Ok(words) => {
                    let cpu = world::Chunk::generate(&prog, 0).pack();
                    let mut diff = 0usize;
                    for (i, w) in words.iter().enumerate() {
                        if cpu.get(i) != Some(w) {
                            if diff == 0 {
                                logi!(
                                    "gen diff at word {i}: gpu {:#010x} cpu {:#010x}",
                                    w,
                                    cpu.get(i).copied().unwrap_or(0)
                                );
                            }
                            diff += 1;
                        }
                    }
                    if diff == 0 {
                        logi!("gen ok: {} words match cpu", words.len());
                    } else {
                        loge!("gen mismatch: {diff}/{} words", words.len());
                    }
                }
                Err(e) => loge!("gen failed: {e}"),
            }

            // 单位四边形：两个三角形，覆盖 [-1,1]²
            let quad_verts: [f32; 12] = [
                -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, //
                -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
            ];
            let quad = Buffer::new(
                &device,
                &mem_props,
                std::mem::size_of_val(&quad_verts) as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?;
            std::ptr::copy_nonoverlapping(
                quad_verts.as_ptr() as *const u8,
                quad.mapped,
                std::mem::size_of_val(&quad_verts),
            );

            let instances = Buffer::new(
                &device,
                &mem_props,
                (MAX_INSTANCES * 48) as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?;

            let (layout, pipeline) = create_pipeline(&device, render_pass)?;
            let gfx = Gfx {
                layout,
                pipeline,
                quad,
                instances,
            };

            let sem_info = vk::SemaphoreCreateInfo::default();
            let img_available = device.create_semaphore(&sem_info, None).map_err(vkfmt)?;
            let render_done = device.create_semaphore(&sem_info, None).map_err(vkfmt)?;
            let in_flight = device
                .create_fence(
                    &vk::FenceCreateInfo {
                        flags: vk::FenceCreateFlags::SIGNALED,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(vkfmt)?;

            logi!(
                "swapchain {:?} {}x{}，{} 张图",
                format,
                chain.extent.width,
                chain.extent.height,
                chain.views.len()
            );

            Ok(Self {
                instance,
                surface_loader,
                surface,
                physical,
                device,
                render_pass,
                format,
                queue,
                cmd_pool,
                cmd_buf,
                img_available,
                render_done,
                in_flight,
                chain,
                gfx,
                quarter_turn,
                demo_chunk: world::Chunk::generate(&prog, 0),
                terrain: prog,
                terrain_ver: TERRAIN_VER.load(Ordering::Relaxed),
                mem_props,
                want: None,
                start: Instant::now(),
                last_frame: Instant::now(),
                fps: 60.0,
            })
        }
    }

    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => break,
                Ok(Cmd::Resize(w, h)) => {
                    self.want = Some(vk::Extent2D {
                        width: w,
                        height: h,
                    })
                }
                Err(TryRecvError::Empty) => {}
            }

            if let Some(want) = self.want.take() {
                if want.width != self.chain.extent.width || want.height != self.chain.extent.height {
                    logi!("重建交换链 → {}x{}", want.width, want.height);
                    if let Err(e) = self.recreate(Some(want)) {
                        loge!("重建交换链失败: {e}");
                    }
                }
            }

            // 帧心跳：每 300 帧一行，用来确认渲染线程还活着
            let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
            if n % 300 == 0 {
                logi!("frame {n}, fps {:.0}", self.fps);
            }

            // 地形换过版本就换上
            if let Some((ver, prog, chunk)) = take_terrain(self.terrain_ver) {
                self.terrain_ver = ver;
                let var_idx = [prog.var("x"), prog.var("y"), prog.var("z"), prog.var("seed")];
                self.demo_chunk = chunk;
                let enc = prog.encode();
                logi!(
                    "terrain updated: {} insts, {} words, vars {:?}, [0]={:08x} [1]={:08x}",
                    prog.code.len(),
                    enc.len(),
                    var_idx,
                    enc.first().copied().unwrap_or(0),
                    enc.get(1).copied().unwrap_or(0)
                );
                match unsafe {
                    gpu::gen_chunk(
                        &self.device,
                        self.queue,
                        self.cmd_pool,
                        &self.mem_props,
                        &prog.encode(),
                        var_idx,
                        0,
                    )
                } {
                    Ok(words) => {
                        let cpu = self.demo_chunk.pack();
                        logi!(
                            "gpu echo: e000={} e010={} n_words={} var_x={} var_y={}",
                            words[2043],
                            words[2044],
                            words[2045],
                            words[2046] as i32,
                            words[2047] as i32
                        );
                        // 最后三字是参数回写，不参与比对
                        let diff = words
                            .iter()
                            .enumerate()
                            .take(2043)
                            .filter(|(i, w)| cpu.get(*i) != Some(*w))
                            .count();
                        if diff == 0 {
                            logi!("terrain gpu == cpu");
                        } else {
                            let at = (0..words.len())
                                .find(|i| cpu.get(*i) != Some(&words[*i]))
                                .unwrap_or(0);
                            loge!(
                                "terrain mismatch {diff}/{}: word0 gpu {:08x} cpu {:08x}, first {at} gpu {:08x} cpu {:08x}",
                                words.len(),
                                words[0],
                                cpu[0],
                                words[at],
                                cpu.get(at).copied().unwrap_or(0)
                            );
                        }
                    }
                    Err(e) => loge!("terrain gen failed: {e}"),
                }
                self.terrain = prog;
            }

            SCREEN_W.store(self.chain.extent.width as i32, Ordering::Relaxed);

            let now = Instant::now();
            let dt = now.duration_since(self.last_frame).as_secs_f32().max(1e-4);
            self.last_frame = now;
            self.fps += (1.0 / dt - self.fps) * 0.1;

            let t = self.start.elapsed().as_secs_f32();
            if let Err(e) = self.draw(t) {
                loge!("draw: {e:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        logi!("渲染循环退出");
    }

    fn recreate(&mut self, want: Option<vk::Extent2D>) -> Result<(), String> {
        unsafe {
            self.device
                .device_wait_idle()
                .map_err(|e| format!("wait_idle: {e:?}"))?;

            let old_swapchain = self.chain.swapchain;
            let mut new_chain = Chain::create(
                &self.device,
                self.physical,
                &self.surface_loader,
                self.surface,
                &self.instance,
                self.render_pass,
                self.format,
                want,
                Some(old_swapchain),
                self.quarter_turn,
            )?;

            std::mem::swap(&mut self.chain, &mut new_chain);
            new_chain.destroy(&self.device);
            Ok(())
        }
    }

    fn draw(&mut self, t: f32) -> Result<(), vk::Result> {
        unsafe {
            self.device
                .wait_for_fences(&[self.in_flight], true, u64::MAX)?;

            let image_index = match self.chain.loader.acquire_next_image(
                self.chain.swapchain,
                u64::MAX,
                self.img_available,
                vk::Fence::null(),
            ) {
                Ok((idx, _)) => idx,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    let _ = self.recreate(None);
                    return Ok(());
                }
                Err(e) => return Err(e),
            };

            self.device.reset_fences(&[self.in_flight])?;

            // ---- 组装这一帧的实例：摇杆环 / 摇杆点 / 多余手指圆点 ----
            let mut n_touch = 0usize;
            let mut inst: Vec<[f32; 12]> = Vec::with_capacity(MAX_INSTANCES);
            {
                let mut sticks = STICKS.lock().unwrap_or_else(|e| e.into_inner());
                for s in sticks.iter_mut() {
                    s.smooth();
                    if !s.active {
                        continue;
                    }
                    let m = s.mag();
                    // 弧：描边随幅度收窄（Lua: 30 - a1*15）
                    let stroke = (ARC_STROKE - ARC_STROKE_TAPER * m).max(3.0);
                    inst.push([
                        s.sx, s.sy, ARC_OUTER, 1.0, s.cx, s.cy, m, stroke, //
                        1.0, 1.0, 1.0, 1.0,
                    ]);
                    // 边缘点：半径 40 → 25（Lua: drawPoint 的 strokeWidth 80 - a1*30）
                    let knob = (KNOB_RADIUS - KNOB_TAPER * m).max(6.0);
                    inst.push([
                        s.sx + s.cx * ARC_RADIUS,
                        s.sy + s.cy * ARC_RADIUS,
                        knob,
                        2.0,
                        0.0,
                        0.0,
                        m,
                        0.0,
                        1.0,
                        1.0,
                        1.0,
                        1.0,
                    ]);
                }
                let list = TOUCH.lock().unwrap_or_else(|e| e.into_inner());
                n_touch = list.len();
                for p in list.iter() {
                    inst.push([
                        p.x, p.y, TOUCH_RADIUS, 0.0, 0.0, 0.0, 0.0, 0.0, //
                        1.0, 0.78, 0.25, 1.0,
                    ]);
                }
            }
            // ---- 文字 ----
            let (st, _, _, _) = safe_area();
            let top = 20.0 + st as f32;
            push_text(&mut inst, "NOMENUS", 20.0, top, 3.0, [1.0, 0.93, 0.72, 1.0]);
            push_text(
                &mut inst,
                "COZETTE 6X13",
                20.0,
                top + 13.0 * 3.0 + 10.0,
                2.0,
                [0.62, 0.68, 0.85, 1.0],
            );
            push_text(
                &mut inst,
                &format!("FPS {:.0}  TOUCH {}", self.fps, n_touch),
                20.0,
                top + 13.0 * 3.0 + 10.0 + 13.0 * 2.0 + 8.0,
                2.0,
                [0.85, 0.88, 0.95, 1.0],
            );
            // 构建戳的前半段（run 号），热更后这一行会变
            let build = STAMP.split('-').next().unwrap_or("dev");
            push_text(
                &mut inst,
                &format!("BUILD {build}"),
                20.0,
                top + 13.0 * 3.0 + 10.0 + 13.0 * 4.0 + 16.0,
                2.0,
                [0.45, 0.85, 0.62, 1.0],
            );

            // 逻辑尺寸 = 缓冲尺寸按朝向还原
            let (lw, lh) = if self.quarter_turn {
                (self.chain.extent.height, self.chain.extent.width)
            } else {
                (self.chain.extent.width, self.chain.extent.height)
            };
            LOGICAL_W.store(lw as i32, Ordering::Relaxed);
            LOGICAL_H.store(lh as i32, Ordering::Relaxed);

            if ui::game_input() {
                scene::draw_chunk(&mut inst, &self.demo_chunk, lw as f32, lh as f32);
            }
            ui::draw(&mut inst, lw as f32, lh as f32);

            if ui::game_input() {
                let line = match pick_tile() {
                    Some((x, z)) => format!("PICK {x} {z}"),
                    None => "PICK - -".to_string(),
                };
                push_text(
                    &mut inst,
                    &line,
                    20.0,
                    lh as f32 - 13.0 * 2.0 - 16.0,
                    2.0,
                    [1.0, 0.95, 0.4, 1.0],
                );
            }

            inst.truncate(MAX_INSTANCES);
            let count = inst.len() as u32;
            if count > 0 {
                std::ptr::copy_nonoverlapping(
                    inst.as_ptr() as *const u8,
                    self.gfx.instances.mapped,
                    inst.len() * 48,
                );
            }

            let cb = self.cmd_buf;
            self.device
                .reset_command_buffer(cb, vk::CommandBufferResetFlags::empty())?;
            self.device
                .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())?;

            // 底色：很暗的蓝，微弱脉动，证明在出帧
            let pulse = 0.02 + 0.015 * (t * 0.6).sin();
            let clear = [vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.03, 0.035 + pulse, 0.06, 1.0],
                },
            }];

            self.device.cmd_begin_render_pass(
                cb,
                &vk::RenderPassBeginInfo {
                    render_pass: self.render_pass,
                    framebuffer: self.chain.framebuffers[image_index as usize],
                    render_area: vk::Rect2D {
                        offset: vk::Offset2D { x: 0, y: 0 },
                        extent: self.chain.extent,
                    },
                    clear_value_count: 1,
                    p_clear_values: clear.as_ptr(),
                    ..Default::default()
                },
                vk::SubpassContents::INLINE,
            );

            if count > 0 {
                self.device.cmd_bind_pipeline(
                    cb,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.gfx.pipeline,
                );
                let vbs = [self.gfx.quad.buf, self.gfx.instances.buf];
                let offsets = [0u64, 0u64];
                self.device.cmd_bind_vertex_buffers(cb, 0, &vbs, &offsets);

                // 逻辑尺寸 = 缓冲尺寸按朝向还原
                let (lw, lh) = if self.quarter_turn {
                    (self.chain.extent.height, self.chain.extent.width)
                } else {
                    (self.chain.extent.width, self.chain.extent.height)
                };
                let mut pc = [0u8; 12];
                pc[0..4].copy_from_slice(&(lw as f32).to_ne_bytes());
                pc[4..8].copy_from_slice(&(lh as f32).to_ne_bytes());
                pc[8..12].copy_from_slice(&ROT.load(Ordering::Relaxed).to_ne_bytes());
                self.device.cmd_push_constants(
                    cb,
                    self.gfx.layout,
                    vk::ShaderStageFlags::VERTEX,
                    0,
                    &pc,
                );

                self.device.cmd_set_viewport(
                    cb,
                    0,
                    &[vk::Viewport {
                        x: 0.0,
                        y: 0.0,
                        width: self.chain.extent.width as f32,
                        height: self.chain.extent.height as f32,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }],
                );
                self.device.cmd_set_scissor(
                    cb,
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D { x: 0, y: 0 },
                        extent: self.chain.extent,
                    }],
                );
                self.device
                    .cmd_draw(cb, 6, count, 0, 0);
            }

            self.device.cmd_end_render_pass(cb);
            self.device.end_command_buffer(cb)?;

            let wait_sems = [self.img_available];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let signal_sems = [self.render_done];
            let cmds = [cb];
            self.device.queue_submit(
                self.queue,
                &[vk::SubmitInfo {
                    wait_semaphore_count: 1,
                    p_wait_semaphores: wait_sems.as_ptr(),
                    p_wait_dst_stage_mask: wait_stages.as_ptr(),
                    command_buffer_count: 1,
                    p_command_buffers: cmds.as_ptr(),
                    signal_semaphore_count: 1,
                    p_signal_semaphores: signal_sems.as_ptr(),
                    ..Default::default()
                }],
                self.in_flight,
            )?;

            let swapchains = [self.chain.swapchain];
            let indices = [image_index];
            match self.chain.loader.queue_present(
                self.queue,
                &vk::PresentInfoKHR {
                    wait_semaphore_count: 1,
                    p_wait_semaphores: signal_sems.as_ptr(),
                    swapchain_count: 1,
                    p_swapchains: swapchains.as_ptr(),
                    p_image_indices: indices.as_ptr(),
                    ..Default::default()
                },
            ) {
                Ok(_) => Ok(()),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) | Err(vk::Result::SUBOPTIMAL_KHR) => {
                    let _ = self.recreate(None);
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.chain.destroy(&self.device);
            self.device.destroy_pipeline(self.gfx.pipeline, None);
            self.device
                .destroy_pipeline_layout(self.gfx.layout, None);
            self.gfx.quad.destroy(&self.device);
            self.gfx.instances.destroy(&self.device);
            self.device.destroy_fence(self.in_flight, None);
            self.device.destroy_semaphore(self.render_done, None);
            self.device.destroy_semaphore(self.img_available, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            self.device.destroy_render_pass(self.render_pass, None);
            self.device.destroy_device(None);
            self.surface_loader.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}

fn vkfmt(e: vk::Result) -> String {
    format!("{e:?}")
}

fn pick_format(
    surface_loader: &ash::khr::surface::Instance,
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Result<vk::Format, String> {
    unsafe {
        let formats = surface_loader
            .get_physical_device_surface_formats(physical, surface)
            .map_err(|e| format!("surface_formats: {e:?}"))?;
        let chosen = formats
            .iter()
            .find(|f| {
                f.format == vk::Format::B8G8R8A8_UNORM
                    && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            })
            .or_else(|| {
                formats.iter().find(|f| {
                    f.format == vk::Format::R8G8B8A8_UNORM
                        && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                })
            })
            .or_else(|| formats.first())
            .ok_or("surface 没有可用格式")?;
        Ok(chosen.format)
    }
}

fn pick_device(
    instance: &ash::Instance,
    surface_loader: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<(vk::PhysicalDevice, u32), String> {
    unsafe {
        let devices = instance
            .enumerate_physical_devices()
            .map_err(|e| format!("enumerate_physical_devices: {e:?}"))?;
        for pd in devices {
            let props = instance.get_physical_device_properties(pd);
            let families = instance.get_physical_device_queue_family_properties(pd);
            let dev_exts = instance
                .enumerate_device_extension_properties(pd)
                .unwrap_or_default();
            let has_swapchain = dev_exts
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(ash::khr::swapchain::NAME));
            if !has_swapchain {
                continue;
            }
            for (i, f) in families.iter().enumerate() {
                let graphics = f.queue_flags.contains(vk::QueueFlags::GRAPHICS);
                let present = surface_loader
                    .get_physical_device_surface_support(pd, i as u32, surface)
                    .unwrap_or(false);
                if graphics && present {
                    let name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy();
                    logi!("选中 GPU: {name}");
                    return Ok((pd, i as u32));
                }
            }
        }
        Err("没有同时支持图形/呈现队列与 swapchain 的设备".into())
    }
}

fn create_render_pass(device: &ash::Device, format: vk::Format) -> Result<vk::RenderPass, String> {
    unsafe {
        let attachment = vk::AttachmentDescription {
            format,
            samples: vk::SampleCountFlags::TYPE_1,
            load_op: vk::AttachmentLoadOp::CLEAR,
            store_op: vk::AttachmentStoreOp::STORE,
            stencil_load_op: vk::AttachmentLoadOp::DONT_CARE,
            stencil_store_op: vk::AttachmentStoreOp::DONT_CARE,
            initial_layout: vk::ImageLayout::UNDEFINED,
            final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
            ..Default::default()
        };
        let color_refs = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let subpass = vk::SubpassDescription {
            pipeline_bind_point: vk::PipelineBindPoint::GRAPHICS,
            color_attachment_count: 1,
            p_color_attachments: color_refs.as_ptr(),
            ..Default::default()
        };
        let dep = vk::SubpassDependency {
            src_subpass: vk::SUBPASS_EXTERNAL,
            dst_subpass: 0,
            src_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            dst_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            dst_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            ..Default::default()
        };
        device
            .create_render_pass(
                &vk::RenderPassCreateInfo {
                    attachment_count: 1,
                    p_attachments: &attachment,
                    subpass_count: 1,
                    p_subpasses: &subpass,
                    dependency_count: 1,
                    p_dependencies: &dep,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_render_pass: {e:?}"))
    }
}

fn create_pipeline(
    device: &ash::Device,
    render_pass: vk::RenderPass,
) -> Result<(vk::PipelineLayout, vk::Pipeline), String> {
    unsafe {
        let vert = spv_words(include_bytes!("../shaders/ui.vert.spv"));
        let frag = spv_words(include_bytes!("../shaders/ui.frag.spv"));

        let vert_mod = device
            .create_shader_module(
                &vk::ShaderModuleCreateInfo {
                    code_size: vert.len() * 4,
                    p_code: vert.as_ptr(),
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_shader_module(vert): {e:?}"))?;
        let frag_mod = device
            .create_shader_module(
                &vk::ShaderModuleCreateInfo {
                    code_size: frag.len() * 4,
                    p_code: frag.as_ptr(),
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_shader_module(frag): {e:?}"))?;

        let main = c"main";
        let stages = [
            vk::PipelineShaderStageCreateInfo {
                stage: vk::ShaderStageFlags::VERTEX,
                module: vert_mod,
                p_name: main.as_ptr(),
                ..Default::default()
            },
            vk::PipelineShaderStageCreateInfo {
                stage: vk::ShaderStageFlags::FRAGMENT,
                module: frag_mod,
                p_name: main.as_ptr(),
                ..Default::default()
            },
        ];

        let bindings = [
            vk::VertexInputBindingDescription {
                binding: 0,
                stride: 8,
                input_rate: vk::VertexInputRate::VERTEX,
                ..Default::default()
            },
            vk::VertexInputBindingDescription {
                binding: 1,
                stride: 48,
                input_rate: vk::VertexInputRate::INSTANCE,
                ..Default::default()
            },
        ];
        let attrs = [
            vk::VertexInputAttributeDescription {
                location: 0,
                binding: 0,
                format: vk::Format::R32G32_SFLOAT,
                offset: 0,
                ..Default::default()
            },
            vk::VertexInputAttributeDescription {
                location: 1,
                binding: 1,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: 0,
                ..Default::default()
            },
            vk::VertexInputAttributeDescription {
                location: 2,
                binding: 1,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: 16,
                ..Default::default()
            },
            vk::VertexInputAttributeDescription {
                location: 3,
                binding: 1,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: 32,
                ..Default::default()
            },
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo {
            vertex_binding_description_count: bindings.len() as u32,
            p_vertex_binding_descriptions: bindings.as_ptr(),
            vertex_attribute_description_count: attrs.len() as u32,
            p_vertex_attribute_descriptions: attrs.as_ptr(),
            ..Default::default()
        };
        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo {
            topology: vk::PrimitiveTopology::TRIANGLE_LIST,
            primitive_restart_enable: vk::FALSE,
            ..Default::default()
        };
        let viewport_state = vk::PipelineViewportStateCreateInfo {
            viewport_count: 1,
            scissor_count: 1,
            ..Default::default()
        };
        let raster = vk::PipelineRasterizationStateCreateInfo {
            depth_clamp_enable: vk::FALSE,
            rasterizer_discard_enable: vk::FALSE,
            polygon_mode: vk::PolygonMode::FILL,
            cull_mode: vk::CullModeFlags::NONE,
            front_face: vk::FrontFace::COUNTER_CLOCKWISE,
            depth_bias_enable: vk::FALSE,
            line_width: 1.0,
            ..Default::default()
        };
        let multisample = vk::PipelineMultisampleStateCreateInfo {
            rasterization_samples: vk::SampleCountFlags::TYPE_1,
            sample_shading_enable: vk::FALSE,
            min_sample_shading: 1.0,
            ..Default::default()
        };
        let blend_attachment = [vk::PipelineColorBlendAttachmentState {
            blend_enable: vk::TRUE,
            src_color_blend_factor: vk::BlendFactor::SRC_ALPHA,
            dst_color_blend_factor: vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
            color_blend_op: vk::BlendOp::ADD,
            src_alpha_blend_factor: vk::BlendFactor::ONE,
            dst_alpha_blend_factor: vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
            alpha_blend_op: vk::BlendOp::ADD,
            color_write_mask: vk::ColorComponentFlags::RGBA,
        }];
        let color_blend = vk::PipelineColorBlendStateCreateInfo {
            logic_op_enable: vk::FALSE,
            attachment_count: 1,
            p_attachments: blend_attachment.as_ptr(),
            ..Default::default()
        };
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo {
            dynamic_state_count: dynamic_states.len() as u32,
            p_dynamic_states: dynamic_states.as_ptr(),
            ..Default::default()
        };

        let push_range = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: 12,
        }];
        let layout_info = vk::PipelineLayoutCreateInfo {
            push_constant_range_count: push_range.len() as u32,
            p_push_constant_ranges: push_range.as_ptr(),
            ..Default::default()
        };
        let layout = device
            .create_pipeline_layout(&layout_info, None)
            .map_err(|e| format!("create_pipeline_layout: {e:?}"))?;

        let pipeline_info = vk::GraphicsPipelineCreateInfo {
            stage_count: stages.len() as u32,
            p_stages: stages.as_ptr(),
            p_vertex_input_state: &vertex_input,
            p_input_assembly_state: &input_assembly,
            p_viewport_state: &viewport_state,
            p_rasterization_state: &raster,
            p_multisample_state: &multisample,
            p_color_blend_state: &color_blend,
            p_dynamic_state: &dynamic,
            layout,
            render_pass,
            subpass: 0,
            ..Default::default()
        };

        let pipeline = device
            .create_graphics_pipelines(vk::PipelineCache::null(), &[pipeline_info], None)
            .map_err(|(_, e)| format!("create_graphics_pipelines: {e:?}"))?[0];

        device.destroy_shader_module(vert_mod, None);
        device.destroy_shader_module(frag_mod, None);

        Ok((layout, pipeline))
    }
}
