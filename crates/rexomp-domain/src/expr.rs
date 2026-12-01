//! The dashboard's tiny expression language (§18.3): `when`, `filter` and `style.by`.
//!
//! Literals (numbers, 'strings' or "strings", true, false, null), field paths (`row.status`,
//! `width`), comparisons (`== != < <= > >=`), `in [..]`, `!`, `&&`, `||`, parentheses and `+ -`
//! on numbers. No calls, no loops: it cannot run anything.

use std::fmt;

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => Ok(()),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => write!(f, "{}", *n as i64),
            Value::Num(n) => write!(f, "{n}"),
            Value::Str(s) => f.write_str(s),
        }
    }
}

/// Values of the names an expression reads.
pub trait Scope {
    fn get(&self, path: &str) -> Value;
}

#[derive(Clone, PartialEq, Debug)]
pub enum Expr {
    Lit(Value),
    Path(String),
    List(Vec<Expr>),
    Not(Box<Expr>),
    Bin(Box<Expr>, Op, Box<Expr>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Add,
    Sub,
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("{message} at column {column}")]
pub struct ExprError {
    pub message: String,
    pub column: usize,
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Num(f64),
    Str(String),
    Ident(String),
    Sym(&'static str),
}

impl Expr {
    pub fn parse(text: &str) -> Result<Expr, ExprError> {
        let tokens = Self::lex(text)?;
        let mut parser = Parser {
            tokens,
            at: 0,
            end: text.chars().count() + 1,
        };
        let expr = parser.or()?;
        match parser.tokens.get(parser.at) {
            None => Ok(expr),
            Some((_, column)) => Err(ExprError {
                message: "unexpected text".to_owned(),
                column: *column,
            }),
        }
    }

    fn lex(text: &str) -> Result<Vec<(Token, usize)>, ExprError> {
        const SYMS: [&str; 15] = [
            "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "(", ")", "[", "]", ",", "+",
        ];
        let chars: Vec<char> = text.chars().collect();
        let mut tokens = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let column = i + 1;
            if c.is_whitespace() {
                i += 1;
            } else if c.is_ascii_digit() {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let text: String = chars[start..i].iter().collect();
                let n = text.parse().map_err(|_| ExprError {
                    message: format!("bad number {text}"),
                    column,
                })?;
                tokens.push((Token::Num(n), column));
            } else if c == '\'' || c == '"' {
                let start = i + 1;
                i += 1;
                while i < chars.len() && chars[i] != c {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(ExprError {
                        message: "unclosed string".to_owned(),
                        column,
                    });
                }
                tokens.push((Token::Str(chars[start..i].iter().collect()), column));
                i += 1;
            } else if c.is_alphabetic() || c == '_' {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.' | '-'))
                {
                    i += 1;
                }
                // A trailing '-' belongs to a minus sign, not the name.
                while i > start + 1 && chars[i - 1] == '-' {
                    i -= 1;
                }
                tokens.push((Token::Ident(chars[start..i].iter().collect()), column));
            } else if c == '-' {
                tokens.push((Token::Sym("-"), column));
                i += 1;
            } else {
                let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
                let Some(sym) = SYMS.iter().find(|sym| rest.starts_with(**sym)) else {
                    return Err(ExprError {
                        message: format!("unexpected {c:?}"),
                        column,
                    });
                };
                i += sym.chars().count();
                tokens.push((Token::Sym(sym), column));
            }
        }
        Ok(tokens)
    }

    pub fn eval(&self, scope: &dyn Scope) -> Value {
        match self {
            Expr::Lit(value) => value.clone(),
            Expr::Path(path) => scope.get(path),
            Expr::List(_) => Value::Null,
            Expr::Not(inner) => Value::Bool(!inner.eval(scope).truthy()),
            Expr::Bin(left, Op::Or, right) => {
                Value::Bool(left.eval(scope).truthy() || right.eval(scope).truthy())
            }
            Expr::Bin(left, Op::And, right) => {
                Value::Bool(left.eval(scope).truthy() && right.eval(scope).truthy())
            }
            Expr::Bin(left, Op::In, right) => {
                let needle = left.eval(scope);
                let found = match right.as_ref() {
                    Expr::List(items) => items
                        .iter()
                        .any(|item| Self::equal(&needle, &item.eval(scope))),
                    other => match (other.eval(scope), &needle) {
                        (Value::Str(hay), Value::Str(needle)) => hay.contains(needle.as_str()),
                        _ => false,
                    },
                };
                Value::Bool(found)
            }
            Expr::Bin(left, op, right) => {
                let (a, b) = (left.eval(scope), right.eval(scope));
                match op {
                    Op::Eq => Value::Bool(Self::equal(&a, &b)),
                    Op::Ne => Value::Bool(!Self::equal(&a, &b)),
                    Op::Add | Op::Sub => match (Self::num(&a), Self::num(&b)) {
                        (Some(x), Some(y)) => {
                            Value::Num(if *op == Op::Add { x + y } else { x - y })
                        }
                        _ => Value::Null,
                    },
                    _ => {
                        let ordering = match (Self::num(&a), Self::num(&b)) {
                            (Some(x), Some(y)) => x.partial_cmp(&y),
                            _ => Some(a.to_string().cmp(&b.to_string())),
                        };
                        let Some(ordering) = ordering else {
                            return Value::Bool(false);
                        };
                        Value::Bool(match op {
                            Op::Lt => ordering.is_lt(),
                            Op::Le => ordering.is_le(),
                            Op::Gt => ordering.is_gt(),
                            _ => ordering.is_ge(),
                        })
                    }
                }
            }
        }
    }

