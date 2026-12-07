//! Лексер и парсер подмножества Python, на котором пишут плагины exteraGram.
//!
//! Это не полный Python: поддерживается именно тот синтаксис, который
//! встречается в реальных плагинах (метаданные, классы, методы, хуки,
//! настройки). Всё остальное отвергается с понятной ошибкой, а не
//! молча интерпретируется неправильно.

use std::fmt;

/// Ошибка разбора: синтаксис вне поддерживаемого подмножества.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsupported {
    pub feature: String,
    pub hint: String,
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.feature)?;
        if !self.hint.is_empty() {
            write!(f, " ({})", self.hint)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "строка {}: {}", self.line, self.message)
    }
}

type PResult<T> = Result<T, ParseError>;

fn err<T>(line: usize, message: impl Into<String>) -> PResult<T> {
    Err(ParseError {
        message: message.into(),
        line,
    })
}

fn unsupported<T>(line: usize, feature: &str, hint: &str) -> PResult<T> {
    err(
        line,
        format!(
            "неподдерживаемая конструкция `{feature}` в интерпретаторе плагинов Rustgram: {hint}"
        ),
    )
}

// ---------------------------------------------------------------------------
// Токены
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Newline,
    Indent,
    Dedent,
    Name(String),
    Int(i64),
    Float(f64),
    Str(String),
    /// Части f-строки: литеральный текст и исходник выражений.
    FStr(Vec<PyFStrPart>),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semi,
    Dot,
    Arrow,
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    SlashSlash,
    Percent,
    At,
    Tilde,
    Amp,
    Pipe,
    Caret,
    LtLt,
    GtGt,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    StarStarEq,
    SlashEq,
    SlashSlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    LtLtEq,
    GtGtEq,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    KwIf,
    KwElif,
    KwElse,
    KwWhile,
    KwFor,
    KwIn,
    KwTry,
    KwExcept,
    KwFinally,
    KwDef,
    KwClass,
    KwReturn,
    KwPass,
    KwBreak,
    KwContinue,
    KwRaise,
    KwImport,
    KwFrom,
    KwAs,
    KwGlobal,
    KwNonlocal,
    KwLambda,
    KwNot,
    KwAnd,
    KwOr,
    KwIs,
    KwNone,
    KwTrue,
    KwFalse,
    KwDel,
    KwWith,
    KwAssert,
    KwYield,
    KwAwait,
    KwAsync,
    KwMatch,
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PyFStrPart {
    Lit(String),
    /// Исходник выражения и признак `!r`.
    Expr {
        src: String,
        repr: bool,
    },
}

