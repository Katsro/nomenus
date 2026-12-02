//! 表达式 VM，shape 照 talish 的 `eval`：编译成定长指令，值栈求值。
//!
//! 指令 **两字**：`(op, arg)`。算子只认整数，所有量都是 i32。
//! 这样同一份程序将来能原样塞进 GPU：着色器里一个 switch 就是解释器。
//!
//! 现在支持：常量、变量（x / y / z / seed 或自定义）、四则、比较、逻辑、三目 `?:`。

/// 判别值与 `shaders/gen.comp` 里的常量一一对应，**顺序不能改**。
///
/// 两边各有一份解释器（Rust 与 GLSL），改任何算子都要同步：
///
/// ```text
/// 判别值  Rust        GLSL 常量    栈效应
/// 0       Lit         OP_LIT      → v
/// 1       Var         OP_VAR      → v
/// 2..6    Add..Mod    OP_ADD..    a b → a op b
/// 7/8     Min/Max     OP_MIN/MAX  a b → min/max
/// 9/18    Neg/Not     OP_NEG/NOT  a → 一元
/// 10..15  Lt..Ne      OP_LT..NE   a b → 0/1
/// 16/17   And/Or      OP_AND/OR   a b → 0/1
/// 19      Select      OP_SELECT   cond then else → then/else
/// ```
///
/// 曾经出过的错：Select 的弹栈序（else 被当条件）在 Rust 修了、GLSL 没同步。
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    /// 压常量（arg）
    Lit,
    /// 压变量（arg 是变量名在 `Program::names` 里的下标）
    Var,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Min,
    Max,
    Neg,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    Not,
    /// 栈顶三格：cond a b → cond ? a : b
    Select,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub code: Vec<(Op, i32)>,
    pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Num(i32),
    Name(String),
    Sym(&'static str),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let bytes: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let s: String = bytes[start..i].iter().collect();
            out.push(Tok::Num(s.parse().map_err(|_| format!("bad number {s}"))?));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            out.push(Tok::Name(bytes[start..i].iter().collect()));
        } else {
            // 双字符优先
            let two: String = bytes[i..(i + 2).min(bytes.len())].iter().collect();
            let sym: &'static str = match two.as_str() {
                "&&" => "&&", "||" => "||", "==" => "==", "!=" => "!=",
                "<=" => "<=", ">=" => ">=",
                _ => {
                    i += 1;
                    match c {
                        '+' => "+", '-' => "-", '*' => "*", '/' => "/", '%' => "%",
                        '(' => "(", ')' => ")", '<' => "<", '>' => ">", '!' => "!",
                        '?' => "?", ':' => ":",
                        _ => return Err(format!("unexpected char {c}")),
                    }
                }
            };
            if sym.len() == 2 {
                i += 2;
            }
            out.push(Tok::Sym(sym));
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    prog: Program,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat(&mut self, sym: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(s)) if *s == sym) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn emit(&mut self, op: Op, arg: i32) {
        self.prog.code.push((op, arg));
    }

    /// 三目最低，其次 || &&，比较，加减，乘除，一元。
    fn expr(&mut self) -> Result<(), String> {
        self.or_expr()?;
        if self.eat("?") {
            self.expr()?;
            if !self.eat(":") {
                return Err("expected ':'".into());
            }
            self.expr()?;
            self.emit(Op::Select, 0);
        }
        Ok(())
    }

    fn or_expr(&mut self) -> Result<(), String> {
        self.and_expr()?;
        while self.eat("||") {
            self.and_expr()?;
            self.emit(Op::Or, 0);
        }
        Ok(())
    }

    fn and_expr(&mut self) -> Result<(), String> {
        self.cmp_expr()?;
        while self.eat("&&") {
            self.cmp_expr()?;
            self.emit(Op::And, 0);
        }
        Ok(())
    }

    fn cmp_expr(&mut self) -> Result<(), String> {
        self.add_expr()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("==")) => Op::Eq,
                Some(Tok::Sym("!=")) => Op::Ne,
                Some(Tok::Sym("<")) => Op::Lt,
                Some(Tok::Sym(">")) => Op::Gt,
                Some(Tok::Sym("<=")) => Op::Le,
                Some(Tok::Sym(">=")) => Op::Ge,
                _ => break,
            };
            self.pos += 1;
            self.add_expr()?;
            self.emit(op, 0);
        }
        Ok(())
    }

    fn add_expr(&mut self) -> Result<(), String> {
        self.mul_expr()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("+")) => Op::Add,
                Some(Tok::Sym("-")) => Op::Sub,
                _ => break,
            };
            self.pos += 1;
            self.mul_expr()?;
            self.emit(op, 0);
        }
        Ok(())
    }

    fn mul_expr(&mut self) -> Result<(), String> {
        self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("*")) => Op::Mul,
                Some(Tok::Sym("/")) => Op::Div,
                Some(Tok::Sym("%")) => Op::Mod,
                _ => break,
            };
            self.pos += 1;
            self.unary()?;
            self.emit(op, 0);
        }
        Ok(())
    }

    fn unary(&mut self) -> Result<(), String> {
        if self.eat("-") {
            self.unary()?;
            self.emit(Op::Neg, 0);
            return Ok(());
        }
        if self.eat("!") {
            self.unary()?;
            self.emit(Op::Not, 0);
            return Ok(());
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<(), String> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                self.emit(Op::Lit, n);
                Ok(())
            }
            Some(Tok::Name(n)) => {
                self.pos += 1;
                let idx = match self.prog.names.iter().position(|s| *s == n) {
                    Some(i) => i,
                    None => {
                        self.prog.names.push(n);
                        self.prog.names.len() - 1
                    }
                };
                self.emit(Op::Var, idx as i32);
                Ok(())
            }
            Some(Tok::Sym("(")) => {
                self.pos += 1;
                self.expr()?;
                if !self.eat(")") {
                    return Err("expected ')'".into());
                }
                Ok(())
            }
            other => Err(format!("unexpected token {other:?}")),
        }
    }
}

