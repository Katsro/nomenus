//! 区块存储，照 `eubuleus/docs/tech/skip-and-dda.md` 的口径。
//!
//! 一块 = 16³ = 4096 格，格是 16 位槽：
//!
//! ```text
//! bit 15         bit 14..0
//! ┌──────────────┬───────────────────────┐
//! │ 同质位         │ 共槽那个叶的值（瓦片号）  │
//! └──────────────┴───────────────────────┘
//! ```
//!
//! 槽号 = 叶号 >> 1：树在 `[1, 8192)` 的号空间里，叶是奇数号、内部节点是偶数号，
//! 一个 16 位槽同时装「节点那一位」和「共槽那个叶的值」。
//!
//! nomenus 与 eubuleus 的差别只有三处：
//! - y = 0 是**玩法层**（地表），y > 0 只参与遮挡与视觉
//! - 没有子模型、没有粗级
//! - 世界 xz 在 65536 格回绕（4096 块 × 16 格）

pub const SIDE: i32 = 16;
pub const CELLS: usize = (SIDE * SIDE * SIDE) as usize;

pub const CELL_SKIP: u16 = 0x8000;
pub const CELL_LEAF: u16 = 0x7FFF;

/// 把 4 位值的各位摊到 bit1/4/7/10。
pub fn spread4(v: u32) -> u32 {
    let v = v & 0xF;
    ((v & 1) << 1) | ((v & 2) << 3) | ((v & 4) << 5) | ((v & 8) << 7)
}

/// 格 (x,y,z) 的叶号（奇数）。
pub fn leaf_index(x: i32, y: i32, z: i32) -> u32 {
    1 | spread4(x as u32) | (spread4(y as u32) << 1) | (spread4(z as u32) << 2)
}

/// 含 `leaf` 的第 `l` 层节点号：l = 0/1/2/3 ⇒ 一轴跨 2/4/8/16 个叶。
pub fn node_at(leaf: u32, l: u32) -> u32 {
    let b = 1u32 << (3 * l + 3);
    (leaf & !(b - 1)) | b
}

/// 一块 16³ 的格子。
///
/// 整块同质时只用一个头字表达，4096 个槽全部清零 —— 天空、整块岩石都是这种情况。
/// 序标记的跳空树留到射线那一步再加：现在是格级存储，射线会逐格走。
pub struct Chunk {
    /// 槽号 = 叶号 >> 1，共 4096 个；格值只有低 15 位。
    slots: Box<[u16; CELLS]>,
    /// 高位置起 = 整块同质，低 15 位是那个值。
    head: u32,
}

impl Chunk {
    pub fn empty() -> Self {
        Self {
            slots: Box::new([0; CELLS]),
            head: 0x8000_0000,
        }
    }

    pub fn is_uniform(&self) -> bool {
        self.head & 0x8000_0000 != 0
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if self.is_uniform() {
            return (self.head & CELL_LEAF as u32) as u16;
        }
        self.slots[(leaf_index(x, y, z) >> 1) as usize] & CELL_LEAF
    }

    /// 写一格。同质块先展开成满槽，否则整块的值会被这一格抹掉。
    pub fn set(&mut self, x: i32, y: i32, z: i32, voxel: u16) {
        if self.is_uniform() {
            let fill = (self.head & CELL_LEAF as u32) as u16;
            self.slots.fill(fill);
            self.head = 0;
        }
        let slot = (leaf_index(x, y, z) >> 1) as usize;
        self.slots[slot] = voxel & CELL_LEAF;
    }

