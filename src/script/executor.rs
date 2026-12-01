//! 解释器：按顶层顺序求值。
//!
//! 每个节点先算子调用、把返回值覆盖进自己的槽，再执行本指令。
//! 顶层语句的返回值会打印出来（`$get hp` 单独一行就能看到数）。

use std::collections::HashMap;

use super::code::Code;
use super::signatures::{self, Type};

/// 一个槽的值。文本槽编译期存的是 `Code::texts` 下标，求值期才换成真文本。
#[derive(Clone, Debug, PartialEq)]
enum Val {
    N(u32),
    T(String),
}

impl Val {
    fn text(&self) -> String {
        match self {
            Val::N(n) => n.to_string(),
            Val::T(s) => s.clone(),
        }
    }

    fn num(&self) -> u32 {
        match self {
            Val::N(n) => *n,
            Val::T(s) => s.parse().unwrap_or(0),
        }
    }
}

pub struct Executor {
    vars: HashMap<String, u32>,
    cfg: HashMap<String, u32>,
    ui: HashMap<String, String>,
    /// `$judge` 判假时置起，当前这一段剩下的语句不再执行。
    stop: bool,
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
            cfg: HashMap::new(),
            ui: HashMap::new(),
            stop: false,
        }
    }

    pub fn run(&mut self, code: &Code, out: &mut String) -> Result<(), String> {
        self.stop = false;
        for &n in &code.top {
            if self.stop {
                break;
            }
            if let Some(v) = self.eval(code, n, 0)? {
                out.push_str(&v.text());
                out.push('\n');
            }
        }
        self.stop = false;
        Ok(())
    }

    fn eval(&mut self, code: &Code, node: u32, depth: u32) -> Result<Option<Val>, String> {
        if depth > 32 {
            return Err("expression nested too deep".into());
        }
        let inst = code
            .inst
            .get(node as usize)
            .ok_or_else(|| format!("bad node {node}"))?;
        let row = &signatures::ROWS[inst.row as usize];
        let types = signatures::slot_types(&row.sig);

        // 字面量先落成值
        let mut slots: Vec<Val> = inst
            .lit
            .iter()
            .enumerate()
            .map(|(i, &v)| match types.get(i) {
                Some(Type::Text) => Val::T(code.text(v).to_string()),
                _ => Val::N(v),
            })
            .collect();

        // 子调用覆盖对应槽
        for call in &inst.call {
            let v = self
                .eval(code, call.child, depth + 1)?
                .unwrap_or(Val::N(0));
            if let Some(slot) = slots.get_mut(call.first as usize) {
                *slot = v;
            }
        }

        match row.name {
            "log" => {
                // 输出走 stdout 语义，交给调用方的 out
                debug_assert_eq!(slots.len(), 1);
                Ok(Some(Val::T(format!("{}", slots[0].text()))))
            }
            "set" => {
                self.vars
                    .insert(slots[0].text(), slots[1].num());
                Ok(None)
            }
            "get" => Ok(Some(Val::N(
                self.vars.get(&slots[0].text()).copied().unwrap_or(0),
            ))),
            "del" => {
                self.vars.remove(&slots[0].text());
                Ok(None)
            }
            "arith" => {
                let op = slots[0].text();
                let (a, b) = (slots[1].num(), slots[2].num());
                let v = match op.as_str() {
                    "add" => a.wrapping_add(b),
                    "sub" => a.wrapping_sub(b),
                    "mul" => a.wrapping_mul(b),
                    "div" if b != 0 => a / b,
                    "mod" if b != 0 => a % b,
                    "lt" => (a < b) as u32,
                    "gt" => (a > b) as u32,
                    "le" => (a <= b) as u32,
                    "ge" => (a >= b) as u32,
                    "eq" => (a == b) as u32,
                    "ne" => (a != b) as u32,
                    "and" => (a != 0 && b != 0) as u32,
                    "or" => (a != 0 || b != 0) as u32,
                    _ => return Err(format!("$arith: bad op {op}")),
                };
                Ok(Some(Val::N(v)))
            }
            "cast" => Ok(Some(Val::T(format!("{}", slots[0].num())))),
            "clear" => {
                self.vars.clear();
                Ok(None)
            }
            "judge" => {
                if slots[0].num() == 0 {
                    self.stop = true;
                }
                Ok(None)
            }
            "cfg" => {
                self.cfg.insert(slots[0].text(), slots[1].num());
                Ok(None)
            }
            "cfgget" => Ok(Some(Val::N(
                self.cfg.get(&slots[0].text()).copied().unwrap_or(0),
            ))),
            // 文案先存起来，等宿主把字符串通道接上再取
            "text" => {
                self.ui.insert(slots[0].text(), slots[0].text());
                Ok(None)
            }
            other => Err(format!("executor: no arm for ${other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::script::executor::Executor;
    use crate::script::run_text;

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
    fn arith_prints_at_top_level() {
        let r = run_text("$arith mul 6 7").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn nested_cast_of_arith() {
        let r = run_text("$log { $cast { $arith mul 6 7 } }").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn nested_get_into_arith() {
        let r = run_text("$set hp 21\n$log { $cast { $arith mul { $get hp } 2 } }").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn deep_nesting() {
        let r = run_text("$log { $cast { $arith add { $arith mul 6 7 } { $arith sub 10 10 } } }")
            .unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn type_mismatch_is_compile_error() {
        let e = run_text("$log { $arith mul 6 7 }").unwrap_err();
        assert!(e.contains("expects Text, got U32"), "{e}");
    }

    #[test]
    fn state_survives_across_runs() {
        let mut ex = Executor::new();
        crate::script::run_with(&mut ex, "$set hp 42").unwrap();
        let r = crate::script::run_with(&mut ex, "$get hp").unwrap();
        assert_eq!(r.out, "42\n");
    }

    #[test]
    fn judge_stops_rest_of_list() {
        let r = run_text("$judge { $arith eq 1 2 }\n$log after").unwrap();
        assert_eq!(r.out, "");
        let r = run_text("$judge { $arith eq 1 1 }\n$log after").unwrap();
        assert_eq!(r.out, "after\n");
    }

    #[test]
    fn cfg_roundtrip() {
        let r = run_text("$cfg speed 12\n$cfgget speed").unwrap();
        assert_eq!(r.out, "12\n");
        let r = run_text("$cfgget missing").unwrap();
        assert_eq!(r.out, "0\n");
    }

    #[test]
    fn comparisons() {
        assert_eq!(run_text("$arith lt 1 2").unwrap().out, "1\n");
        assert_eq!(run_text("$arith gt 1 2").unwrap().out, "0\n");
        assert_eq!(run_text("$arith and 1 0").unwrap().out, "0\n");
    }

    #[test]
    fn quoted_text_keeps_spaces() {
        let r = run_text("$log \"a b\"").unwrap();
        assert_eq!(r.out, "a b\n");
    }

    #[test]
    fn last_text_slot_eats_rest() {
        let r = run_text("$log hello from nomilis").unwrap();
        assert_eq!(r.out, "hello from nomilis\n");
    }
}