impl Program {
    /// 摊成 `[op, arg, op, arg, ...]`，GPU 直接读。
    pub fn encode(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.code.len() * 2);
        for (op, arg) in &self.code {
            out.push(*op as u32);
            out.push(*arg as u32);
        }
        out
    }

    /// 变量名 → 下标；没出现过返回 -1。
    pub fn var(&self, name: &str) -> i32 {
        self.names
            .iter()
            .position(|s| s == name)
            .map(|i| i as i32)
            .unwrap_or(-1)
    }

    pub fn compile(src: &str) -> Result<Self, String> {
        let toks = lex(src)?;
        if toks.is_empty() {
            return Err("empty expression".into());
        }
        let mut p = Parser {
            toks,
            pos: 0,
            prog: Program::default(),
        };
        p.expr()?;
        if p.pos != p.toks.len() {
            return Err(format!("trailing token at {}", p.pos));
        }
        Ok(p.prog)
    }

    /// 求值。`vars` 按下标对应 `names`；缺省为 0。
    pub fn run(&self, vars: &[i32]) -> Result<i32, String> {
        let mut stack: Vec<i32> = Vec::with_capacity(16);
        for (op, arg) in &self.code {
            match op {
                Op::Lit => stack.push(*arg),
                Op::Var => stack.push(*vars.get(*arg as usize).unwrap_or(&0)),
                Op::Neg => {
                    let a = pop(&mut stack)?;
                    stack.push(-a);
                }
                Op::Not => {
                    let a = pop(&mut stack)?;
                    stack.push((a == 0) as i32);
                }
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    stack.push(match op {
                        Op::Add => a.wrapping_add(b),
                        Op::Sub => a.wrapping_sub(b),
                        Op::Mul => a.wrapping_mul(b),
                        Op::Div => {
                            if b == 0 {
                                return Err("divide by zero".into());
                            }
                            a / b
                        }
                        _ => {
                            if b == 0 {
                                return Err("modulo by zero".into());
                            }
                            a % b
                        }
                    });
                }
                Op::Min | Op::Max => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    stack.push(if *op == Op::Min { a.min(b) } else { a.max(b) });
                }
                Op::Lt | Op::Gt | Op::Le | Op::Ge | Op::Eq | Op::Ne => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let v = match op {
                        Op::Lt => a < b,
                        Op::Gt => a > b,
                        Op::Le => a <= b,
                        Op::Ge => a >= b,
                        Op::Eq => a == b,
                        _ => a != b,
                    };
                    stack.push(v as i32);
                }
                Op::And | Op::Or => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let v = if *op == Op::And {
                        a != 0 && b != 0
                    } else {
                        a != 0 || b != 0
                    };
                    stack.push(v as i32);
                }
                Op::Select => {
                    // 栈序：cond, then, else —— 从顶往下弹
                    let else_v = pop(&mut stack)?;
                    let then_v = pop(&mut stack)?;
                    let cond = pop(&mut stack)?;
                    stack.push(if cond != 0 { then_v } else { else_v });
                }
            }
        }
        if stack.len() != 1 {
            return Err(format!("stack has {} values, expected 1", stack.len()));
        }
        Ok(stack[0])
    }
}

fn pop(s: &mut Vec<i32>) -> Result<i32, String> {
    s.pop().ok_or_else(|| "stack underflow".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str, vars: &[i32]) -> Result<i32, String> {
        Program::compile(src)?.run(vars)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(run("1 + 2 * 3", &[]).unwrap(), 7);
        assert_eq!(run("(1 + 2) * 3", &[]).unwrap(), 9);
        assert_eq!(run("10 % 4", &[]).unwrap(), 2);
        assert_eq!(run("-5 + 2", &[]).unwrap(), -3);
    }

    #[test]
    fn variables() {
        assert_eq!(run("x + y", &[3, 4]).unwrap(), 7);
        // 未给的变量按 0
        assert_eq!(run("x + z", &[5]).unwrap(), 5);
    }

    #[test]
    fn comparisons_and_logic() {
        assert_eq!(run("x > 2 && y < 5", &[3, 4]).unwrap(), 1);
        assert_eq!(run("x > 2 && y < 5", &[1, 4]).unwrap(), 0);
        assert_eq!(run("x == 0 || y != 0", &[0, 2]).unwrap(), 1);
        assert_eq!(run("!(x == 3)", &[3]).unwrap(), 0);
    }

    #[test]
    fn select_is_ternary() {
        assert_eq!(run("x > 0 ? 10 : 20", &[1]).unwrap(), 10);
        assert_eq!(run("x > 0 ? 10 : 20", &[-1]).unwrap(), 20);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Program::compile("").is_err());
        assert!(Program::compile("1 +").is_err());
        assert!(Program::compile("(1").is_err());
        assert!(Program::compile("1 $ 2").is_err());
        assert!(run("1 / 0", &[]).is_err());
    }

    #[test]
    fn names_are_interned() {
        let p = Program::compile("x + x * y").unwrap();
        assert_eq!(p.names, vec!["x".to_string(), "y".to_string()]);
    }
}
