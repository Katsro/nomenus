//! 翻译器：语句 → 树形 IR。
//!
//! 逐句按签名表收参数、核族；`{ ... }` 是子调用，递归下降。
//! 对不上整句作废。返回族必须与父节点对应槽的族一致，否则当场报错 ——
//! 这是把 `$log { $arith mul 6 7 }` 挡在编译期的原因（算术回数字，文本槽要文本）。

use super::code::{Call, Code, Inst};
use super::lexer;
use super::signatures::{self, Type};

pub fn text(src: &str) -> Result<Code, String> {
    let stmts = lexer::text(src)?;
    let mut p = Parser {
        code: Code::default(),
    };
    for st in stmts {
        let mut pos = 0;
        let node = p.stmt(&st.words, &mut pos, st.line)?;
        if pos != st.words.len() {
            return Err(format!("line {}: trailing tokens", st.line));
        }
        p.code.top.push(node);
    }
    Ok(p.code)
}

#[derive(Clone)]
enum Arg {
    Lit(String),
    Node(u32),
}

struct Parser {
    code: Code,
}

impl Parser {
    /// 读一条语句：`$name` 加若干参数，停在 `}` 或末尾（不消费 `}`）。
    fn stmt(&mut self, words: &[String], pos: &mut usize, line: u32) -> Result<u32, String> {
        let head = words
            .get(*pos)
            .ok_or_else(|| format!("line {line}: empty statement"))?;
        let name = head
            .strip_prefix('$')
            .ok_or_else(|| format!("line {line}: statement must start with $, got {head}"))?;
        let (row_idx, row) = signatures::row(name)
            .ok_or_else(|| format!("line {line}: unknown command ${name}"))?;
        *pos += 1;

        let mut args = Vec::new();
        while let Some(w) = words.get(*pos) {
            if w == "}" {
                break;
            }
            if w == "{" {
                let child = self.group(words, pos, line)?;
                args.push(Arg::Node(child));
            } else {
                args.push(Arg::Lit(w.clone()));
                *pos += 1;
            }
        }

        self.check_and_build(row_idx, name, args, line)
    }

    fn group(&mut self, words: &[String], pos: &mut usize, line: u32) -> Result<u32, String> {
        *pos += 1; // 吃掉 '{'
        let node = self.stmt(words, pos, line)?;
        if words.get(*pos).map(|s| s.as_str()) != Some("}") {
            return Err(format!("line {line}: unbalanced {{ }}"));
        }
        *pos += 1;
        Ok(node)
    }

    fn check_and_build(
        &mut self,
        row_idx: u16,
        name: &str,
        args: Vec<Arg>,
        line: u32,
    ) -> Result<u32, String> {
        let row = &signatures::ROWS[row_idx as usize];
        let types = signatures::slot_types(&row.sig);
        let want = types.len();
        let tail_text = types.last() == Some(&Type::Text);

        if args.len() < want {
            return Err(format!(
                "line {line}: ${name} takes {want} slot(s), got {}",
                args.len()
            ));
        }
        if args.len() > want && !tail_text {
            return Err(format!(
                "line {line}: ${name} takes {want} slot(s), got {}",
                args.len()
            ));
        }

        let mut lit = Vec::with_capacity(want);
        let mut call = Vec::new();
        let mut ai = 0;

        for (si, ty) in types.iter().enumerate() {
            let last = si + 1 == want;
            match args.get(ai).cloned() {
                Some(Arg::Node(child)) => {
                    let ret = signatures::ROWS[self.code.inst[child as usize].row as usize]
                        .sig
                        .ret;
                    if ret != *ty {
                        return Err(format!(
                            "line {line}: slot {} of ${name} expects {ty:?}, got {ret:?}",
                            si + 1
                        ));
                    }
                    call.push(Call {
                        first: si as u8,
                        child,
                    });
                    lit.push(0);
                    ai += 1;
                }
                Some(Arg::Lit(w)) => {
                    if *ty == Type::Text && last && args.len() > want {
                        let mut rest = String::new();
                        for a in &args[ai..] {
                            if let Arg::Lit(s) = a {
                                if !rest.is_empty() {
                                    rest.push(' ');
                                }
                                rest.push_str(&unquote(s));
                            }
                        }
                        ai = args.len();
                        self.code.texts.push(rest);
                        lit.push((self.code.texts.len() - 1) as u32);
                    } else {
                        lit.push(self.literal(&w, *ty, line, name, si)?);
                        ai += 1;
                    }
                }
                None => {
                    return Err(format!(
                        "line {line}: ${name} takes {want} slot(s), got {}",
                        args.len()
                    ))
                }
            }
        }

        self.code.inst.push(Inst {
            row: row_idx,
            lit,
            call,
        });
        Ok((self.code.inst.len() - 1) as u32)
    }

    fn literal(
        &mut self,
        w: &str,
        ty: Type,
        line: u32,
        name: &str,
        si: usize,
    ) -> Result<u32, String> {
        match ty {
            Type::Text => {
                self.code.texts.push(unquote(w));
                Ok((self.code.texts.len() - 1) as u32)
            }
            Type::U32 => parse_num(w, line).map_err(|e| format!("${name} slot {}: {e}", si + 1)),
            Type::None => Ok(0),
        }
    }
}

/// 去掉包裹的引号；没有引号原样返回。
fn unquote(w: &str) -> String {
    if w.len() >= 2 && w.starts_with('"') && w.ends_with('"') {
        w[1..w.len() - 1].to_string()
    } else {
        w.to_string()
    }
}

/// 整数原样；带小数点的是 Q16 原始位（`0.5` ⇒ 32768）。
fn parse_num(w: &str, line: u32) -> Result<u32, String> {
    if let Some(hex) = w.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).map_err(|_| format!("bad hex literal {w}"));
    }
    if w.contains('.') {
        let v: f64 = w
            .parse()
            .map_err(|_| format!("bad decimal literal {w}"))?;
        return Ok((v * 65536.0).round() as u32);
    }
    w.parse::<u32>().map_err(|_| format!("bad number {w}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_one_line() {
        let c = text("$log hi").unwrap();
        assert_eq!(c.inst.len(), 1);
        assert_eq!(c.top, vec![0]);
        assert_eq!(c.text(0), "hi");
    }

    #[test]
    fn rejects_unknown_command() {
        let e = text("$nope 1").unwrap_err();
        assert!(e.contains("unknown command"), "{e}");
    }

    #[test]
    fn rejects_wrong_arity() {
        let e = text("$log").unwrap_err();
        assert!(e.contains("takes 1 slot(s), got 0"), "{e}");
    }

    #[test]
    fn rejects_missing_dollar() {
        let e = text("log hi").unwrap_err();
        assert!(e.contains("must start with $"), "{e}");
    }

    #[test]
    fn parses_decimal_as_q16() {
        let c = text("$set hp 0.5").unwrap();
        assert_eq!(c.inst[0].lit[1], 32768);
    }

    #[test]
    fn nests_child_nodes() {
        let c = text("$log { $cast 7 }").unwrap();
        assert_eq!(c.inst.len(), 2);
        assert_eq!(c.top, vec![1]);
        assert_eq!(c.inst[1].call.len(), 1);
        assert_eq!(c.inst[1].call[0].first, 0);
        assert_eq!(c.inst[1].call[0].child, 0);
    }
}
