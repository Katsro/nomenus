//! 解释器：按顶层顺序走节点，一条指令一个分支。
//!
//! 现在只有平面的结算指令（还没有嵌套调用），返回值直接打出来。
//! 等 `Call` 接上，`get` / `arith` 的返回值就改成回填父节点。

use std::collections::HashMap;

use super::code::Code;
use super::signatures;

pub struct Executor {
    vars: HashMap<String, u32>,
}

impl Default for Executor {
    fn default() -> Self {
        Self::new()
    }
}

impl Executor {
    pub fn new() -> Self {
        Self {
            vars: HashMap::new(),
        }
    }

    pub fn run(&mut self, code: &Code, out: &mut String) -> Result<(), String> {
        for &n in &code.top {
            self.step(code, n, out)?;
        }
        Ok(())
    }

    fn step(&mut self, code: &Code, node: u32, out: &mut String) -> Result<(), String> {
        let inst = code
            .inst
            .get(node as usize)
            .ok_or_else(|| format!("bad node {node}"))?;
        let row = &signatures::ROWS[inst.row as usize];

        match row.name {
            "log" => {
                out.push_str(code.text(inst.lit[0]));
                out.push('\n');
            }
            "set" => {
                self.vars
                    .insert(code.text(inst.lit[0]).to_string(), inst.lit[1]);
            }
            "get" => {
                let v = self
                    .vars
                    .get(code.text(inst.lit[0]))
                    .copied()
                    .unwrap_or(0);
                out.push_str(&format!("{v}\n"));
            }
            "del" => {
                self.vars.remove(code.text(inst.lit[0]));
            }
            "arith" => {
                let op = code.text(inst.lit[0]);
                let (a, b) = (inst.lit[1], inst.lit[2]);
                let v = match op {
                    "add" => a.wrapping_add(b),
                    "sub" => a.wrapping_sub(b),
                    "mul" => a.wrapping_mul(b),
                    "div" if b != 0 => a / b,
                    "mod" if b != 0 => a % b,
                    _ => return Err(format!("$arith: bad op {op}")),
                };
                out.push_str(&format!("{v}\n"));
            }
            "cast" => {
                out.push_str(code.text(inst.lit[0]));
                out.push('\n');
            }
            "clear" => {
                self.vars.clear();
            }
            // 已入表、还没有副作用：UI 文案与配置格要等宿主接上
            "text" | "cfg" => {}
            other => return Err(format!("executor: no arm for ${other}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::script::run_text;
    use crate::script::executor::Executor;

    #[test]
    fn logs_text() {
        assert_eq!(run_text("$log hi").unwrap().out, "hi\n");
    }

    #[test]
    fn set_then_get() {
        let r = run_text("$set hp 42\n$get hp").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn arith_and_clear() {
        let r = run_text("$set a 7\n$arith mul 6 7\n$clear\n$get a").unwrap();
        assert_eq!(r.out, "42\n0\n");
    }

    #[test]
    fn last_text_slot_eats_rest() {
        let r = run_text("$log hello from nomilis").unwrap();
        assert_eq!(r.out, "hello from nomilis\n");
    }

    #[test]
    fn state_survives_across_runs() {
        let mut ex = Executor::new();
        crate::script::run_with(&mut ex, "$set hp 42").unwrap();
        let r = crate::script::run_with(&mut ex, "$get hp").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn quoted_text_keeps_spaces() {
        let r = run_text("$log \"a b\"").unwrap();
        assert_eq!(r.out, "a b\n");
    }
}
