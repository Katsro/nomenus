//! 立即模式 UI 套件：按钮 / 标签 / 面板 / 滑条 / 开关。
//!
//! 只有两种图元：`kind = 3` 的实心矩形（12 个 f32 的实例）与 Cozette 6x13 位图文字
//! （`crate::push_text`）。坐标一律逻辑像素，原点在左上角、y 向下；屏幕尺寸由调用方
//! 每帧在 `begin` 里给，不做 dp 换算。
//!
//! 交互一帧一次：`begin` 收指针位置与左键是否按着；控件内部认「这一帧刚按下」
//! （`pressed` 的上升沿）。先调用的控件先吃掉这次按下，同一帧后面调用的控件就拿不到，
//! 所以叠在一起的控件不会同时响应。按住期间由吃下按下的那个控件保持按住态
//! （滑条靠它连续跟随），`pressed` 变回 false 时清空。
//!
//! 与 eubuleus `src/ui.rs` 的 `Kit` 相比，这里没有：内容外框与面板尺寸趋近、页宽动画、
//! 设置行 / 世界页 / mods / console / 输入框、逐像素图案背板。逐项渐显只保留透明度，
//! 没有上浮位移（调用点要位移就自己按 `fade_in` 的结果减）。
//!
//! 也没有键盘焦点：nomenus 只喂指针位置与按着状态，控件按「按下落在谁身上」路由，
//! 不画焦点框、不认方向键 / Tab。

#![allow(dead_code)]

use std::time::Instant;

use crate::cozette;
use crate::push_text;

/// 字形宽 / 高（逻辑像素，scale = 1）。数值与 `crate::cozette` 同源。
const GLYPH_W: f32 = cozette::W as f32;
const GLYPH_H: f32 = cozette::H as f32;

/// 按钮文字固定近白；按钮底色由调用点给，悬停提亮、按下压暗。
const INK: [f32; 4] = [0.95, 0.96, 0.98, 1.0];

/// 悬停表的一格：控件键 → 悬停值 + 最后一次出现的帧号。
#[derive(Clone, Copy)]
struct Hov {
    key: Key,
    v: f32,
    frame: u64,
}

/// 控件键：类别 + 两个 64 位分量。
///
/// 有名字的控件（按钮）用名字的 FNV-1a 哈希，同名按钮共享悬停与按住态；
/// 要各算各的就给不同的 label。没名字的控件（滑条 / 开关）用矩形的位模式，
/// 布局不变时跨帧稳定。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    kind: u8,
    a: u64,
    b: u64,
}

const K_BUTTON: u8 = 0;
const K_TRACK: u8 = 1;
const K_TOGGLE: u8 = 2;

fn fnv1a(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn named_key(kind: u8, name: &str) -> Key {
    Key {
        kind,
        a: fnv1a(name),
        b: 0,
    }
}

fn area_key(kind: u8, r: Rect) -> Key {
    Key {
        kind,
        a: ((r.x.to_bits() as u64) << 32) | r.y.to_bits() as u64,
        b: ((r.w.to_bits() as u64) << 32) | r.h.to_bits() as u64,
    }
}

/// 逻辑像素的矩形；`contains` 含边，和触摸落点的判定口径一致。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    /// 点是否落在矩形里（四条边都算命中）。
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    /// 四边各收 `d` 像素；收没了就是零宽 / 零高，不出现负数。
    pub fn inset(&self, d: f32) -> Self {
        Self::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(0.0),
            (self.h - 2.0 * d).max(0.0),
        )
    }
}

/// 立即模式套件。跨帧只记悬停值、按住 / 拖动状态与渐显计时；画面每帧重画。
pub struct Kit {
    /// 本帧的逻辑屏幕尺寸，`begin` 填。
    w: f32,
    h: f32,
    pointer: Option<(f32, f32)>,
    pressed: bool,
    /// 上一帧左键是否按着：用来认上升沿。
    was_pressed: bool,
    /// 这一帧刚按下时的位置；被某个控件取走后清空。
    press: Option<(f32, f32)>,
    /// 当前正被按住的控件（按下时认领，抬起时清空）。
    held: Option<Key>,
    /// 正在拖的滑条（滑条自己按住轨道后才有）。
    drag: Option<Key>,
    /// 悬停表：只留最近一帧出现过的控件，换页不会越积越多。
    hov: Vec<Hov>,
    frame: u64,
    last: Option<Instant>,
    dt: f32,
    /// 这一页开场以来经过的秒数（`reset_fade` 归零）。
    t: f32,
    /// 悬停趋近一个来回要多久（秒）；0 = 立即到位。
    pub hover_sec: f32,
    /// 逐项渐显：第 n 项延后 `n * fade_step` 秒开始，`fade_dur` 秒走完。
    pub fade_step: f32,
    pub fade_dur: f32,
    /// 滑条 / 开关的轨道色与强调色（按钮与面板的底色由调用点给）。
    pub track: [f32; 4],
    pub accent: [f32; 4],
}

