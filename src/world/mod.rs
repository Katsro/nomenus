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

/// 节点 `n`（最低置位 `b`）的第 k 个孩子。
///
/// 照 `eubuleus/res/world.slang` 的 `nodeChild`：孩子号由位运算给出，不是 `n..n+7`。
/// 最低置位说明孩子在下一层（`b >> 3`）。
pub fn node_child(n: u32, b: u32, k: u32) -> u32 {
    let m = b >> 1;
    (n & !b)
        | (m >> 2)
        | if k & 1 != 0 { b } else { 0 }
        | if k & 2 != 0 { m } else { 0 }
        | if k & 4 != 0 { m >> 1 } else { 0 }
}

/// 一块 16³ 的格子，落堆后正好 2048 字 = 8 KiB（两槽塞一个 u32）。
///
/// 一个 16 位槽同时装两样东西：
///
/// ```text
/// bit 15               bit 14..0
/// ┌────────────────────┬─────────────────────┐
/// │ 同质位 CELL_SKIP    │ 共槽那个叶的值（瓦片号）│
/// └────────────────────┴─────────────────────┘
/// ```
///
/// 整块同质时不占槽，只用一个头字表达。
#[derive(Clone)]
pub struct Chunk {
    /// 槽号 = 叶号 >> 1，共 4096 个。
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

    /// 落堆后的字数：两槽一个 u32。
    pub fn words(&self) -> usize {
        CELLS / 2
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
        // 只动低 15 位：高端那个同质位属于共槽的节点
        self.slots[slot] = (self.slots[slot] & CELL_SKIP) | (voxel & CELL_LEAF);
    }

    /// 节点 n（最低置位 b）的八个孩子都取得到值且相等 ⇒ 置同质位。
    ///
    /// 只置 bit15：低 15 位是共槽那个叶的值，整槽赋值会把它抹掉。
    fn set_skip(&mut self, n: u32, b: u32) {
        let mut val = 0u16;
        let mut uni = true;
        for k in 0..8u32 {
            let c = node_child(n, b, k);
            let w = self.slots[(c >> 1) as usize];
            // 子是节点时，它自己得先均匀过，否则它没有「值」可比
            if c & 1 == 0 && w & CELL_SKIP == 0 {
                uni = false;
                break;
            }
            let v = w & CELL_LEAF;
            if k == 0 {
                val = v;
            } else if v != val {
                uni = false;
                break;
            }
        }
        if uni {
            self.slots[(n >> 1) as usize] |= CELL_SKIP;
        }
    }

    /// 自下而上置同质位；根一旦均匀，整块折叠成一个头字。
    ///
    /// 顺序不能反：第 l 层要用第 l-1 层的结果判断孩子有没有唯一值。
    pub fn rebuild(&mut self) {
        if self.is_uniform() {
            return;
        }
        for l in 0..4u32 {
            let b = 1u32 << (3 * l + 3);
            let count = CELLS as u32 / b;
            for j in 0..count {
                self.set_skip(b + j * 2 * b, b);
            }
        }
        // 头字只是 RAM 侧的缓存：槽里保留带同质位的完整表示，
        // 这样 `pack()` 与 GPU 写出的 2048 字逐字一致。
        let root = self.slots[(4096 >> 1) as usize];
        if root & CELL_SKIP != 0 {
            self.head = 0x8000_0000 | (root & CELL_LEAF) as u32;
        }
    }
}

impl Chunk {
    /// 用一份 eval 程序生成整块：每格跑一次，结果就是瓦片号。
    /// GPU 侧 `gen.comp` 跑的是同一份编码，两侧逐字比对靠它。
    pub fn generate(prog: &crate::eval::Program, seed: u32) -> Self {
        let mut c = Chunk::empty();
        let mut vals = vec![0i32; prog.names.len()];
        for y in 0..SIDE {
            for z in 0..SIDE {
                for x in 0..SIDE {
                    for (i, name) in prog.names.iter().enumerate() {
                        vals[i] = match name.as_str() {
                            "x" => x,
                            "y" => y,
                            "z" => z,
                            "seed" => seed as i32,
                            _ => 0,
                        };
                    }
                    let v = prog.run(&vals).unwrap_or(0).max(0) as u16;
                    if v != 0 {
                        c.set(x, y, z, v);
                    }
                }
            }
        }
        c.rebuild();
        c
    }

    /// 硬编码的演示地形，留着给测试用。
    pub fn demo() -> Self {
        let mut c = Chunk::empty();
        for y in 0..SIDE {
            for z in 0..SIDE {
                for x in 0..SIDE {
                    let v: u16 = if y == 0 {
                        1
                    } else if z == 8 && (4..12).contains(&x) && (1..=3).contains(&y) {
                        2
                    } else {
                        0
                    };
                    if v != 0 {
                        c.set(x, y, z, v);
                    }
                }
            }
        }
        c.rebuild();
        c
    }

    /// 落堆后的 2048 字。同质块按头字展开。
    pub fn pack(&self) -> Vec<u32> {
        let mut out = vec![0u32; CELLS / 2];
        for (i, w) in out.iter_mut().enumerate() {
            *w = self.slots[2 * i] as u32 | ((self.slots[2 * i + 1] as u32) << 16);
        }
        out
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
    fn children_sit_one_level_down() {
        let root = 4096u32;
        let b = 4096u32;
        let kids: Vec<u32> = (0..8).map(|k| node_child(root, b, k)).collect();
        assert_eq!(kids.len(), 8);
        for c in &kids {
            // 孩子的最低置位应是 b >> 3
            let low = c & c.wrapping_neg();
            assert_eq!(low, b >> 3, "child {c} at wrong level");
        }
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

#[cfg(test)]
mod gen_tests {
    use super::*;

    #[test]
    fn generate_from_program() {
        let p = crate::eval::Program::compile("y == 0 ? 3 : 0").unwrap();
        let c = Chunk::generate(&p, 0);
        for x in 0..SIDE {
            assert_eq!(c.get(x, 0, 0), 3, "x={x} y=0");
            assert_eq!(c.get(x, 1, 0), 0, "x={x} y=1");
        }
        // pack 与 get 必须同源：逐个槽位回读
        let words = c.pack();
        for y in 0..SIDE {
            for z in 0..SIDE {
                for x in 0..SIDE {
                    let leaf = leaf_index(x, y, z);
                    let slot = (leaf >> 1) as usize;
                    let w = words[slot / 2];
                    let got = if slot % 2 == 0 { w & 0xFFFF } else { w >> 16 } as u16;
                    // 槽里带着同质位，比较时只看低 15 位
                    assert_eq!(got & CELL_LEAF, c.get(x, y, z), "pack {x},{y},{z}");
                }
            }
        }

        // 落堆槽按莫顿序排，不能按 x 顺序推字，逐格核对
        for y in 0..SIDE {
            for z in 0..SIDE {
                for x in 0..SIDE {
                    let want: u16 = if y == 0 { 3 } else { 0 };
                    assert_eq!(c.get(x, y, z), want, "cell {x},{y},{z}");
                }
            }
        }
    }
}
