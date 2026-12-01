//! 签名表 —— 一条指令的完整括号。
//!
//! 一张表同时喂四处：翻译期逐格收参数、执行期返回值落到父节点哪几格、
//! 打印期把 IR 还原成源码、将来 GPU 化时每族摊多少字。
//! 加能力 = 加一行 + 一个 match 臂，别在别处开分支。

/// 参数的族。`None` 只用于占位。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    None,
    U32,
    Text,
}

/// 连续 `n` 格同族参数。
#[derive(Clone, Copy)]
pub struct Slot {
    pub ty: Type,
    pub n: u8,
}

#[derive(Clone, Copy)]
pub struct Sig {
    pub ret: Type,
    /// 返回几格；`None` 为 0。
    pub rc: u8,
    pub slots: &'static [Slot],
}

pub struct Row {
    pub name: &'static str,
    pub sig: Sig,
}

const fn s(ty: Type, n: u8) -> Slot {
    Slot { ty, n }
}

const T1: &[Slot] = &[s(Type::Text, 1)];
const N1: &[Slot] = &[s(Type::U32, 1)];
const TN: &[Slot] = &[s(Type::Text, 1), s(Type::U32, 1)];
const TNN: &[Slot] = &[s(Type::Text, 1), s(Type::U32, 1), s(Type::U32, 1)];
const NOP: &[Slot] = &[];

pub const ROWS: &[Row] = &[
    Row {
        name: "log",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: T1,
        },
    },
    Row {
        name: "set",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: TN,
        },
    },
    Row {
        name: "get",
        sig: Sig {
            ret: Type::U32,
            rc: 1,
            slots: T1,
        },
    },
    Row {
        name: "del",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: T1,
        },
    },
    Row {
        name: "arith",
        sig: Sig {
            ret: Type::U32,
            rc: 1,
            slots: TNN,
        },
    },
    Row {
        name: "cast",
        sig: Sig {
            ret: Type::Text,
            rc: 1,
            slots: N1,
        },
    },
    Row {
        name: "text",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: T1,
        },
    },
    Row {
        name: "cfg",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: TN,
        },
    },
    Row {
        name: "judge",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: N1,
        },
    },
    Row {
        name: "cfgget",
        sig: Sig {
            ret: Type::U32,
            rc: 1,
            slots: T1,
        },
    },
    Row {
        name: "clear",
        sig: Sig {
            ret: Type::None,
            rc: 0,
            slots: NOP,
        },
    },
];

pub fn row(name: &str) -> Option<(u16, &'static Row)> {
    ROWS.iter()
        .position(|r| r.name == name)
        .map(|i| (i as u16, &ROWS[i]))
}

/// 一条指令收几格参数。
pub fn slot_count(sig: &Sig) -> usize {
    sig.slots.iter().map(|s| s.n as usize).sum()
}

/// 把槽展开成逐格的族，翻译器与执行器都按这个下标对齐。
pub fn slot_types(sig: &Sig) -> Vec<Type> {
    let mut out = Vec::with_capacity(slot_count(sig));
    for slot in sig.slots {
        for _ in 0..slot.n {
            out.push(slot.ty);
        }
    }
    out
}
