//! 翻译器：语句 → 树形 IR。
//!
//! 逐句按签名表收参数、核族；对不上整句作废，内层一个字节都不产出。

use super::code::{Code, Inst};
use super::lexer;
use super::signatures::{self, Type};

pub fn text(src: &str) -> Result<Code, String> {
    let stmts = lexer::text(src)?;
    let mut code = Code::default();

    for st in stmts {
        let head = &st.words[0];
        let name = head
            .strip_prefix('$')
            .ok_or_else(|| format!("line {}: statement must start with $, got {head}", st.line))?;

        let (idx, row) = signatures::row(name)
            .ok_or_else(|| format!("line {}: unknown command ${name}", st.line))?;

        let want = signatures::slot_count(&row.sig);
        let got = st.words.len() - 1;
        // 末尾是文本槽时可以多吃词，其余槽必须一一对上
        let tail_text = row
            .sig
            .slots
            .last()
            .map(|s| s.ty == Type::Text)
            .unwrap_or(false);
        if got < want || (got > want && !tail_text) {
            return Err(format!(
                "line {}: ${name} takes {want} slot(s), got {got}",
                st.line
            ));
        }

        let mut lit = Vec::with_capacity(want);
        let mut k = 1;
        let last = row.sig.slots.len().saturating_sub(1);
        for (si, slot) in row.sig.slots.iter().enumerate() {
            for _ in 0..slot.n {
                // 末尾的文本槽吃剩余全部词：`$log hello from nomilis` 不必加引号
                if si == last && slot.ty == Type::Text {
                    let rest = st.words[k..].join(" ");
                    k = st.words.len();
                    code.texts.push(unquote(&rest));
                    lit.push((code.texts.len() - 1) as u32);
                    continue;
                }
                let w = &st.words[k];
                k += 1;
                lit.push(match slot.ty {
                    Type::Text => {
                        code.texts.push(unquote(w));
                        (code.texts.len() - 1) as u32
                    }
                    Type::U32 => parse_num(w, st.line)?,
                    Type::None => 0,
                });
            }
        }

        code.inst.push(Inst {
            row: idx,
            lit,
            call: Vec::new(),
        });
        code.top.push((code.inst.len() - 1) as u32);
    }

    Ok(code)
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
        return u32::from_str_radix(hex, 16)
            .map_err(|_| format!("line {line}: bad hex literal {w}"));
    }
    if w.contains('.') {
        let v: f64 = w
            .parse()
            .map_err(|_| format!("line {line}: bad decimal literal {w}"))?;
        return Ok((v * 65536.0).round() as u32);
    }
    w.parse::<u32>()
        .map_err(|_| format!("line {line}: bad number {w}"))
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
}
