//! nomilis 脚本层。
//!
//! 结构与 eubuleus 的 talish 同构：词法 → 树形 IR → 签名表 → 树遍历解释。
//! 差别只在表里有什么：这里只有 nomenus 真有的能力。

pub mod code;
pub mod executor;
pub mod lexer;
pub mod signatures;
pub mod translator;

use code::Code;

/// 一段脚本跑完后的结果。
#[derive(Debug)]
pub struct Run {
    /// `$log` 累积出来的文本，按行。
    pub out: String,
}

/// 编译 + 执行，一次性。测试走这一条。
pub fn run_text(src: &str) -> Result<Run, String> {
    let mut ex = executor::Executor::new();
    run_with(&mut ex, src)
}

/// 在给定执行器上跑一段。调试通道靠它把变量表跨命令留住。
pub fn run_with(ex: &mut executor::Executor, src: &str) -> Result<Run, String> {
    let code = translator::text(src)?;
    let mut out = String::new();
    ex.run(&code, &mut out)?;
    Ok(Run { out })
}

pub fn compile(src: &str) -> Result<Code, String> {
    translator::text(src)
}
