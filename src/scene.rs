//! 把一块 16³ 画到屏幕上。
//!
//! 现在是**正交俯视 + 固定相机**的第一步：地面按格子铺方片，高处的实心格按
//! y 向上偏移一点，形成「墙比地高」的观感。没有光照、没有透视、没有面剔除。

use crate::world::{Chunk, SIDE};

/// 一格在屏幕上占多少逻辑像素。
pub const TILE: f32 = 28.0;
/// 每升高一格，屏幕上往上挪多少像素（俯视下的假高度）。
pub const RISE: f32 = 14.0;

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

/// 瓦片号 → 颜色。规矩先定死，等 Lua 注册表接上再换。
fn color_of(v: u16) -> [f32; 4] {
    match v {
        1 => [0.20, 0.28, 0.22, 1.0], // 地面
        2 => [0.55, 0.42, 0.28, 1.0], // 墙
        _ => [0.35, 0.35, 0.40, 1.0],
    }
}

fn lift(c: [f32; 4], k: f32) -> [f32; 4] {
    [
        (c[0] * k).min(1.0),
        (c[1] * k).min(1.0),
        (c[2] * k).min(1.0),
        c[3],
    ]
}

/// 屏幕点 → 世界格（只算地面层，不考虑高度）。
pub fn pick(sx: f32, sy: f32, w: f32, h: f32) -> Option<(i32, i32)> {
    let (ox, oy) = origin(w, h);
    let x = ((sx - ox) / TILE).floor();
    let z = ((sy - oy) / TILE).floor();
    if (0.0..SIDE as f32).contains(&x) && (0.0..SIDE as f32).contains(&z) {
        Some((x as i32, z as i32))
    } else {
        None
    }
}

pub fn origin(w: f32, h: f32) -> (f32, f32) {
    let half = SIDE as f32 * 0.5;
    (w * 0.5 - half * TILE, h * 0.5 - half * TILE)
}

/// 画出整块。相机固定在世界原点那一块的中心。
pub fn draw_chunk(inst: &mut Vec<[f32; 12]>, chunk: &Chunk, w: f32, h: f32) {
    let (ox, oy) = origin(w, h);

    // 地面层：y = 0 是玩法层
    if crate::debug::want_ground() {
        for z in 0..SIDE {
            for x in 0..SIDE {
                let v = chunk.get(x, 0, z);
                if v != 0 {
                    let px = ox + x as f32 * TILE;
                    let py = oy + z as f32 * TILE;
                    rect(inst, px, py, TILE, TILE, color_of(v));
                }
            }
        }
    }

    // 选中的格子：四条边亮起来，方便肉眼核对拾取对不对
    if let Some((px, pz)) = crate::pick_tile() {
        let x = ox + px as f32 * TILE;
        let y = oy + pz as f32 * TILE;
        let c = [1.0, 0.95, 0.4, 1.0];
        rect(inst, x, y, TILE, 2.0, c);
        rect(inst, x, y + TILE - 2.0, TILE, 2.0, c);
        rect(inst, x, y, 2.0, TILE, c);
        rect(inst, x + TILE - 2.0, y, 2.0, TILE, c);
    }

    // 高处：从高到低画，低层盖住高层，形成简单的前后关系
    if crate::debug::want_height() {
        for y in (1..SIDE).rev() {
            for z in 0..SIDE {
                for x in 0..SIDE {
                    let v = chunk.get(x, y, z);
                    if v == 0 {
                        continue;
                    }
                    let px = ox + x as f32 * TILE;
                    let py = oy + z as f32 * TILE - y as f32 * RISE;
                    // 越高的部分越亮，制造一点体积感
                    let k = 1.0 + (y as f32) * 0.08;
                    rect(inst, px, py, TILE, TILE, lift(color_of(v), k));
                }
            }
        }
    }

    crate::debug::overlay(inst, (ox, oy), TILE, RISE);
}
