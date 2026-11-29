//! `when`-clause expressions and context keys, as in VS Code keybindings,
//! menus and views: `editorTextFocus && !editorReadonly`,
//! `resourceExtname == .rs || resourceLangId =~ /^type/`,
//! `config.editor.wordWrap != off`, `resourceFilename in myList`.
//!
//! Grammar (precedence low to high): `||`, `&&`, `!`, comparisons
//! (`==`, `!=`, `===`, `!==`, `<`, `<=`, `>`, `>=`, `=~`, `in`, `not in`),
//! parentheses, `true`/`false`, context keys and bare or quoted values.
//! Unknown keys are undefined (falsy), as in VS Code.

use std::collections::HashMap;

/// A context key's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Num(f64),
    Str(String),
    /// For `in`: the item is one of these.
    List(Vec<String>),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(_) => true,
        }
    }

    fn as_string(&self) -> String {
        match self {
            Value::Bool(b) => b.to_string(),
            Value::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            Value::Str(s) => s.clone(),
            Value::List(l) => l.join(","),
        }
    }

    fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Num(n)
    }
}

impl From<usize> for Value {
    fn from(n: usize) -> Self {
        Value::Num(n as f64)
    }
}

/// Context keys and their values.
#[derive(Clone, Debug, Default)]
pub struct Context {
    keys: HashMap<String, Value>,
}

impl Context {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, v: impl Into<Value>) {
        self.keys.insert(key.into(), v.into());
    }

    pub fn remove(&mut self, key: &str) {
        self.keys.remove(key);
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.keys.get(key)
    }
}

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    True,
    False,
    Key(String),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Eq(String, String),
    Ne(String, String),
    Lt(String, String),
    Le(String, String),
    Gt(String, String),
    Ge(String, String),
    /// Key matches the regex (an invalid regex never matches).
    Regex(String, RegexBox),
    In(String, String),
    NotIn(String, String),
}

/// A compiled regex that compares by source (for `Expr: PartialEq`).
#[derive(Clone, Debug)]
pub struct RegexBox(pub Option<regex::Regex>, pub String);

impl PartialEq for RegexBox {
    fn eq(&self, o: &Self) -> bool {
        self.1 == o.1
    }
}

impl Expr {
    /// Parses a when clause. An empty string is `true`.
    pub fn parse(src: &str) -> Result<Expr, String> {
        let toks = tokenize(src)?;
        if toks.is_empty() {
            return Ok(Expr::True);
        }
        let mut p = Parser { toks, i: 0 };
        let e = p.or()?;
        if p.i < p.toks.len() {
            return Err(format!("unexpected `{}` in `{src}`", p.toks[p.i].text()));
        }
        Ok(e)
    }

    pub fn eval(&self, cx: &Context) -> bool {
        let get = |k: &str| cx.get(k);
        match self {
            Expr::True => true,
            Expr::False => false,
            Expr::Key(k) => get(k).is_some_and(Value::truthy),
            Expr::Not(e) => !e.eval(cx),
            Expr::And(v) => v.iter().all(|e| e.eval(cx)),
            Expr::Or(v) => v.iter().any(|e| e.eval(cx)),
            Expr::Eq(k, v) => eq(get(k), v),
            Expr::Ne(k, v) => !eq(get(k), v),
            Expr::Lt(k, v) => cmp(get(k), v).is_some_and(|o| o.is_lt()),
            Expr::Le(k, v) => cmp(get(k), v).is_some_and(|o| o.is_le()),
            Expr::Gt(k, v) => cmp(get(k), v).is_some_and(|o| o.is_gt()),
            Expr::Ge(k, v) => cmp(get(k), v).is_some_and(|o| o.is_ge()),
            Expr::Regex(k, re) => match (&re.0, get(k)) {
                (Some(r), Some(v)) => r.is_match(&v.as_string()),
                _ => false,
            },
            Expr::In(k, list) => contains(cx, k, list),
            Expr::NotIn(k, list) => !contains(cx, k, list),
        }
    }
}

fn eq(v: Option<&Value>, lit: &str) -> bool {
    match (v, lit) {
        (Some(Value::Bool(b)), "true") => *b,
        (Some(Value::Bool(b)), "false") => !*b,
        (None, "false") => false,
        (None, _) => false,
        (Some(v), lit) => v.as_string() == lit,
    }
}

fn cmp(v: Option<&Value>, lit: &str) -> Option<std::cmp::Ordering> {
    let a = v?.as_num()?;
    let b: f64 = lit.trim().parse().ok()?;
    a.partial_cmp(&b)
}

fn contains(cx: &Context, key: &str, list_key: &str) -> bool {
    let Some(item) = cx.get(key).map(Value::as_string) else {
        return false;
    };
    match cx.get(list_key) {
        Some(Value::List(l)) => l.contains(&item),
        Some(Value::Str(s)) => s.split(',').any(|p| p == item),
        _ => false,
    }
}

