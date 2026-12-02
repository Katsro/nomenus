//! 调试绘制层：视图模式与叠加参考线。
//!
//! 模式由 HUD 之外的「调试」按钮循环切换。叠加层只画参考物（区块边框、
//! 格线、原点十字），不参与玩法，也不改世界。

use std::sync::atomic::{AtomicI32, Ordering};

use crate::world::SIDE;

const NAMES: [&str; 5] = ["NORMAL", "GROUND", "HEIGHT", "GRID", "DEBUG"];

static MODE: AtomicI32 = AtomicI32::new(0);

pub fn mode() -> i32 {
    MODE.load(Ordering::Relaxed)
}

pub fn next_mode() -> i32 {
    let m = (mode() + 1) % NAMES.len() as i32;
    MODE.store(m, Ordering::Relaxed);
    m
}

pub fn name() -> &'static str {
    NAMES[mode() as usize]
}

/// 是否画地面层 / 高处层。
pub fn want_ground() -> bool {
    mode() != 2
}

pub fn want_height() -> bool {
    mode() >= 1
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

/// 叠加参考线。`origin` 是区块左上角在屏幕上的位置，`tile` 是一格的像素宽。
pub fn overlay(
    inst: &mut Vec<[f32; 12]>,
    origin: (f32, f32),
    tile: f32,
    rise: f32,
) {
    let mode = mode();
    if mode < 3 {
        return;
    }
    let (ox, oy) = origin;
    let span = SIDE as f32 * tile;

    if mode == 3 {
        // 格线
        for i in 0..=SIDE {
            let t = i as f32 * tile;
            rect(inst, ox + t, oy, 1.0, span, [1.0, 1.0, 1.0, 0.10]);
            rect(inst, ox, oy + t, span, 1.0, [1.0, 1.0, 1.0, 0.10]);
        }
        return;
    }

    // DEBUG：区块边框 + 原点十字 + 格线
    for i in 0..=SIDE {
        let t = i as f32 * tile;
        rect(inst, ox + t, oy, 1.0, span, [1.0, 1.0, 1.0, 0.08]);
        rect(inst, ox, oy + t, span, 1.0, [1.0, 1.0, 1.0, 0.08]);
    }
    let edge = [0.30, 0.90, 1.00, 0.85];
    rect(inst, ox, oy, span, 2.0, edge);
    rect(inst, ox, oy + span - 2.0, span, 2.0, edge);
    rect(inst, ox, oy, 2.0, span, edge);
    rect(inst, ox + span - 2.0, oy, 2.0, span, edge);

    // 原点 (0,0) 那一格的十字，方向靠长短区分：横长竖短
    let c = [1.0, 0.35, 0.35, 1.0];
    rect(inst, ox - tile * 0.5, oy + tile * 0.5 - 1.0, tile * 2.0, 2.0, c);
    rect(inst, ox + tile * 0.5 - 1.0, oy - tile * 0.5, 2.0, tile * 2.0, c);

    // 高度刻度：每格高度的参考线（右侧）
    let _ = rise;
}