impl Default for Kit {
    fn default() -> Self {
        Self::new()
    }
}

impl Kit {
    pub fn new() -> Self {
        Self {
            w: 0.0,
            h: 0.0,
            pointer: None,
            pressed: false,
            was_pressed: false,
            press: None,
            held: None,
            drag: None,
            hov: Vec::new(),
            frame: 0,
            last: None,
            dt: 0.0,
            t: 0.0,
            hover_sec: 0.15,
            fade_step: 0.035,
            fade_dur: 0.22,
            track: [0.14, 0.19, 0.24, 1.0],
            accent: [0.34, 0.74, 0.44, 1.0],
        }
    }

    /// 每帧开始：喂进这一帧的输入（逻辑像素）并推进动画计时。
    ///
    /// 一帧只能调一次。`pointer` 是手指 / 鼠标的当前位置（没有指针就是 `None`），
    /// `pressed` 是左键 / 单指当前是否按着；按下与抬起由它的跨帧变化推出来。
    pub fn begin(&mut self, w: f32, h: f32, pointer: Option<(f32, f32)>, pressed: bool) {
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0.0, |l| now.duration_since(l).as_secs_f32());
        self.last = Some(now);
        // 和 eubuleus 同一个上限：卡一帧不至于把动画一次跳完。
        self.dt = dt.min(0.05);
        self.w = w;
        self.h = h;
        self.pointer = pointer;
        self.pressed = pressed;
        self.press = if pressed && !self.was_pressed {
            pointer
        } else {
            None
        };
        self.was_pressed = pressed;
        if !pressed {
            self.held = None;
            self.drag = None;
        }
        self.frame += 1;
        self.t += self.dt;
        // 上一帧没再出现的控件丢掉悬停值；收缩只在 begin 里做，绘制期间只增改。
        let frame = self.frame;
        self.hov.retain(|e| e.frame + 1 >= frame);
    }

    /// 本帧的逻辑屏幕尺寸。
    pub fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }

    /// 翻页时调：渐显计时归零，下一帧从第一项开始重新渐显。
    pub fn reset_fade(&mut self) {
        self.t = 0.0;
    }

    /// 第 `order` 项的渐显系数（0..1）。调用点把它乘进颜色的 alpha；
    /// 需要上浮位移就自己乘一个像素值。
    pub fn fade_in(&self, order: usize) -> f32 {
        if self.fade_dur <= 0.0 {
            return 1.0;
        }
        let start = order as f32 * self.fade_step;
        ((self.t - start) / self.fade_dur).clamp(0.0, 1.0)
    }

    /// 纯色矩形（套件内部全走它，调用点画分隔线 / 背板也能用）。
    pub fn rect(&mut self, inst: &mut Vec<[f32; 12]>, r: Rect, color: [f32; 4]) {
        push_rect(inst, r, color);
    }

    /// 面板：纯色底 + 顶边一道细高光。eubuleus 的逐像素图案背板没有搬，
    /// 这里只靠高光把面板和背后的场景分开；尺寸完全由调用点给。
    pub fn panel(&mut self, inst: &mut Vec<[f32; 12]>, r: Rect, color: [f32; 4]) {
        push_rect(inst, r, color);
        if r.w > 2.0 && r.h > 2.0 {
            let mut hi = shade(color, 1.9);
            hi[3] = color[3] * 0.35;
            push_rect(inst, Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, 1.0), hi);
        }
    }

    /// 一行文字，左上角对齐。字宽 / 行高按 Cozette 的 6 x 13 逻辑像素算。
    pub fn label(
        &mut self,
        inst: &mut Vec<[f32; 12]>,
        x: f32,
        y: f32,
        text: &str,
        scale: f32,
        color: [f32; 4],
    ) {
        push_text(inst, text, x, y, scale, color);
    }

    /// 按钮：底色 = 调用点给的颜色，悬停提亮、按住压暗。
    ///
    /// 按下即触发、不等到抬起（和 eubuleus 的 `hit` 同一口径）。
    /// 返回 true 表示这一下按下落在按钮上并被它吃掉（只在按下的那一帧为真）。
    pub fn button(
        &mut self,
        inst: &mut Vec<[f32; 12]>,
        r: Rect,
        label: &str,
        color: [f32; 4],
    ) -> bool {
        let key = named_key(K_BUTTON, label);
        let eaten = self.take_press(r, key);
        let down = self.held == Some(key);
        // 按住时悬停值仍趋近 1，抬起后自然落回，不会闪。
        let hv = self.hover_step(key, self.hovered(r));
        let hot = lerp4(color, shade(color, 1.55), hv);
        let face = if down { shade(color, 0.72) } else { hot };
        push_rect(inst, r, face);
        // 顶边一道亮线，给按钮一点厚度。
        if r.h > 3.0 {
            let mut hi = shade(face, 1.35);
            hi[3] = face[3] * 0.55;
            push_rect(
                inst,
                Rect::new(r.x + 1.0, r.y + 1.0, (r.w - 2.0).max(0.0), 1.0),
                hi,
            );
        }
        let pad = (r.h * 0.18).max(4.0);
        let base = (r.h * 0.45 / GLYPH_H).clamp(1.0, 6.0);
        let s = fit_scale(label, (r.w - pad * 2.0).max(1.0), base);
        let tw = text_width(label, s);
        let ty = r.y + (r.h - GLYPH_H * s) * 0.5;
        let mut ink = INK;
        ink[3] = color[3];
        push_text(inst, label, r.x + (r.w - tw) * 0.5, ty, s, ink);
        eaten
    }

    /// 滑条：轨道占满 `r`，`v` 是 0..1 的比例。按在轨道上立即跳到按下的位置，
    /// 按住移动时连续跟随；`v` 只在拖动时被改写，其余时候由调用点保持。
    ///
    /// 返回 true 表示这次按下 / 拖动被滑条吃掉（值不一定变，比如按在滑块当前位置）。
    pub fn slider(&mut self, inst: &mut Vec<[f32; 12]>, r: Rect, v: &mut f32) -> bool {
        let key = area_key(K_TRACK, r);
        let mut eaten = self.take_press(r, key);
        if eaten {
            self.drag = Some(key);
        }
        let mut next = *v;
        if self.drag == Some(key) && self.pressed {
            if let Some((px, _)) = self.pointer {
                if r.w > 0.0 {
                    next = ((px - r.x) / r.w).clamp(0.0, 1.0);
                }
                eaten = true;
            }
        }
        if (next - *v).abs() > f32::EPSILON {
            *v = next;
        }
        // 值钳在 0..1，位置按钳过的值算，画出来和拖动结果一致。
        let frac = v.clamp(0.0, 1.0);

        let cy = r.y + r.h * 0.5;
        let th = (r.h * 0.12).clamp(2.0, r.h.max(2.0));
        let hv = self.hover_step(key, self.hovered(r) || self.drag == Some(key));
        let base = lerp4(self.track, shade(self.track, 1.3), hv);
        push_rect(inst, Rect::new(r.x, cy - th * 0.5, r.w, th), base);
        let accent = lerp4(self.accent, shade(self.accent, 1.2), hv);
        push_rect(inst, Rect::new(r.x, cy - th * 0.5, r.w * frac, th), accent);
        let kw = (r.h * 0.35).clamp(4.0, (r.w * 0.3).max(4.0));
        let kh = (r.h * 0.8).max(2.0);
        let kx = r.x + (r.w - kw) * frac;
        push_rect(
            inst,
            Rect::new(kx, cy - kh * 0.5, kw, kh),
            lerp4(accent, shade(accent, 1.35), hv),
        );
        eaten
    }

    /// 开关：轨道 + 一块滑块，按一下就翻。没有滑块位移动画（只有悬停提亮）。
    ///
    /// 返回 true 表示这一下按下被它吃掉（同时 `on` 已翻转）。
    pub fn toggle(&mut self, inst: &mut Vec<[f32; 12]>, r: Rect, on: &mut bool) -> bool {
        let key = area_key(K_TOGGLE, r);
        let eaten = self.take_press(r, key);
        if eaten {
            *on = !*on;
        }
        let hv = self.hover_step(key, self.hovered(r));
        let base = if *on { self.accent } else { self.track };
        let face = lerp4(base, shade(base, 1.35), hv);
        push_rect(inst, r, face);
        let pad = (r.h * 0.15).max(1.0);
        let kd = (r.h - pad * 2.0).max(1.0);
        let kx = if *on { r.right() - pad - kd } else { r.x + pad };
        let knob = if self.held == Some(key) {
            shade(INK, 0.8)
        } else {
            INK
        };
        push_rect(inst, Rect::new(kx, r.y + pad, kd, kd), knob);
        eaten
    }

    /// 取走这一帧的按下；落点不在 `r` 里就返回 false（按下留给后面的控件）。
    /// 取走的这个控件成为按住者，直到 `begin` 看到抬起。
    fn take_press(&mut self, r: Rect, key: Key) -> bool {
        let Some((px, py)) = self.press else {
            return false;
        };
        if !r.contains(px, py) {
            return false;
        }
        self.press = None;
        self.held = Some(key);
        true
    }

    fn hovered(&self, r: Rect) -> bool {
        self.pointer.is_some_and(|(px, py)| r.contains(px, py))
    }

    fn hov_value(&self, key: Key) -> f32 {
        self.hov.iter().find(|e| e.key == key).map_or(0.0, |e| e.v)
    }

    fn hov_put(&mut self, key: Key, v: f32) {
        if let Some(e) = self.hov.iter_mut().find(|e| e.key == key) {
            e.v = v;
            e.frame = self.frame;
        } else {
            self.hov.push(Hov {
                key,
                v,
                frame: self.frame,
            });
        }
    }

    /// 悬停值向 1 / 0 趋近一帧，并写回悬停表。
    fn hover_step(&mut self, key: Key, hot: bool) -> f32 {
        let v = approach(
            self.hov_value(key),
            if hot { 1.0 } else { 0.0 },
            self.dt,
            self.hover_sec,
        );
        self.hov_put(key, v);
        v
    }
}