// ----- tokenizer and parser ------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    LParen,
    RParen,
    Not,
    And,
    Or,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Match,
    In,
    NotIn,
    /// A key, bare value or `true`/`false`.
    Word(String),
    /// A quoted string (always a value).
    Quoted(String),
    /// `/source/flags` after `=~`.
    Regex(String, String),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::LParen => "(".into(),
            Tok::RParen => ")".into(),
            Tok::Not => "!".into(),
            Tok::And => "&&".into(),
            Tok::Or => "||".into(),
            Tok::Eq => "==".into(),
            Tok::Ne => "!=".into(),
            Tok::Lt => "<".into(),
            Tok::Le => "<=".into(),
            Tok::Gt => ">".into(),
            Tok::Ge => ">=".into(),
            Tok::Match => "=~".into(),
            Tok::In => "in".into(),
            Tok::NotIn => "not in".into(),
            Tok::Word(w) | Tok::Quoted(w) => w.clone(),
            Tok::Regex(s, f) => format!("/{s}/{f}"),
        }
    }
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize, s: &str| {
        s.chars()
            .enumerate()
            .all(|(k, ch)| c.get(i + k) == Some(&ch))
    };
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let (tok, len) = if at(i, "===") {
            (Tok::Eq, 3)
        } else if at(i, "!==") {
            (Tok::Ne, 3)
        } else if at(i, "==") {
            (Tok::Eq, 2)
        } else if at(i, "!=") {
            (Tok::Ne, 2)
        } else if at(i, "=~") {
            out.push(Tok::Match);
            i += 2;
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            if c.get(i) != Some(&'/') {
                return Err(format!("expected a /regex/ after =~ in `{src}`"));
            }
            i += 1;
            let mut body = String::new();
            while i < c.len() && c[i] != '/' {
                if c[i] == '\\' && i + 1 < c.len() {
                    body.push(c[i]);
                    i += 1;
                }
                body.push(c[i]);
                i += 1;
            }
            if i >= c.len() {
                return Err(format!("unterminated regex in `{src}`"));
            }
            i += 1;
            let mut flags = String::new();
            while i < c.len() && c[i].is_ascii_alphabetic() {
                flags.push(c[i]);
                i += 1;
            }
            out.push(Tok::Regex(body, flags));
            continue;
        } else if at(i, "&&") {
            (Tok::And, 2)
        } else if at(i, "||") {
            (Tok::Or, 2)
        } else if at(i, "<=") {
            (Tok::Le, 2)
        } else if at(i, ">=") {
            (Tok::Ge, 2)
        } else if ch == '<' {
            (Tok::Lt, 1)
        } else if ch == '>' {
            (Tok::Gt, 1)
        } else if ch == '!' {
            (Tok::Not, 1)
        } else if ch == '(' {
            (Tok::LParen, 1)
        } else if ch == ')' {
            (Tok::RParen, 1)
        } else if ch == '\'' || ch == '"' {
            let q = ch;
            let mut s = String::new();
            i += 1;
            while i < c.len() && c[i] != q {
                s.push(c[i]);
                i += 1;
            }
            if i >= c.len() {
                return Err(format!("unterminated string in `{src}`"));
            }
            out.push(Tok::Quoted(s));
            i += 1;
            continue;
        } else {
            let mut w = String::new();
            while i < c.len()
                && !c[i].is_whitespace()
                && !matches!(
                    c[i],
                    '(' | ')' | '!' | '&' | '|' | '=' | '<' | '>' | '\'' | '"'
                )
            {
                w.push(c[i]);
                i += 1;
            }
            if w.is_empty() {
                return Err(format!("unexpected `{ch}` in `{src}`"));
            }
            if w == "in" {
                out.push(Tok::In);
            } else if w == "not" && matches!(out.last(), Some(Tok::Word(_) | Tok::Quoted(_))) {
                // `key not in list`
                out.push(Tok::NotIn);
                while i < c.len() && c[i].is_whitespace() {
                    i += 1;
                }
                if at(i, "in") {
                    i += 2;
                } else {
                    return Err(format!("expected `in` after `not` in `{src}`"));
                }
            } else {
                out.push(Tok::Word(w));
            }
            continue;
        };
        out.push(tok);
        i += len;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.i).cloned();
        self.i += 1;
        t
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.i += 1;
            v.push(self.and()?);
        }
        Ok(if v.len() == 1 {
            v.pop().expect("one")
        } else {
            Expr::Or(v)
        })
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.unary()?];
        while self.peek() == Some(&Tok::And) {
            self.i += 1;
            v.push(self.unary()?);
        }
        Ok(if v.len() == 1 {
            v.pop().expect("one")
        } else {
            Expr::And(v)
        })
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.peek() == Some(&Tok::Not) {
            self.i += 1;
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn value(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Word(w) | Tok::Quoted(w)) => Ok(w),
            Some(t) => Err(format!("expected a value, found `{}`", t.text())),
            None => Err("expected a value at the end".into()),
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::LParen) => {
                let e = self.or()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(e),
                    _ => Err("missing `)`".into()),
                }
            }
            Some(Tok::Word(w)) => {
                if w == "true" {
                    return Ok(Expr::True);
                }
                if w == "false" {
                    return Ok(Expr::False);
                }
                let op = self.peek().cloned();
                Ok(match op {
                    Some(Tok::Eq) => {
                        self.i += 1;
                        Expr::Eq(w, self.value()?)
                    }
                    Some(Tok::Ne) => {
                        self.i += 1;
                        Expr::Ne(w, self.value()?)
                    }
                    Some(Tok::Lt) => {
                        self.i += 1;
                        Expr::Lt(w, self.value()?)
                    }
                    Some(Tok::Le) => {
                        self.i += 1;
                        Expr::Le(w, self.value()?)
                    }
                    Some(Tok::Gt) => {
                        self.i += 1;
                        Expr::Gt(w, self.value()?)
                    }
                    Some(Tok::Ge) => {
                        self.i += 1;
                        Expr::Ge(w, self.value()?)
                    }
                    Some(Tok::In) => {
                        self.i += 1;
                        Expr::In(w, self.value()?)
                    }
                    Some(Tok::NotIn) => {
                        self.i += 1;
                        Expr::NotIn(w, self.value()?)
                    }
                    Some(Tok::Match) => {
                        self.i += 1;
                        match self.next() {
                            Some(Tok::Regex(src, flags)) => {
                                let mut pat = String::new();
                                if flags.contains('i') {
                                    pat.push_str("(?i)");
                                }
                                if flags.contains('s') {
                                    pat.push_str("(?s)");
                                }
                                if flags.contains('m') {
                                    pat.push_str("(?m)");
                                }
                                pat.push_str(&src);
                                let re = regex::Regex::new(&pat).ok();
                                Expr::Regex(w, RegexBox(re, format!("/{src}/{flags}")))
                            }
                            _ => return Err("expected a regex after =~".into()),
                        }
                    }
                    _ => Expr::Key(w),
                })
            }
            Some(t) => Err(format!("unexpected `{}`", t.text())),
            None => Err("unexpected end of expression".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cx() -> Context {
        let mut c = Context::new();
        c.set("editorTextFocus", true);
        c.set("editorReadonly", false);
        c.set("resourceExtname", ".rs");
        c.set("activeEditorGroupIndex", 2usize);
        c.set("config.editor.wordWrap", "off");
        c.set("view", "workbench.explorer.fileView");
        c.set("list", Value::List(vec!["a.rs".into(), "b.rs".into()]));
        c.set("resourceFilename", "a.rs");
        c
    }

    fn t(s: &str) -> bool {
        Expr::parse(s)
            .unwrap_or_else(|e| panic!("{s}: {e}"))
            .eval(&cx())
    }

    #[test]
    fn basics() {
        assert!(t(""));
        assert!(t("editorTextFocus"));
        assert!(!t("!editorTextFocus"));
        assert!(t("editorTextFocus && !editorReadonly"));
        assert!(!t("unknownKey"));
        assert!(t("!unknownKey"));
        assert!(t("unknownKey || editorTextFocus"));
        assert!(t("!(unknownKey || editorReadonly)"));
        assert!(t("true && !false"));
    }

    #[test]
    fn precedence_and_binds_tighter() {
        // a || b && c  ==  a || (b && c)
        assert!(t("editorTextFocus || unknownKey && editorReadonly"));
        assert!(!t("(editorTextFocus || unknownKey) && editorReadonly"));
    }

    #[test]
    fn comparisons() {
        assert!(t("resourceExtname == .rs"));
        assert!(t("resourceExtname == '.rs'"));
        assert!(t("resourceExtname === .rs"));
        assert!(t("resourceExtname != .ts"));
        assert!(t("editorReadonly == false"));
        assert!(t("editorTextFocus == true"));
        assert!(t("config.editor.wordWrap == off"));
        assert!(t("view == workbench.explorer.fileView"));
        assert!(t("activeEditorGroupIndex == 2"));
        assert!(t(
            "activeEditorGroupIndex >= 2 && activeEditorGroupIndex < 3"
        ));
        assert!(!t("activeEditorGroupIndex > 2"));
        assert!(t("resourceExtname =~ /^\\.r/"));
        assert!(t("resourceExtname =~ /\\.RS$/i"));
        assert!(!t("resourceExtname =~ /ts$/"));
        assert!(t("resourceFilename in list"));
        assert!(!t("resourceFilename not in list"));
        assert!(t("resourceExtname not in list"));
    }

    #[test]
    fn errors() {
        for s in ["(a", "a &&", "a == ", "&& a", "a =~ x", "'open", "a b"] {
            assert!(Expr::parse(s).is_err(), "{s}");
        }
    }
}
