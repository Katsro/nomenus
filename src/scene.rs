//! 把一块 16³ 画到屏幕上。
//!
//! 现在是**正交俯视 + 固定相机**的第一步：地面按格子铺方片，高处的实心格按
//! y 向上偏移一点，形成「墙比地高」的观感。没有光照、没有透视、没有面剔除。

use crate::world::{Chunk, SIDE};

/// 一格在屏幕上占多少逻辑像素。
const TILE: f32 = 28.0;
/// 每升高一格，屏幕上往上挪多少像素（俯视下的假高度）。
const RISE: f32 = 14.0;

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

/// 画出整块。相机固定在世界原点那一块的中心。
pub fn draw_chunk(inst: &mut Vec<[f32; 12]>, chunk: &Chunk, w: f32, h: f32) {
    let half = SIDE as f32 * 0.5;
    let ox = w * 0.5 - half * TILE;
    let oy = h * 0.5 - half * TILE;

    // 地面层：y = 0 是玩法层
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

    // 高处：从高到低画，低层盖住高层，形成简单的前后关系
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
