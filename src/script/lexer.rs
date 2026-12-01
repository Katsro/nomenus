//! 词法：把源码切成一行一句的记号。
//!
//! 规则（与 talish 一致）：
//! - 一行一句，空格分词，`#` 到行尾是注释
//! - `{` `}` 是记号本身，翻译器靠它们识别子调用；深度不为 0 的行与下一行拼接
//! - `"..."` 里的空格与 `#` 不切

/// 一条语句 = 一串记号（含 `{` `}`）。空行与纯注释行不产生语句。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stmt {
    pub line: u32,
    pub words: Vec<String>,
}

pub fn text(src: &str) -> Result<Vec<Stmt>, String> {
    let mut out = Vec::new();
    let mut buf: Vec<String> = Vec::new();
    let mut start_line = 0u32;
    let mut depth = 0i32;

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

        for w in &words {
            match w.as_str() {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth < 0 {
                        return Err(format!("line {line}: unexpected }}"));
                    }
                }
                _ => {}
            }
            buf.push(w.clone());
        }

        if depth == 0 {
            out.push(Stmt {
                line: start_line,
                words: std::mem::take(&mut buf),
            });
        }
    }

    if depth != 0 {
        return Err(format!("line {start_line}: unbalanced {{ }}"));
    }
    Ok(out)
}

/// 把一行切成记号，去掉行尾注释。`{` `}` 单独成词。
fn split_line(raw: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;

    for c in raw.chars() {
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
    fn joins_braced_lines_and_keeps_braces() {
        let s = text("$log {\n  $cast\n  42\n}\n").unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].words, vec!["$log", "{", "$cast", "42", "}"]);
    }

    #[test]
    fn rejects_unbalanced_braces() {
        assert!(text("$log {\n 42\n").is_err());
        assert!(text("$log }\n").is_err());
    }
}
