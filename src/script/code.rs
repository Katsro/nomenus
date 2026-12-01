//! 一段程序 = 摊平的节点表 + 顶层顺序。
//!
//! 嵌套靠 `Call` 里的下标，不靠容器套容器 —— 节点表是 `Vec`，遍历时只按下标跳。

/// 一段脚本编译后的全部内容。
#[derive(Clone, Debug, Default)]
pub struct Code {
    pub inst: Vec<Inst>,
    /// 顶层执行顺序（节点下标）。
    pub top: Vec<u32>,
    /// 字符串池。`lit` 里存的是下标。
    pub texts: Vec<String>,
}

impl Code {
    pub fn text(&self, idx: u32) -> &str {
        self.texts.get(idx as usize).map(|s| s.as_str()).unwrap_or("")
    }
}

/// 一个节点：一条指令 + 它的字面量槽。
#[derive(Clone, Debug)]
pub struct Inst {
    /// 指令在 `signatures::ROWS` 里的下标。
    pub row: u16,
    /// 各槽的字面量。文本槽存 `Code::texts` 的下标；数值槽存原始位（Q16）。
    pub lit: Vec<u32>,
    /// 子调用：把子节点的返回值覆盖到 `first` 起的若干格。
    pub call: Vec<Call>,
}

#[derive(Clone, Copy, Debug)]
pub struct Call {
    pub first: u8,
    pub child: u32,
}