fn keyword(name: &str) -> Option<Tok> {
    Some(match name {
        "if" => Tok::KwIf,
        "elif" => Tok::KwElif,
        "else" => Tok::KwElse,
        "while" => Tok::KwWhile,
        "for" => Tok::KwFor,
        "in" => Tok::KwIn,
        "try" => Tok::KwTry,
        "except" => Tok::KwExcept,
        "finally" => Tok::KwFinally,
        "def" => Tok::KwDef,
        "class" => Tok::KwClass,
        "return" => Tok::KwReturn,
        "pass" => Tok::KwPass,
        "break" => Tok::KwBreak,
        "continue" => Tok::KwContinue,
        "raise" => Tok::KwRaise,
        "import" => Tok::KwImport,
        "from" => Tok::KwFrom,
        "as" => Tok::KwAs,
        "global" => Tok::KwGlobal,
        "nonlocal" => Tok::KwNonlocal,
        "lambda" => Tok::KwLambda,
        "not" => Tok::KwNot,
        "and" => Tok::KwAnd,
        "or" => Tok::KwOr,
        "is" => Tok::KwIs,
        "None" => Tok::KwNone,
        "True" => Tok::KwTrue,
        "False" => Tok::KwFalse,
        "del" => Tok::KwDel,
        "with" => Tok::KwWith,
        "assert" => Tok::KwAssert,
        "yield" => Tok::KwYield,
        "await" => Tok::KwAwait,
        "async" => Tok::KwAsync,
        "match" => Tok::KwMatch,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Лексер
// ---------------------------------------------------------------------------

struct Lexer {
    tokens: Vec<(Tok, usize)>,
    indents: Vec<usize>,
    depth: usize,
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Lexer {
    fn new() -> Self {
        Self {
            tokens: Vec::new(),
            indents: vec![0],
            depth: 0,
        }
    }

    fn run(mut self, source: &str) -> Vec<(Tok, usize)> {
        let mut chars: Vec<char> = source.chars().collect();
        chars.push('\n');
        let mut i = 0usize;
        let mut line = 1usize;
        let mut at_start = true;
        while i < chars.len() {
            let c = chars[i];
            match c {
                '\n' => {
                    if self.depth == 0
                        && !self.tokens.is_empty()
                        && !matches!(self.tokens.last().map(|t| &t.0), Some(Tok::Newline))
                    {
                        self.tokens.push((Tok::Newline, line));
                    }
                    line += 1;
                    i += 1;
                    at_start = true;
                }
                '#' => {
                    // Комментарий: пропускаем до конца строки (at_start не меняем).
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '\\' if i + 1 < chars.len() && chars[i + 1] == '\n' => {
                    line += 1;
                    i += 2;
                }
                ' ' | '\t' | '\r' if at_start && self.depth == 0 => {
                    // Начало логической строки: измеряем отступ целиком.
                    let mut width = 0usize;
                    let mut j = i;
                    while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                        width += if chars[j] == '\t' { 8 } else { 1 };
                        j += 1;
                    }
                    if j >= chars.len() || chars[j] == '\n' || chars[j] == '#' {
                        // Пустая строка или строка-комментарий: отступ не важен.
                        i = j;
                        continue;
                    }
                    let current = *self.indents.last().unwrap();
                    if width > current {
                        self.indents.push(width);
                        self.tokens.push((Tok::Indent, line));
                    } else if width < current {
                        while *self.indents.last().unwrap() > width {
                            self.indents.pop();
                            self.tokens.push((Tok::Dedent, line));
                        }
                    }
                    at_start = false;
                    i = j;
                }
                ' ' | '\t' | '\r' => {
                    i += 1;
                }
                _ if at_start && self.depth == 0 => {
                    // Строка начинается с непробельного символа: отступ 0.
                    let current = *self.indents.last().unwrap();
                    if current > 0 {
                        while *self.indents.last().unwrap() > 0 {
                            self.indents.pop();
                            self.tokens.push((Tok::Dedent, line));
                        }
                    }
                    at_start = false;
                }
                c if c.is_ascii_digit() => {
                    let start = i;
                    let mut is_float = false;
                    while i < chars.len()
                        && (chars[i].is_ascii_digit() || chars[i] == '_' || chars[i] == '.')
                    {
                        if chars[i] == '.' {
                            // «1.foo» — точка принадлежит атрибуту, не числу.
                            if is_float || i + 1 >= chars.len() || !chars[i + 1].is_ascii_digit() {
                                break;
                            }
                            is_float = true;
                        }
                        i += 1;
                    }
                    if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                        let mut j = i + 1;
                        if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                            j += 1;
                        }
                        if j < chars.len() && chars[j].is_ascii_digit() {
                            is_float = true;
                            i = j;
                            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_')
                            {
                                i += 1;
                            }
                        }
                    }
                    let text: String = chars[start..i].iter().filter(|c| **c != '_').collect();
                    if is_float {
                        match text.parse::<f64>() {
                            Ok(v) => self.tokens.push((Tok::Float(v), line)),
                            Err(_) => self.tokens.push((Tok::Name(text), line)),
                        }
                    } else {
                        match text.parse::<i64>() {
                            Ok(v) => self.tokens.push((Tok::Int(v), line)),
                            Err(_) => match text.parse::<f64>() {
                                Ok(v) => self.tokens.push((Tok::Float(v), line)),
                                Err(_) => self.tokens.push((Tok::Name(text), line)),
                            },
                        }
                    }
                    at_start = false;
                }
                '"' | '\'' => {
                    if let Some(tok) = self.lex_string(&chars, &mut i, &mut line) {
                        self.tokens.push((tok, line));
                    }
                    at_start = false;
                }
                '(' | '[' | '{' => {
                    self.depth += 1;
                    let tok = match c {
                        '(' => Tok::LParen,
                        '[' => Tok::LBracket,
                        _ => Tok::LBrace,
                    };
                    self.tokens.push((tok, line));
                    i += 1;
                    at_start = false;
                }
                ')' | ']' | '}' => {
                    self.depth = self.depth.saturating_sub(1);
                    let tok = match c {
                        ')' => Tok::RParen,
                        ']' => Tok::RBracket,
                        _ => Tok::RBrace,
                    };
                    self.tokens.push((tok, line));
                    i += 1;
                    at_start = false;
                }
                c if is_name_start(c) => {
                    // Строковые префиксы: r"..." f'...' rf"..."
                    let start = i;
                    while i < chars.len() && is_name_char(chars[i]) {
                        i += 1;
                    }
                    let name: String = chars[start..i].iter().collect();
                    let lower = name.to_ascii_lowercase();
                    if (lower == "f"
                        || lower == "r"
                        || lower == "rf"
                        || lower == "fr"
                        || lower == "b")
                        && i < chars.len()
                        && (chars[i] == '"' || chars[i] == '\'')
                    {
                        let raw = lower.contains('r');
                        let is_f = lower.contains('f');
                        let is_bytes = lower == "b";
                        let tok = self.lex_string(&chars, &mut i, &mut line);
                        if let Some(tok) = tok {
                            let processed = match tok {
                                Tok::Str(s) => {
                                    if is_bytes {
                                        Tok::Name("\u{0}bytes".to_owned())
                                    } else if raw {
                                        Tok::Str(s)
                                    } else if is_f {
                                        Tok::FStr(parse_fstring(&s))
                                    } else {
                                        Tok::Str(unescape(&s))
                                    }
                                }
                                Tok::FStr(parts) => Tok::FStr(parts),
                                other => other,
                            };
                            self.tokens.push((processed, line));
                        }
                    } else {
                        self.tokens
                            .push((keyword(&name).unwrap_or(Tok::Name(name)), line));
                    }
                    at_start = false;
                }
                _ => {
                    let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
                    let (tok, width) = match two.as_str() {
                        "**" => {
                            if chars.get(i + 2) == Some(&'=') {
                                (Tok::StarStarEq, 3)
                            } else {
                                (Tok::StarStar, 2)
                            }
                        }
                        "//" => {
                            if chars.get(i + 2) == Some(&'=') {
                                (Tok::SlashSlashEq, 3)
                            } else {
                                (Tok::SlashSlash, 2)
                            }
                        }
                        "==" => (Tok::EqEq, 2),
                        "!=" => (Tok::NotEq, 2),
                        "<=" => (Tok::LtEq, 2),
                        ">=" => (Tok::GtEq, 2),
                        "<<" => {
                            if chars.get(i + 2) == Some(&'=') {
                                (Tok::LtLtEq, 3)
                            } else {
                                (Tok::LtLt, 2)
                            }
                        }
                        ">>" => {
                            if chars.get(i + 2) == Some(&'=') {
                                (Tok::GtGtEq, 3)
                            } else {
                                (Tok::GtGt, 2)
                            }
                        }
                        "+=" => (Tok::PlusEq, 2),
                        "-=" => (Tok::MinusEq, 2),
                        "*=" => (Tok::StarEq, 2),
                        "/=" => (Tok::SlashEq, 2),
                        "%=" => (Tok::PercentEq, 2),
                        "&=" => (Tok::AmpEq, 2),
                        "|=" => (Tok::PipeEq, 2),
                        "^=" => (Tok::CaretEq, 2),
                        "->" => (Tok::Arrow, 2),
                        _ => match c {
                            '+' => (Tok::Plus, 1),
                            '-' => (Tok::Minus, 1),
                            '*' => (Tok::Star, 1),
                            '/' => (Tok::Slash, 1),
                            '%' => (Tok::Percent, 1),
                            '@' => (Tok::At, 1),
                            '~' => (Tok::Tilde, 1),
                            '&' => (Tok::Amp, 1),
                            '|' => (Tok::Pipe, 1),
                            '^' => (Tok::Caret, 1),
                            '=' => (Tok::Assign, 1),
                            '<' => (Tok::Lt, 1),
                            '>' => (Tok::Gt, 1),
                            ',' => (Tok::Comma, 1),
                            ':' => (Tok::Colon, 1),
                            ';' => (Tok::Semi, 1),
                            '.' => (Tok::Dot, 1),
                            _ => {
                                i += 1;
                                continue;
                            }
                        },
                    };
                    i += width;
                    self.tokens.push((tok, line));
                    at_start = false;
                }
            }
        }
        let line = line.saturating_sub(1);
        while self.indents.len() > 1 {
            self.indents.pop();
            self.tokens.push((Tok::Dedent, line));
        }
        self.tokens.push((Tok::Eof, line));
        self.tokens
    }

    /// Строковый литерал без открывающей кавычки в текущей позиции `i`.
    fn lex_string(&self, chars: &[char], i: &mut usize, line: &mut usize) -> Option<Tok> {
        let quote = chars[*i];
        let triple = chars.get(*i + 1) == Some(&quote) && chars.get(*i + 2) == Some(&quote);
        let start = if triple { *i + 3 } else { *i + 1 };
        let mut j = start;
        let mut out = String::new();
        while j < chars.len() {
            let c = chars[j];
            if c == '\\' && j + 1 < chars.len() {
                out.push(c);
                out.push(chars[j + 1]);
                if chars[j + 1] == '\n' {
                    *line += 1;
                }
                j += 2;
                continue;
            }
            if !triple && c == '\n' {
                // Незакрытая строка — берём что есть.
                *i = j;
                return Some(Tok::Str(out));
            }
            if c == quote {
                if triple {
                    if chars.get(j + 1) == Some(&quote) && chars.get(j + 2) == Some(&quote) {
                        *i = j + 3;
                        return Some(Tok::Str(out));
                    }
                    out.push(c);
                    j += 1;
                    continue;
                }
                *i = j + 1;
                return Some(Tok::Str(out));
            }
            if c == '\n' {
                *line += 1;
            }
            out.push(c);
            j += 1;
        }
        *i = j;
        Some(Tok::Str(out))
    }
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('\'') => out.push('\''),
            Some('"') => out.push('"'),
            Some('u') => {
                let mut code = String::new();
                for _ in 0..4 {
                    if let Some(h) = chars.next() {
                        code.push(h);
                    }
                }
                if let Ok(v) = u32::from_str_radix(&code, 16)
                    && let Some(ch) = char::from_u32(v)
                {
                    out.push(ch);
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Разбирает содержимое f-строки на части. `{{`/`}}` — литеральные скобки.
fn parse_fstring(src: &str) -> Vec<PyFStrPart> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' && chars.get(i + 1) == Some(&'{') {
            lit.push('{');
            i += 2;
            continue;
        }
        if c == '}' && chars.get(i + 1) == Some(&'}') {
            lit.push('}');
            i += 2;
            continue;
        }
        if c == '{' {
            if !lit.is_empty() {
                parts.push(PyFStrPart::Lit(std::mem::take(&mut lit)));
            }
            let mut depth = 0usize;
            let mut expr = String::new();
            let mut j = i + 1;
            let mut in_str: Option<char> = None;
            while j < chars.len() {
                let ch = chars[j];
                if let Some(q) = in_str {
                    expr.push(ch);
                    if ch == q {
                        in_str = None;
                    }
                    j += 1;
                    continue;
                }
                if ch == '"' || ch == '\'' {
                    in_str = Some(ch);
                    expr.push(ch);
                    j += 1;
                    continue;
                }
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' => depth = depth.saturating_sub(1),
                    '}' => {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
                expr.push(ch);
                j += 1;
            }
            // Пропускаем форматную спецификацию после «:» до закрывающей «}».
            if j < chars.len() && chars[j] != '}' {
                while j < chars.len() && chars[j] != '}' {
                    j += 1;
                }
            }
            if j < chars.len() {
                j += 1;
            }
            let mut expr_src = expr.trim().to_owned();
            let mut repr = false;
            if let Some(stripped) = expr_src.strip_suffix("!r") {
                repr = true;
                expr_src = stripped.trim().to_owned();
            } else if let Some(stripped) = expr_src.strip_suffix("!s") {
                expr_src = stripped.trim().to_owned();
            }
            parts.push(PyFStrPart::Expr {
                src: expr_src,
                repr,
            });
            i = j;
            continue;
        }
        lit.push(c);
        i += 1;
    }
    if !lit.is_empty() {
        parts.push(PyFStrPart::Lit(lit));
    }
    parts
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Expr(Expr),
    Assign {
        targets: Vec<Expr>,
        value: Expr,
    },
    AugAssign {
        target: Expr,
        op: BinOp,
        value: Expr,
    },
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        orelse: Vec<Stmt>,
    },
    While {
        test: Expr,
        body: Vec<Stmt>,
    },
    For {
        target: Expr,
        iter: Expr,
        body: Vec<Stmt>,
    },
    FuncDef {
        name: String,
        params: Vec<Param>,
        body: Vec<Stmt>,
    },
    ClassDef {
        name: String,
        bases: Vec<Expr>,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    Pass,
    Break,
    Continue,
    Raise(Option<Expr>),
    Import(Vec<(String, Option<String>)>),
    ImportFrom {
        module: String,
        names: Vec<(String, Option<String>)>,
        star: bool,
    },
    Global(Vec<String>),
    Nonlocal(Vec<String>),
    Try {
        body: Vec<Stmt>,
        handlers: Vec<ExceptHandler>,
        orelse: Vec<Stmt>,
        finally: Vec<Stmt>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExceptHandler {
    pub class: Option<Expr>,
    pub name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub default: Option<Expr>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    MatMul,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UnOp {
    Neg,
    Pos,
    Invert,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CmpOp {
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    In,
    NotIn,
    Is,
    IsNot,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    IntLit(i64),
    FloatLit(f64),
    StrLit(String),
    FString(Vec<PyFStrPart>),
    BoolLit(bool),
    NoneLit,
    Name(String),
    Tuple(Vec<Expr>),
    ListLit(Vec<Expr>),
    DictLit(Vec<(Expr, Expr)>),
    SetLit(Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    BoolOr(Vec<Expr>),
    BoolAnd(Vec<Expr>),
    Not(Box<Expr>),
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    Call {
        func: Box<Expr>,
        args: Vec<Expr>,
        kwargs: Vec<(String, Expr)>,
    },
    Attribute(Box<Expr>, String),
    Subscript {
        value: Box<Expr>,
        index: Box<Expr>,
    },
    Slice(Option<Box<Expr>>, Option<Box<Expr>>, Option<Box<Expr>>),
    IfExp {
        test: Box<Expr>,
        body: Box<Expr>,
        orelse: Box<Expr>,
    },
    Lambda {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    ListComp {
        elt: Box<Expr>,
        target: Box<Expr>,
        iter: Box<Expr>,
        ifs: Vec<Expr>,
    },
}

// ---------------------------------------------------------------------------
// Парсер
// ---------------------------------------------------------------------------

pub fn parse_module(source: &str) -> PResult<Module> {
    let tokens = Lexer::new().run(source);
    let mut p = Parser { tokens, pos: 0 };
    let mut body = Vec::new();
    loop {
        match p.peek().0 {
            Tok::Eof => break,
            Tok::Newline | Tok::Dedent => {
                p.next();
            }
            _ => body.push(p.statement()?),
        }
    }
    Ok(Module { body })
}

struct Parser {
    tokens: Vec<(Tok, usize)>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &(Tok, usize) {
        self.tokens.get(self.pos).unwrap_or(&(Tok::Eof, usize::MAX))
    }

    fn peek_at(&self, offset: usize) -> &(Tok, usize) {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or(&(Tok::Eof, usize::MAX))
    }

    fn next(&mut self) -> (Tok, usize) {
        let t = self.tokens.get(self.pos).cloned().unwrap_or((Tok::Eof, 0));
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn line(&self) -> usize {
        self.peek().1
    }

    fn expect(&mut self, tok: Tok, what: &str) -> PResult<()> {
        let (got, line) = self.next();
        if got == tok {
            Ok(())
        } else {
            err(line, format!("ожидался {what}, получено {got:?}"))
        }
    }

    fn eat(&mut self, tok: Tok) -> bool {
        if self.peek().0 == tok {
            self.next();
            true
        } else {
            false
        }
    }

    fn eat_newlines(&mut self) {
        while matches!(self.peek().0, Tok::Newline) {
            self.next();
        }
    }

    /// Блок: `:` NEWLINE INDENT stmts DEDENT либо простые операторы в строке.
    fn block(&mut self) -> PResult<Vec<Stmt>> {
        self.expect(Tok::Colon, "«:»")?;
        if self.eat(Tok::Newline) {
            self.eat_newlines();
            if !self.eat(Tok::Indent) {
                return err(self.line(), "ожидался отступ блока");
            }
            let mut body = Vec::new();
            loop {
                match self.peek().0 {
                    Tok::Dedent | Tok::Eof => break,
                    Tok::Newline => {
                        self.next();
                    }
                    _ => body.push(self.statement()?),
                }
            }
            self.eat(Tok::Dedent);
            Ok(body)
        } else {
            let mut body = Vec::new();
            loop {
                body.push(self.simple_statement()?);
                if self.eat(Tok::Semi) {
                    if matches!(self.peek().0, Tok::Newline | Tok::Eof) {
                        break;
                    }
                    continue;
                }
                break;
            }
            Ok(body)
        }
    }

    fn statement(&mut self) -> PResult<Stmt> {
        match self.peek().0.clone() {
            Tok::Newline => {
                self.next();
                Ok(Stmt::Pass)
            }
            Tok::KwIf => self.if_statement(),
            Tok::KwWhile => {
                self.next();
                let test = self.expr()?;
                if self.eat(Tok::KwElse) {
                    // while ... else — ветку else пропускаем (используется редко).
                    let _ = self.block()?;
                }
                let body = if self.peek().0 == Tok::Colon {
                    self.block()?
                } else {
                    Vec::new()
                };
                Ok(Stmt::While { test, body })
            }
            Tok::KwFor => {
                self.next();
                let target = self.target_list()?;
                self.expect(Tok::KwIn, "«in»")?;
                let iter = self.expr()?;
                let body = self.block()?;
                Ok(Stmt::For { target, iter, body })
            }
            Tok::KwDef => {
                self.next();
                let (name, line) = self.name_token("имя функции")?;
                let _ = line;
                self.expect(Tok::LParen, "«(»")?;
                let params = self.param_list()?;
                self.expect(Tok::RParen, "«)»")?;
                if self.eat(Tok::Arrow) {
                    let _ = self.expr()?;
                }
                let body = self.block()?;
                Ok(Stmt::FuncDef { name, params, body })
            }
            Tok::KwClass => {
                self.next();
                let (name, _) = self.name_token("имя класса")?;
                let mut bases = Vec::new();
                if self.eat(Tok::LParen) {
                    while !matches!(self.peek().0, Tok::RParen | Tok::Eof) {
                        bases.push(self.expr()?);
                        if !self.eat(Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::RParen, "«)»")?;
                }
                let body = self.block()?;
                Ok(Stmt::ClassDef { name, bases, body })
            }
            Tok::KwTry => self.try_statement(),
            Tok::KwWith => unsupported(
                self.line(),
                "with",
                "плагины выполняются в изолированном интерпретаторе без контекстных менеджеров",
            ),
            Tok::KwMatch => unsupported(
                self.line(),
                "match",
                "структурное сопоставление не входит в поддерживаемое подмножество Python",
            ),
            Tok::KwAsync | Tok::KwAwait => unsupported(
                self.line(),
                "async/await",
                "плагины выполняются синхронно в отдельном потоке",
            ),
            _ => {
                let mut first = self.simple_statement()?;
                if self.eat(Tok::Semi) && !matches!(self.peek().0, Tok::Newline | Tok::Eof) {
                    let mut stmts = vec![std::mem::replace(&mut first, Stmt::Pass)];
                    loop {
                        stmts.push(self.simple_statement()?);
                        if !self.eat(Tok::Semi) || matches!(self.peek().0, Tok::Newline | Tok::Eof)
                        {
                            break;
                        }
                    }
                    first = Stmt::If {
                        branches: vec![(Expr::BoolLit(true), stmts)],
                        orelse: Vec::new(),
                    };
                }
                self.eat(Tok::Newline);
                Ok(first)
            }
        }
    }

    fn name_token(&mut self, what: &str) -> PResult<(String, usize)> {
        let (tok, line) = self.next();
        match tok {
            Tok::Name(n) if !n.is_empty() => Ok((n, line)),
            _ => err(line, format!("ожидалось {what}")),
        }
    }

    fn if_statement(&mut self) -> PResult<Stmt> {
        self.next(); // if
        let mut branches = Vec::new();
        let test = self.expr()?;
        let body = self.block()?;
        branches.push((test, body));
        let mut orelse = Vec::new();
        loop {
            self.eat_newlines();
            match self.peek().0 {
                Tok::KwElif => {
                    self.next();
                    let test = self.expr()?;
                    let body = self.block()?;
                    branches.push((test, body));
                }
                Tok::KwElse => {
                    self.next();
                    orelse = self.block()?;
                    break;
                }
                _ => break,
            }
        }
        Ok(Stmt::If { branches, orelse })
    }

    fn try_statement(&mut self) -> PResult<Stmt> {
        self.next(); // try
        let body = self.block()?;
        let mut handlers = Vec::new();
        let mut orelse = Vec::new();
        let mut finally = Vec::new();
        loop {
            self.eat_newlines();
            match self.peek().0 {
                Tok::KwExcept => {
                    self.next();
                    let mut class = None;
                    let mut name = None;
                    if !matches!(self.peek().0, Tok::Colon) {
                        class = Some(self.expr()?);
                        if self.eat(Tok::KwAs) {
                            let (n, _) = self.name_token("имя исключения")?;
                            name = Some(n);
                        }
                    }
                    let hbody = self.block()?;
                    handlers.push(ExceptHandler {
                        class,
                        name,
                        body: hbody,
                    });
                }
                Tok::KwFinally => {
                    self.next();
                    finally = self.block()?;
                    break;
                }
                Tok::KwElse => {
                    self.next();
                    orelse = self.block()?;
                }
                _ => break,
            }
        }
        if handlers.is_empty() && finally.is_empty() {
            return err(self.line(), "try требует except или finally");
        }
        Ok(Stmt::Try {
            body,
            handlers,
            orelse,
            finally,
        })
    }

    fn simple_statement(&mut self) -> PResult<Stmt> {
        match self.peek().0.clone() {
            Tok::KwPass => {
                self.next();
                Ok(Stmt::Pass)
            }
            Tok::KwBreak => {
                self.next();
                Ok(Stmt::Break)
            }
            Tok::KwContinue => {
                self.next();
                Ok(Stmt::Continue)
            }
            Tok::KwReturn => {
                self.next();
                if matches!(self.peek().0, Tok::Newline | Tok::Eof | Tok::Semi) {
                    Ok(Stmt::Return(None))
                } else {
                    Ok(Stmt::Return(Some(self.expr()?)))
                }
            }
            Tok::KwRaise => {
                self.next();
                if matches!(self.peek().0, Tok::Newline | Tok::Eof | Tok::Semi) {
                    Ok(Stmt::Raise(None))
                } else {
                    let e = self.expr()?;
                    if self.eat(Tok::KwFrom) {
                        let _ = self.expr()?;
                    }
                    Ok(Stmt::Raise(Some(e)))
                }
            }
            Tok::KwImport => {
                self.next();
                let mut names = Vec::new();
                loop {
                    let (mut path, _line) = self.name_token("имя модуля")?;
                    while self.eat(Tok::Dot) {
                        let (part, l) = self.name_token("часть имени модуля")?;
                        path.push('.');
                        path.push_str(&part);
                        let _ = l;
                    }
                    let mut alias = None;
                    if self.eat(Tok::KwAs) {
                        let (a, _) = self.name_token("псевдоним")?;
                        alias = Some(a);
                    }
                    names.push((path, alias));
                    if !self.eat(Tok::Comma) {
                        break;
                    }
                }
                Ok(Stmt::Import(names))
            }
            Tok::KwFrom => {
                self.next();
                let (mut module, _line) = self.name_token("имя модуля")?;
                while self.eat(Tok::Dot) {
                    module.push('.');
                    let part = match self.peek().0.clone() {
                        Tok::Name(n) => n,
                        _ => String::new(),
                    };
                    if !part.is_empty() {
                        self.next();
                        module.push_str(&part);
                    }
                }
                self.expect(Tok::KwImport, "«import»")?;
                if self.eat(Tok::Star) {
                    return Ok(Stmt::ImportFrom {
                        module,
                        names: Vec::new(),
                        star: true,
                    });
                }
                let parenthesized = self.eat(Tok::LParen);
                let mut names = Vec::new();
                loop {
                    let (name, l) = self.name_token("имя импорта")?;
                    let mut alias = None;
                    if self.eat(Tok::KwAs) {
                        let (a, l2) = self.name_token("псевдоним")?;
                        let _ = l2;
                        alias = Some(a);
                    }
                    let _ = l;
                    names.push((name, alias));
                    if !self.eat(Tok::Comma) {
                        break;
                    }
                }
                if parenthesized {
                    self.expect(Tok::RParen, "«)»")?;
                }
                Ok(Stmt::ImportFrom {
                    module,
                    names,
                    star: false,
                })
            }
            Tok::KwGlobal => {
                self.next();
                Ok(Stmt::Global(self.name_list()?))
            }
            Tok::KwNonlocal => {
                self.next();
                Ok(Stmt::Nonlocal(self.name_list()?))
            }
            Tok::KwDel => unsupported(
                self.line(),
                "del",
                "удаление имён не входит в поддерживаемое подмножество",
            ),
            Tok::KwAssert => {
                self.next();
                let _ = self.expr()?;
                if self.eat(Tok::Comma) {
                    let _ = self.expr()?;
                }
                Ok(Stmt::Pass)
            }
            Tok::KwYield | Tok::KwAwait => unsupported(
                self.line(),
                "yield/await",
                "генераторы не поддерживаются; используйте списки",
            ),
            Tok::At => unsupported(
                self.line(),
                "@декоратор",
                "декораторы не входят в поддерживаемое подмножество Python",
            ),
            _ => {
                let first = self.expr()?;
                if let Some(op) = self.aug_op() {
                    self.next();
                    let value = self.expr()?;
                    return Ok(Stmt::AugAssign {
                        target: first,
                        op,
                        value,
                    });
                }
                if self.peek().0 == Tok::Assign {
                    // Цепочка a = b = value: все левые части становятся целями.
                    let mut targets = vec![first];
                    while self.eat(Tok::Assign) {
                        let next = self.expr()?;
                        if self.peek().0 == Tok::Assign {
                            targets.push(next);
                        } else {
                            return Ok(Stmt::Assign {
                                targets,
                                value: next,
                            });
                        }
                    }
                    return err(self.line(), "ожидалось значение присваивания");
                }
                Ok(Stmt::Expr(first))
            }
        }
    }

    fn aug_op(&self) -> Option<BinOp> {
        Some(match self.peek().0 {
            Tok::PlusEq => BinOp::Add,
            Tok::MinusEq => BinOp::Sub,
            Tok::StarEq => BinOp::Mul,
            Tok::StarStarEq => BinOp::Pow,
            Tok::SlashEq => BinOp::Div,
            Tok::SlashSlashEq => BinOp::FloorDiv,
            Tok::PercentEq => BinOp::Mod,
            Tok::AmpEq => BinOp::BitAnd,
            Tok::PipeEq => BinOp::BitOr,
            Tok::CaretEq => BinOp::BitXor,
            Tok::LtLtEq => BinOp::Shl,
            Tok::GtGtEq => BinOp::Shr,
            _ => return None,
        })
    }

    fn name_list(&mut self) -> PResult<Vec<String>> {
        let mut names = Vec::new();
        loop {
            let (name, _) = self.name_token("имя")?;
            names.push(name);
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        Ok(names)
    }

    fn target_list(&mut self) -> PResult<Expr> {
        let first = self.target_atom()?;
        if self.peek().0 == Tok::Comma {
            let mut items = vec![first];
            while self.eat(Tok::Comma) {
                if matches!(self.peek().0, Tok::KwIn | Tok::Newline | Tok::Eof) {
                    break;
                }
                items.push(self.target_atom()?);
            }
            return Ok(Expr::Tuple(items));
        }
        Ok(first)
    }

    fn target_atom(&mut self) -> PResult<Expr> {
        match self.peek().0 {
            Tok::LParen => {
                self.next();
                let inner = self.target_list()?;
                self.expect(Tok::RParen, "«)»")?;
                Ok(inner)
            }
            Tok::LBracket => {
                self.next();
                let mut items = Vec::new();
                while !matches!(self.peek().0, Tok::RBracket | Tok::Eof) {
                    items.push(self.target_atom()?);
                    if !self.eat(Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBracket, "«]»")?;
                Ok(Expr::ListLit(items))
            }
            _ => self.postfix(),
        }
    }

    // ---- Выражения ----

    pub fn expr(&mut self) -> PResult<Expr> {
        let value = self.or_test()?;
        if self.eat(Tok::KwIf) {
            let test = self.or_test()?;
            self.expect(Tok::KwElse, "«else»")?;
            let orelse = self.expr()?;
            return Ok(Expr::IfExp {
                test: Box::new(test),
                body: Box::new(value),
                orelse: Box::new(orelse),
            });
        }
        Ok(value)
    }

    fn or_test(&mut self) -> PResult<Expr> {
        let mut items = vec![self.and_test()?];
        while self.eat(Tok::KwOr) {
            items.push(self.and_test()?);
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::BoolOr(items))
        }
    }

    fn and_test(&mut self) -> PResult<Expr> {
        let mut items = vec![self.not_test()?];
        while self.eat(Tok::KwAnd) {
            items.push(self.not_test()?);
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::BoolAnd(items))
        }
    }

    fn not_test(&mut self) -> PResult<Expr> {
        if self.eat(Tok::KwNot) {
            Ok(Expr::Not(Box::new(self.not_test()?)))
        } else {
            self.comparison()
        }
    }

    fn comparison(&mut self) -> PResult<Expr> {
        let first = self.arith(BinLevel::Or)?;
        let mut ops = Vec::new();
        loop {
            let op = match self.peek().0 {
                Tok::EqEq => CmpOp::Eq,
                Tok::NotEq => CmpOp::NotEq,
                Tok::Lt => CmpOp::Lt,
                Tok::LtEq => CmpOp::LtEq,
                Tok::Gt => CmpOp::Gt,
                Tok::GtEq => CmpOp::GtEq,
                Tok::KwIn => CmpOp::In,
                Tok::KwIs => {
                    if matches!(self.peek_at(1).0, Tok::KwNot) {
                        self.next();
                        CmpOp::IsNot
                    } else {
                        CmpOp::Is
                    }
                }
                Tok::KwNot => {
                    if matches!(self.peek_at(1).0, Tok::KwIn) {
                        self.next();
                        CmpOp::NotIn
                    } else {
                        break;
                    }
                }
                _ => break,
            };
            self.next();
            let right = self.arith(BinLevel::Or)?;
            ops.push((op, right));
        }
        if ops.is_empty() {
            Ok(first)
        } else {
            Ok(Expr::Compare(Box::new(first), ops))
        }
    }

    fn arith(&mut self, level: BinLevel) -> PResult<Expr> {
        if level == BinLevel::Unary {
            return self.unary();
        }
        let mut left = self.arith(level.prev())?;
        loop {
            let op = match (&self.peek().0, level) {
                (Tok::Pipe, BinLevel::Or) => BinOp::BitOr,
                (Tok::Caret, BinLevel::Xor) => BinOp::BitXor,
                (Tok::Amp, BinLevel::And) => BinOp::BitAnd,
                (Tok::LtLt, BinLevel::Shift) => BinOp::Shl,
                (Tok::GtGt, BinLevel::Shift) => BinOp::Shr,
                (Tok::Plus, BinLevel::AddSub) => BinOp::Add,
                (Tok::Minus, BinLevel::AddSub) => BinOp::Sub,
                (Tok::Star, BinLevel::MulDiv) => BinOp::Mul,
                (Tok::Slash, BinLevel::MulDiv) => BinOp::Div,
                (Tok::SlashSlash, BinLevel::MulDiv) => BinOp::FloorDiv,
                (Tok::Percent, BinLevel::MulDiv) => BinOp::Mod,
                (Tok::At, BinLevel::MulDiv) => BinOp::MatMul,
                _ => break,
            };
            self.next();
            let right = self.arith(level.prev())?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> PResult<Expr> {
        match self.peek().0 {
            Tok::Minus => {
                self.next();
                Ok(Expr::Unary(UnOp::Neg, Box::new(self.unary()?)))
            }
            Tok::Plus => {
                self.next();
                Ok(Expr::Unary(UnOp::Pos, Box::new(self.unary()?)))
            }
            Tok::Tilde => {
                self.next();
                Ok(Expr::Unary(UnOp::Invert, Box::new(self.unary()?)))
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> PResult<Expr> {
        let base = self.postfix()?;
        if self.eat(Tok::StarStar) {
            let exp = self.unary()?;
            return Ok(Expr::Bin(BinOp::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn param_list(&mut self) -> PResult<Vec<Param>> {
        let mut params = Vec::new();
        while !matches!(self.peek().0, Tok::RParen | Tok::Eof | Tok::Colon) {
            match self.peek().0.clone() {
                Tok::Star => {
                    return unsupported(
                        self.line(),
                        "*args/**kwargs",
                        "интерпретатор плагинов Rustgram их не поддерживает",
                    );
                }
                Tok::Slash => {
                    self.next();
                    continue;
                }
                Tok::Name(name) => {
                    self.next();
                    if self.eat(Tok::Colon) {
                        let _ = self.expr()?;
                    }
                    let mut default = None;
                    if self.eat(Tok::Assign) {
                        default = Some(self.expr()?);
                    }
                    params.push(Param { name, default });
                }
                _ => {
                    return err(self.line(), "ожидалось имя параметра");
                }
            }
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        Ok(params)
    }

    fn lambda(&mut self) -> PResult<Expr> {
        self.next(); // lambda
        let mut params = Vec::new();
        while !matches!(self.peek().0, Tok::Colon | Tok::Eof) {
            let (name, line) = self.name_token("имя параметра lambda")?;
            let _ = line;
            let mut default = None;
            if self.eat(Tok::Assign) {
                default = Some(self.expr()?);
            }
            params.push(Param { name, default });
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::Colon, "«:»")?;
        let body = self.expr()?;
        Ok(Expr::Lambda {
            params,
            body: Box::new(body),
        })
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut value = self.atom()?;
        loop {
            match self.peek().0 {
                Tok::Dot => {
                    self.next();
                    let (name, line) = self.name_token("имя атрибута")?;
                    let _ = line;
                    value = Expr::Attribute(Box::new(value), name);
                }
                Tok::LParen => {
                    self.next();
                    let mut args = Vec::new();
                    let mut kwargs = Vec::new();
                    while !matches!(self.peek().0, Tok::RParen | Tok::Eof) {
                        if let Tok::Name(name) = self.peek().0.clone()
                            && matches!(self.peek_at(1).0, Tok::Assign)
                            && !matches!(self.peek_at(2).0, Tok::EqEq)
                        {
                            self.next();
                            self.next();
                            let value = self.expr()?;
                            kwargs.push((name, value));
                            if self.eat(Tok::Comma) {
                                continue;
                            }
                            break;
                        }
                        args.push(self.expr()?);
                        if !self.eat(Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::RParen, "«)»")?;
                    value = Expr::Call {
                        func: Box::new(value),
                        args,
                        kwargs,
                    };
                }
                Tok::LBracket => {
                    self.next();
                    let index = self.subscript()?;
                    self.expect(Tok::RBracket, "«]»")?;
                    value = Expr::Subscript {
                        value: Box::new(value),
                        index: Box::new(index),
                    };
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn subscript(&mut self) -> PResult<Expr> {
        let parse_part = |p: &mut Parser| -> PResult<Option<Box<Expr>>> {
            if matches!(p.peek().0, Tok::Colon | Tok::RBracket) {
                Ok(None)
            } else {
                Ok(Some(Box::new(p.expr()?)))
            }
        };
        if matches!(self.peek().0, Tok::Colon) {
            self.next();
            let stop = parse_part(self)?;
            if self.eat(Tok::Colon) {
                let step = parse_part(self)?;
                return Ok(Expr::Slice(None, stop, step));
            }
            return Ok(Expr::Slice(None, stop, None));
        }
        let first = self.expr()?;
        if self.eat(Tok::Colon) {
            let stop = parse_part(self)?;
            if self.eat(Tok::Colon) {
                let step = parse_part(self)?;
                return Ok(Expr::Slice(Some(Box::new(first)), stop, step));
            }
            return Ok(Expr::Slice(Some(Box::new(first)), stop, None));
        }
        // Кортежный индекс: a[1, 2] и аннотации Dict[str, Any].
        if self.peek().0 == Tok::Comma {
            let mut items = vec![first];
            while self.eat(Tok::Comma) {
                if matches!(self.peek().0, Tok::RBracket | Tok::Eof) {
                    break;
                }
                items.push(self.expr()?);
            }
            return Ok(Expr::Tuple(items));
        }
        Ok(first)
    }

    fn atom(&mut self) -> PResult<Expr> {
        match self.peek().0.clone() {
            Tok::Int(v) => {
                self.next();
                Ok(Expr::IntLit(v))
            }
            Tok::Float(v) => {
                self.next();
                Ok(Expr::FloatLit(v))
            }
            Tok::Str(s) => {
                self.next();
                let mut text = s;
                while let Tok::Str(next) = self.peek().0.clone() {
                    self.next();
                    text.push_str(&next);
                }
                Ok(Expr::StrLit(text))
            }
            Tok::FStr(parts) => {
                self.next();
                Ok(Expr::FString(parts))
            }
            Tok::Name(name) if name == "\u{0}bytes" => unsupported(
                self.line(),
                "bytes",
                "байтовые строки недоступны в песочнице плагинов iOS",
            ),
            Tok::Name(name) if name.starts_with('\u{0}') => {
                unsupported(self.line(), &name[1..], "см. документацию плагинов")
            }
            Tok::Name(name) => {
                self.next();
                Ok(Expr::Name(name))
            }
            Tok::KwNone => {
                self.next();
                Ok(Expr::NoneLit)
            }
            Tok::KwTrue => {
                self.next();
                Ok(Expr::BoolLit(true))
            }
            Tok::KwFalse => {
                self.next();
                Ok(Expr::BoolLit(false))
            }
            Tok::KwLambda => self.lambda(),
            Tok::LParen => {
                self.next();
                if self.eat(Tok::RParen) {
                    return Ok(Expr::Tuple(Vec::new()));
                }
                let first = self.expr()?;
                if self.peek().0 == Tok::Comma {
                    let mut items = vec![first];
                    while self.eat(Tok::Comma) {
                        if matches!(self.peek().0, Tok::RParen | Tok::Eof) {
                            break;
                        }
                        items.push(self.expr()?);
                    }
                    self.expect(Tok::RParen, "«)»")?;
                    return Ok(Expr::Tuple(items));
                }
                self.expect(Tok::RParen, "«)»")?;
                Ok(first)
            }
            Tok::LBracket => {
                self.next();
                if self.eat(Tok::RBracket) {
                    return Ok(Expr::ListLit(Vec::new()));
                }
                let first = self.expr()?;
                if self.peek().0 == Tok::KwFor {
                    self.next();
                    let target = self.target_list()?;
                    self.expect(Tok::KwIn, "«in»")?;
                    let iter = self.or_test()?;
                    let mut ifs = Vec::new();
                    while self.eat(Tok::KwIf) {
                        ifs.push(self.or_test()?);
                    }
                    self.expect(Tok::RBracket, "«]»")?;
                    return Ok(Expr::ListComp {
                        elt: Box::new(first),
                        target: Box::new(target),
                        iter: Box::new(iter),
                        ifs,
                    });
                }
                let mut items = vec![first];
                while self.eat(Tok::Comma) {
                    if matches!(self.peek().0, Tok::RBracket | Tok::Eof) {
                        break;
                    }
                    items.push(self.expr()?);
                }
                self.expect(Tok::RBracket, "«]»")?;
                Ok(Expr::ListLit(items))
            }
            Tok::LBrace => {
                self.next();
                if self.eat(Tok::RBrace) {
                    return Ok(Expr::DictLit(Vec::new()));
                }
                let first = self.expr()?;
                if self.eat(Tok::Colon) {
                    let mut pairs = vec![(first, self.expr()?)];
                    while self.eat(Tok::Comma) {
                        if matches!(self.peek().0, Tok::RBrace | Tok::Eof) {
                            break;
                        }
                        let key = self.expr()?;
                        self.expect(Tok::Colon, "«:»")?;
                        pairs.push((key, self.expr()?));
                    }
                    self.expect(Tok::RBrace, "«}»")?;
                    return Ok(Expr::DictLit(pairs));
                }
                if self.peek().0 == Tok::KwFor {
                    return unsupported(
                        self.line(),
                        "генераторы словарей/множеств",
                        "поддерживаются только списковые включения [x for x in y]",
                    );
                }
                let mut items = vec![first];
                while self.eat(Tok::Comma) {
                    if matches!(self.peek().0, Tok::RBrace | Tok::Eof) {
                        break;
                    }
                    items.push(self.expr()?);
                }
                self.expect(Tok::RBrace, "«}»")?;
                Ok(Expr::SetLit(items))
            }
            tok => err(self.line(), format!("неожиданный токен {tok:?}")),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum BinLevel {
    Or,
    Xor,
    And,
    Shift,
    AddSub,
    MulDiv,
    Unary,
}

impl BinLevel {
    fn prev(self) -> Self {
        use BinLevel::*;
        match self {
            Or => Xor,
            Xor => And,
            And => Shift,
            Shift => AddSub,
            AddSub => MulDiv,
            MulDiv => Unary,
            Unary => Unary,
        }
    }
}

// ---------------------------------------------------------------------------
// Метаданные плагина
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginMeta {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub icon: String,
    pub app_version: String,
    pub sdk_version: String,
    pub requirements: Vec<String>,
    pub categories: Vec<String>,
}

/// Вытаскивает метаданные из верхнего уровня модуля (как это делает
/// загрузчик exteraGram через AST).
pub fn extract_metadata(module: &Module) -> PResult<PluginMeta> {
    let mut meta = PluginMeta {
        version: "1.0".to_owned(),
        ..PluginMeta::default()
    };
    let mut has_id = false;
    let mut has_name = false;
    for stmt in &module.body {
        if let Stmt::Assign { targets, value } = stmt {
            for target in targets {
                let Expr::Name(name) = target else { continue };
                match name.as_str() {
                    "__id__" => {
                        meta.id = expect_str(value, "__id__")?;
                        has_id = true;
                    }
                    "__name__" => {
                        meta.name = expect_str(value, "__name__")?;
                        has_name = true;
                    }
                    "__description__" => meta.description = expect_str(value, name)?,
                    "__author__" => meta.author = expect_str(value, name)?,
                    "__version__" => meta.version = expect_str(value, name)?,
                    "__icon__" => meta.icon = expect_str(value, name)?,
                    "__app_version__" => meta.app_version = expect_str(value, name)?,
                    "__sdk_version__" => meta.sdk_version = expect_str(value, name)?,
                    "__requirements__" => {
                        if let Expr::ListLit(items) = value {
                            for item in items {
                                meta.requirements
                                    .push(expect_str(item, "__requirements__")?);
                            }
                        } else if let Expr::StrLit(s) = value
                            && !s.trim().is_empty()
                        {
                            meta.requirements.push(s.clone());
                        }
                    }
                    "__category__" => match value {
                        Expr::StrLit(s) => meta.categories.push(s.clone()),
                        Expr::ListLit(items) => {
                            for item in items {
                                meta.categories.push(expect_str(item, "__category__")?);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
    }
    if !has_id {
        return err(0, "в плагине нет обязательной метадаты __id__");
    }
    if !has_name {
        return err(0, "в плагине нет обязательной метадаты __name__");
    }
    Ok(meta)
}

fn expect_str(expr: &Expr, field: &str) -> PResult<String> {
    match expr {
        Expr::StrLit(s) => Ok(s.clone()),
        _ => err(
            0,
            format!(
                "{field} должен быть строковым литералом (загрузчик читает метадату через AST)"
            ),
        ),
    }
}

/// Проверяет `__id__` по правилам exteraGram: 2–32 символа, начинается
/// с буквы, только латиница/цифры/`_`/`-`.
pub fn valid_plugin_id(id: &str) -> bool {
    let len = id.chars().count();
    if !(2..=32).contains(&len) {
        return false;
    }
    let mut chars = id.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphabetic() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