    /// 收起同质块：4096 格全等就折叠成一个头字。
    pub fn rebuild(&mut self) {
        if self.is_uniform() {
            return;
        }
        let first = self.slots[0] & CELL_LEAF;
        if self.slots.iter().all(|v| v & CELL_LEAF == first) {
            self.head = 0x8000_0000 | first as u32;
            self.slots.fill(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_index_is_odd_and_distinct() {
        assert_eq!(leaf_index(0, 0, 0), 1);
        assert_eq!(leaf_index(1, 0, 0), 3);
        assert_eq!(leaf_index(0, 1, 0), 5);
        assert_eq!(leaf_index(0, 0, 1), 9);
        assert_eq!(leaf_index(15, 15, 15), 8191);
        assert_eq!(leaf_index(1, 0, 0) & 1, 1);
    }

    #[test]
    fn node_at_encodes_level() {
        let leaf = leaf_index(3, 7, 9);
        assert_eq!(node_at(leaf, 0), (leaf & !7) | 8);
        assert_eq!(node_at(leaf, 3), 4096);
    }

    #[test]
    fn set_get_roundtrip() {
        let mut c = Chunk::empty();
        c.set(3, 0, 7, 5);
        assert_eq!(c.get(3, 0, 7), 5);
        assert_eq!(c.get(4, 0, 7), 0);
        assert!(!c.is_uniform());
    }

    #[test]
    fn uniform_chunk_collapses_after_rebuild() {
        let mut c = Chunk::empty();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    c.set(x, y, z, 2);
                }
            }
        }
        c.rebuild();
        assert!(c.is_uniform());
        assert_eq!(c.get(0, 0, 0), 2);
        assert_eq!(c.get(15, 15, 15), 2);
    }

    #[test]
    fn empty_chunk_stays_uniform() {
        let mut c = Chunk::empty();
        c.rebuild();
        assert!(c.is_uniform());
        assert_eq!(c.get(8, 8, 8), 0);
    }
}

/// 世界 xz 的边长（格）：65536 = 4096 块 × 16 格，与 eubuleus 同一口径。
pub const WRAP: i32 = 65536;
pub const CHUNKS: i32 = WRAP / SIDE;

/// 世界坐标折进 65536 的那一圈。
pub fn wrap(v: i32) -> i32 {
    v.rem_euclid(WRAP)
}

/// 世界格坐标 → 块坐标。
pub fn chunk_of(v: i32) -> i32 {
    wrap(v) / SIDE
}

/// 世界格坐标 → 块内坐标。
pub fn cell_of(v: i32) -> i32 {
    wrap(v) % SIDE
}

/// 区块表。key 是块坐标（已折圈），值是 16³ 的格子。
pub struct World {
    map: std::collections::HashMap<(i32, i32), Chunk>,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> Self {
        Self {
            map: std::collections::HashMap::new(),
        }
    }

    pub fn chunk(&self, cx: i32, cz: i32) -> Option<&Chunk> {
        self.map.get(&(cx.rem_euclid(CHUNKS), cz.rem_euclid(CHUNKS)))
    }

    /// 取不到就地建一块空的。
    pub fn chunk_mut(&mut self, cx: i32, cz: i32) -> &mut Chunk {
        self.map
            .entry((cx.rem_euclid(CHUNKS), cz.rem_euclid(CHUNKS)))
            .or_insert_with(Chunk::empty)
    }

    /// 世界坐标读写；y 不折圈，越界返回 0 / 忽略。
    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if !(0..SIDE).contains(&y) {
            return 0;
        }
        match self.chunk(chunk_of(x), chunk_of(z)) {
            Some(c) => c.get(cell_of(x), y, cell_of(z)),
            None => 0,
        }
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, v: u16) {
        if !(0..SIDE).contains(&y) {
            return;
        }
        let (cx, cz) = (chunk_of(x), chunk_of(z));
        let (lx, lz) = (cell_of(x), cell_of(z));
        self.chunk_mut(cx, cz).set(lx, y, lz, v);
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod world_tests {
    use super::*;

    #[test]
    fn wrap_folds_both_directions() {
        assert_eq!(wrap(0), 0);
        assert_eq!(wrap(-1), WRAP - 1);
        assert_eq!(wrap(WRAP), 0);
        assert_eq!(chunk_of(-1), CHUNKS - 1);
        assert_eq!(cell_of(-1), SIDE - 1);
    }

    #[test]
    fn set_get_across_chunk_border() {
        let mut w = World::new();
        w.set(15, 0, 15, 3);
        w.set(16, 0, 16, 4);
        assert_eq!(w.get(15, 0, 15), 3);
        assert_eq!(w.get(16, 0, 16), 4);
        assert_eq!(w.len(), 2);
        // 从负方向数回来是同一格
        assert_eq!(w.get(16 - WRAP, 0, 16 - WRAP), 4);
    }

    #[test]
    fn y_outside_chunk_is_ignored() {
        let mut w = World::new();
        w.set(0, 16, 0, 9);
        assert_eq!(w.get(0, 16, 0), 0);
        assert!(w.is_empty());
    }
}
