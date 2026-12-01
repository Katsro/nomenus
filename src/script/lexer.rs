//! 词法：把源码切成一行一句的记号。
//!
//! 规则（与 talish 一致）：
//! - 一行一句，空格分词，`#` 到行尾是注释
//! - `{}` 成对：`{` 结尾的行与下一行拼接，直到 `}` 收尾。用来折长句
//! - `"..."` 里的空格与 `#` 不切

/// 一条语句 = 一串记号。空行与纯注释行不产生语句。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stmt {
    pub line: u32,
    pub words: Vec<String>,
}

pub fn text(src: &str) -> Result<Vec<Stmt>, String> {
    let mut out = Vec::new();
    let mut buf: Vec<String> = Vec::new();
    let mut start_line = 0u32;
    let mut depth = 0u32;

    for (i, raw) in src.lines().enumerate() {
        let line = i as u32 + 1;
        let words = split_line(raw)?;

        if words.is_empty() {
            continue;
        }

        if depth == 0 {
            start_line = line;
            buf.clear();
        }

        let open = words.iter().filter(|w| w.as_str() == "{").count() as u32;
        let close = words.iter().filter(|w| w.as_str() == "}").count() as u32;

        for w in words {
            if w == "{" || w == "}" {
                continue;
            }
            buf.push(w);
        }

        depth += open;
        depth = depth.saturating_sub(close);

        if depth == 0 {
            if buf.is_empty() {
                return Err(format!("line {line}: empty statement"));
            }
            out.push(Stmt {
                line: start_line,
                words: std::mem::take(&mut buf),
            });
        } else if open > 0 && depth == open && buf.len() > 1 {
            // 允许多层 `{}`，只要最终配平
        }
    }

    if depth != 0 {
        return Err(format!("line {start_line}: unbalanced {{ }}"));
    }
    Ok(out)
}

/// 把一行切成记号，去掉行尾注释。
fn split_line(raw: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = raw.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '#' if !quoted => break,
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            '{' | '}' if !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
                words.push(c.to_string());
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if quoted {
        return Err("unterminated string".into());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_comments_and_blank_lines() {
        let s = text("# header\n\n$log hi  # trailing\n").unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].words, vec!["$log", "hi"]);
        assert_eq!(s[0].line, 3);
    }

    #[test]
    fn keeps_spaces_inside_quotes() {
        let s = text("$log \"a b c\"\n").unwrap();
        assert_eq!(s[0].words, vec!["$log", "\"a b c\""]);
    }

    #[test]
    fn joins_braced_lines() {
        let s = text("$set {\n  name\n  42\n}\n").unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].words, vec!["$set", "name", "42"]);
    }

    #[test]
    fn rejects_unbalanced_braces() {
        assert!(text("$set {\n 1\n").is_err());
    }
}