    fn num(value: &Value) -> Option<f64> {
        match value {
            Value::Num(n) => Some(*n),
            Value::Str(s) => s.trim().parse().ok(),
            Value::Bool(_) | Value::Null => None,
        }
    }

    fn equal(a: &Value, b: &Value) -> bool {
        match (Self::num(a), Self::num(b)) {
            (Some(x), Some(y)) if !matches!((a, b), (Value::Str(_), Value::Str(_))) => x == y,
            _ => a.to_string() == b.to_string() && (a != &Value::Null) == (b != &Value::Null),
        }
    }
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    /// The column just past the text, for errors at its end.
    end: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _)| token)
    }

    fn column(&self) -> usize {
        self.tokens.get(self.at).map_or(self.end, |(_, c)| *c)
    }

    fn eat_any(&mut self, sym: &str) -> bool {
        if matches!(self.peek(), Some(Token::Sym(s)) if *s == sym) {
            self.at += 1;
            return true;
        }
        false
    }

    fn error(&self, message: &str) -> ExprError {
        ExprError {
            message: message.to_owned(),
            column: self.column(),
        }
    }

    fn or(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.and()?;
        while self.eat_any("||") {
            left = Expr::Bin(Box::new(left), Op::Or, Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.comparison()?;
        while self.eat_any("&&") {
            left = Expr::Bin(Box::new(left), Op::And, Box::new(self.comparison()?));
        }
        Ok(left)
    }

    fn comparison(&mut self) -> Result<Expr, ExprError> {
        let left = self.sum()?;
        let op = match self.peek() {
            Some(Token::Sym("==")) => Op::Eq,
            Some(Token::Sym("!=")) => Op::Ne,
            Some(Token::Sym("<")) => Op::Lt,
            Some(Token::Sym("<=")) => Op::Le,
            Some(Token::Sym(">")) => Op::Gt,
            Some(Token::Sym(">=")) => Op::Ge,
            Some(Token::Ident(word)) if word == "in" => Op::In,
            _ => return Ok(left),
        };
        self.at += 1;
        let right = self.sum()?;
        Ok(Expr::Bin(Box::new(left), op, Box::new(right)))
    }

    fn sum(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat_any("+") {
                Op::Add
            } else if self.eat_any("-") {
                Op::Sub
            } else {
                return Ok(left);
            };
            left = Expr::Bin(Box::new(left), op, Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, ExprError> {
        if self.eat_any("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat_any("-") {
            let inner = self.unary()?;
            return Ok(Expr::Bin(
                Box::new(Expr::Lit(Value::Num(0.0))),
                Op::Sub,
                Box::new(inner),
            ));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Expr, ExprError> {
        let Some(token) = self.peek().cloned() else {
            return Err(self.error("expression ends too early"));
        };
        self.at += 1;
        match token {
            Token::Num(n) => Ok(Expr::Lit(Value::Num(n))),
            Token::Str(s) => Ok(Expr::Lit(Value::Str(s))),
            Token::Ident(word) => Ok(match word.as_str() {
                "true" => Expr::Lit(Value::Bool(true)),
                "false" => Expr::Lit(Value::Bool(false)),
                "null" => Expr::Lit(Value::Null),
                _ => Expr::Path(word),
            }),
            Token::Sym("(") => {
                let inner = self.or()?;
                if !self.eat_any(")") {
                    return Err(self.error("expected )"));
                }
                Ok(inner)
            }
            Token::Sym("[") => {
                let mut items = Vec::new();
                if !self.eat_any("]") {
                    loop {
                        items.push(self.sum()?);
                        if self.eat_any("]") {
                            break;
                        }
                        if !self.eat_any(",") {
                            return Err(self.error("expected , or ]"));
                        }
                    }
                }
                Ok(Expr::List(items))
            }
            Token::Sym(sym) => {
                self.at -= 1;
                Err(self.error(&format!("unexpected {sym}")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{Expr, Scope, Value};

    struct Vars(BTreeMap<&'static str, Value>);

    impl Scope for Vars {
        fn get(&self, path: &str) -> Value {
            self.0.get(path).cloned().unwrap_or(Value::Null)
        }
    }

    fn eval(text: &str) -> Value {
        let vars = Vars(BTreeMap::from([
            ("width", Value::Num(140.0)),
            ("row.status", Value::Str("waiting".to_owned())),
            ("row.pr_state", Value::Str("OPEN".to_owned())),
        ]));
        Expr::parse(text).unwrap().eval(&vars)
    }

    #[test]
    fn evaluates_layouts_filters_and_style_rules() {
        assert_eq!(eval("width >= 130"), Value::Bool(true));
        assert_eq!(eval("width - 20 < 130 && true"), Value::Bool(true));
        assert_eq!(
            eval("row.status == 'waiting' || row.status == 'working'"),
            Value::Bool(true)
        );
        assert_eq!(
            eval("row.status in ['idle', \"waiting\"]"),
            Value::Bool(true)
        );
        assert_eq!(eval("!(row.pr_state != 'OPEN')"), Value::Bool(true));
        assert_eq!(eval("row.missing == null"), Value::Bool(true));
        assert_eq!(eval("'ait' in row.status"), Value::Bool(true));
        assert_eq!(eval("width - need"), Value::Null);
    }

    #[test]
    fn reports_where_an_expression_is_wrong() {
        assert_eq!(Expr::parse("width >= ").unwrap_err().column, 10);
        assert_eq!(
            Expr::parse("a == 'x").unwrap_err().message,
            "unclosed string"
        );
        assert_eq!(Expr::parse("a = 1").unwrap_err().column, 3);
        assert!(Expr::parse("(a && b").unwrap_err().message.contains(")"));
    }
}
