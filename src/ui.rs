//! 游戏内的页面栈。全部用现有的矩形实例 + Cozette 文字画，不依赖宿主壳。
//!
//! 三个页面：MAIN（标题 + START）、HUD（右上角暂停钮）、PAUSE（继续 / 回主菜单）。
//! 触摸先给 UI 过一遍，UI 不吃才轮到摇杆。

use std::sync::atomic::{AtomicI32, Ordering};

use crate::push_text;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Main,
    Hud,
    Pause,
}

static PAGE: AtomicI32 = AtomicI32::new(0);

pub fn page() -> Page {
    match PAGE.load(Ordering::Relaxed) {
        1 => Page::Hud,
        2 => Page::Pause,
        _ => Page::Main,
    }
}

pub fn set_page(p: Page) {
    PAGE.store(
        match p {
            Page::Main => 0,
            Page::Hud => 1,
            Page::Pause => 2,
        },
        Ordering::Relaxed,
    );
}

/// 游戏输入是否应当生效（只有 HUD 页）。
pub fn game_input() -> bool {
    page() == Page::Hud
}

struct Btn {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &'static str,
}

impl Btn {
    fn hit(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

/// 页面上的按钮；按逻辑屏幕尺寸摆。
fn buttons(w: f32, h: f32) -> Vec<Btn> {
    let bw = (w * 0.28).clamp(180.0, 420.0);
    let bh = (h * 0.11).clamp(56.0, 96.0);
    let cx = (w - bw) * 0.5;
    match page() {
        Page::Main => vec![
            Btn {
                x: cx,
                y: h * 0.56,
                w: bw,
                h: bh,
                label: "START",
            },
            Btn {
                x: cx,
                y: h * 0.56 + bh * 1.35,
                w: bw,
                h: bh * 0.8,
                label: "DEBUG",
            },
        ],
        Page::Pause => vec![
            Btn {
                x: cx,
                y: h * 0.46,
                w: bw,
                h: bh,
                label: "RESUME",
            },
            Btn {
                x: cx,
                y: h * 0.46 + bh * 1.35,
                w: bw,
                h: bh,
                label: "MAIN MENU",
            },
        ],
        Page::Hud => vec![Btn {
            x: w - bh * 1.6,
            y: bh * 0.35,
            w: bh * 1.25,
            h: bh * 0.85,
            label: "II",
        }],
    }
}

/// 触摸先过 UI。返回 true 表示这一下被 UI 吃掉了，不要再喂摇杆。
pub fn click(w: f32, h: f32, x: f32, y: f32) -> bool {
    for (i, b) in buttons(w, h).iter().enumerate() {
        if !b.hit(x, y) {
            continue;
        }
        match (page(), i) {
            (Page::Main, 0) => set_page(Page::Hud),
            (Page::Main, 1) => {
                crate::debug::next_mode();
            }
            (Page::Hud, 0) => set_page(Page::Pause),
            (Page::Pause, 0) => set_page(Page::Hud),
            (Page::Pause, 1) => set_page(Page::Main),
            _ => {}
        }
        return true;
    }
    false
}

fn rect(inst: &mut Vec<[f32; 12]>, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
    inst.push([
        x + w * 0.5,
        y + h * 0.5,
        w * 0.5,
        3.0,
        0.0,
        0.0,
        0.0,
        h * 0.5,
        c[0],
        c[1],
        c[2],
        c[3],
    ]);
}

/// 把当前页面画进实例表。`inst` 里已经有的内容先画，所以这里天然盖在上面。
pub fn draw(inst: &mut Vec<[f32; 12]>, w: f32, h: f32) {
    match page() {
        Page::Hud => {
            for b in buttons(w, h) {
                rect(inst, b.x, b.y, b.w, b.h, [1.0, 1.0, 1.0, 0.16]);
                let s = (b.h / 14.0).max(1.0);
                let tw = b.label.len() as f32 * 6.0 * s;
                push_text(
                    inst,
                    b.label,
                    b.x + (b.w - tw) * 0.5,
                    b.y + (b.h - 13.0 * s) * 0.5,
                    s,
                    [1.0, 0.9, 0.6, 0.9],
                );
            }
        }
        Page::Main | Page::Pause => {
            // 整屏压暗
            rect(inst, 0.0, 0.0, w, h, [0.04, 0.05, 0.07, 0.92]);

            let title = if page() == Page::Main { "NOMENUS" } else { "PAUSED" };
            let ts = (h / 90.0).max(2.0);
            let tw = title.len() as f32 * 6.0 * ts;
            push_text(
                inst,
                title,
                (w - tw) * 0.5,
                h * 0.30,
                ts,
                [0.94, 0.95, 0.98, 1.0],
            );

            // 当前视图模式，放在按钮下面
            let mode = crate::debug::name();
            let ms = 2.0;
            let mw = mode.len() as f32 * 6.0 * ms;
            push_text(
                inst,
                mode,
                (w - mw) * 0.5,
                h * 0.56 + (h * 0.11).clamp(56.0, 96.0) * 2.4,
                ms,
                [0.55, 0.75, 0.95, 1.0],
            );

            for b in buttons(w, h) {
                rect(inst, b.x, b.y, b.w, b.h, [1.0, 1.0, 1.0, 0.10]);
                rect(inst, b.x, b.y, b.w, 2.0, [1.0, 0.78, 0.25, 0.8]);
                let s = (b.h / 26.0).max(1.0);
                let tw = b.label.len() as f32 * 6.0 * s;
                push_text(
                    inst,
                    b.label,
                    b.x + (b.w - tw) * 0.5,
                    b.y + (b.h - 13.0 * s) * 0.5,
                    s,
                    [1.0, 0.78, 0.25, 1.0],
                );
            }
        }
    }
}