/// 一行文字占的宽（逻辑像素）；与 `push_text` 的步进一致，按字符数算。
pub fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * GLYPH_W * scale
}

/// 一行文字占的高（逻辑像素）。
pub fn text_height(scale: f32) -> f32 {
    GLYPH_H * scale
}

/// 矩形实例：`[cx, cy, halfW, 3.0, 0, 0, 0, halfH, r, g, b, a]`。
fn push_rect(inst: &mut Vec<[f32; 12]>, r: Rect, c: [f32; 4]) {
    inst.push([
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        r.w * 0.5,
        3.0,
        0.0,
        0.0,
        0.0,
        r.h * 0.5,
        c[0],
        c[1],
        c[2],
        c[3],
    ]);
}

/// 指数趋近：`sec` 秒一个来回；`sec <= 0` 直接到位。
fn approach(cur: f32, target: f32, dt: f32, sec: f32) -> f32 {
    if sec <= 0.0 {
        return target;
    }
    let k = 1.0 - (-dt.min(0.05) / (sec / 3.0)).exp();
    let v = cur + (target - cur) * k;
    if (target - v).abs() < 0.002 {
        target
    } else {
        v
    }
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// 只改 RGB 明度，alpha 原样带着；超过 1 截断。
fn shade(c: [f32; 4], k: f32) -> [f32; 4] {
    [
        (c[0] * k).min(1.0),
        (c[1] * k).min(1.0),
        (c[2] * k).min(1.0),
        c[3],
    ]
}

/// 缩到能塞进 `max_w`；字体最小就是 1 倍，塞不下就让它溢出。
fn fit_scale(text: &str, max_w: f32, base: f32) -> f32 {
    let full = text_width(text, 1.0);
    if full <= 0.0 {
        return base;
    }
    base.min((max_w / full).max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 喂一帧输入；`down` 从 false 变 true 的那一帧就是按下。
    fn frame(kit: &mut Kit, p: Option<(f32, f32)>, down: bool) {
        kit.begin(1000.0, 500.0, p, down);
    }

    #[test]
    fn rect_contains_includes_edges() {
        let r = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert!(r.contains(10.0, 20.0));
        assert!(r.contains(40.0, 60.0));
        assert!(r.contains(25.0, 30.0));
        assert!(!r.contains(9.9, 30.0));
        assert!(!r.contains(40.1, 30.0));
        assert_eq!(r.center(), (25.0, 40.0));
        assert_eq!(r.inset(5.0), Rect::new(15.0, 25.0, 20.0, 30.0));
    }

    #[test]
    fn press_is_eaten_by_only_one_widget() {
        let mut kit = Kit::new();
        let mut inst = Vec::new();
        let r = Rect::new(0.0, 0.0, 100.0, 40.0);
        frame(&mut kit, Some((50.0, 20.0)), false);
        frame(&mut kit, Some((50.0, 20.0)), true);
        assert!(kit.button(&mut inst, r, "a", [0.2, 0.3, 0.4, 1.0]));
        assert!(!kit.button(&mut inst, r, "b", [0.2, 0.3, 0.4, 1.0]));
        // 按住不放的下一帧不再触发。
        frame(&mut kit, Some((50.0, 20.0)), true);
        assert!(!kit.button(&mut inst, r, "a", [0.2, 0.3, 0.4, 1.0]));
        // 按下在按钮外：不吃。
        frame(&mut kit, Some((500.0, 500.0)), false);
        frame(&mut kit, Some((500.0, 500.0)), true);
        assert!(!kit.button(&mut inst, r, "a", [0.2, 0.3, 0.4, 1.0]));
    }

    #[test]
    fn slider_follows_pointer_and_release_ends_drag() {
        let mut kit = Kit::new();
        let mut inst = Vec::new();
        let r = Rect::new(0.0, 0.0, 100.0, 20.0);
        let mut v = 0.0;
        frame(&mut kit, Some((25.0, 10.0)), false);
        frame(&mut kit, Some((25.0, 10.0)), true);
        assert!(kit.slider(&mut inst, r, &mut v));
        assert!((v - 0.25).abs() < 1e-4);
        // 按住移动：拖动继续，值跟着走。
        frame(&mut kit, Some((75.0, 10.0)), true);
        assert!(kit.slider(&mut inst, r, &mut v));
        assert!((v - 0.75).abs() < 1e-4);
        // 轨道右端：钳到 1。
        frame(&mut kit, Some((140.0, 10.0)), true);
        assert!(kit.slider(&mut inst, r, &mut v));
        assert!((v - 1.0).abs() < 1e-4);
        // 抬起后移动指针：值不动，也不再吃事件。
        frame(&mut kit, Some((10.0, 10.0)), false);
        assert!(!kit.slider(&mut inst, r, &mut v));
        assert!((v - 1.0).abs() < 1e-4);
        // 按在轨道外：不吃。
        frame(&mut kit, Some((150.0, 10.0)), true);
        assert!(!kit.slider(&mut inst, r, &mut v));
    }

    #[test]
    fn toggle_flips_once_per_press() {
        let mut kit = Kit::new();
        let mut inst = Vec::new();
        let r = Rect::new(0.0, 0.0, 60.0, 30.0);
        let mut on = false;
        frame(&mut kit, Some((30.0, 15.0)), false);
        frame(&mut kit, Some((30.0, 15.0)), true);
        assert!(kit.toggle(&mut inst, r, &mut on));
        assert!(on);
        frame(&mut kit, Some((30.0, 15.0)), true);
        assert!(!kit.toggle(&mut inst, r, &mut on));
        assert!(on);
        frame(&mut kit, Some((30.0, 15.0)), false);
        frame(&mut kit, Some((30.0, 15.0)), true);
        assert!(kit.toggle(&mut inst, r, &mut on));
        assert!(!on);
    }

    #[test]
    fn fade_in_is_staggered_by_index() {
        let mut kit = Kit::new();
        kit.fade_step = 0.1;
        kit.fade_dur = 0.2;
        kit.t = 0.15;
        assert!((kit.fade_in(0) - 0.75).abs() < 1e-4);
        assert!((kit.fade_in(1) - 0.25).abs() < 1e-4);
        assert_eq!(kit.fade_in(2), 0.0);
        // 关掉动画就是全程 1。
        kit.fade_dur = 0.0;
        assert_eq!(kit.fade_in(3), 1.0);
        // 翻页归零。
        kit.fade_dur = 0.2;
        kit.reset_fade();
        assert_eq!(kit.fade_in(0), 0.0);
    }

    #[test]
    fn hover_approach_moves_toward_target() {
        let v = approach(0.0, 1.0, 1.0 / 60.0, 0.15);
        assert!(v > 0.0 && v < 1.0);
        assert_eq!(approach(0.4, 0.4, 1.0 / 60.0, 0.15), 0.4);
        assert_eq!(approach(0.0, 1.0, 1.0 / 60.0, 0.0), 1.0);
    }

    #[test]
    fn text_metrics_match_the_glyph_grid() {
        assert_eq!(text_width("abc", 2.0), 36.0);
        assert_eq!(text_height(2.0), 26.0);
        // 放不下时保持 1 倍，不缩到 0。
        assert_eq!(fit_scale("abcd", 6.0, 3.0), 1.0);
        assert_eq!(fit_scale("ab", 24.0, 3.0), 2.0);
    }
}
