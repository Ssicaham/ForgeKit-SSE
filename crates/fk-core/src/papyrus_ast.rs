//! Разбор исходников Papyrus (.psc).
use std::rc::Rc;

/// Сообщение компилятора: строка и столбец с единицы.
#[derive(Clone, Debug, PartialEq)]
pub struct Diag {
    pub line: u32,
    pub col: u32,
    pub msg: String,
    pub warn: bool,
}
pub type Pos = (u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Id(String),
    Int(i32),
    Float(f32),
    Str(String),
    Doc(String),
    Op(&'static str),
    Nl,
    Eof,
}

const OPS: [&str; 26] = ["||", "&&", "==", "!=", ">=", "<=", "+=", "-=", "*=", "/=", "%=", "(", ")", "[", "]", ",", ".", "=", "+", "-", "*", "/", "%", "!", ">", "<"];

pub fn lex(src: &str) -> (Vec<(Tok, Pos)>, Vec<Diag>) {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut line, mut start) = (0, 1u32, 0usize);
    let (mut out, mut err): (Vec<(Tok, Pos)>, Vec<Diag>) = (vec![], vec![]);
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    while i < c.len() {
        let pos = (line, (i - start) as u32 + 1);
        let mut say = |m: String, warn: bool| err.push(Diag { line: pos.0, col: pos.1, msg: m, warn });
        let ch = c[i];
        let block = |from: usize, close: &[char], line: &mut u32, start: &mut usize| -> Option<(String, usize)> {
            let mut j = from;
            while j < c.len() {
                if c[j..].starts_with(close) {
                    return Some((c[from..j].iter().collect(), j + close.len()));
                }
                if c[j] == '\n' {
                    *line += 1;
                    *start = j + 1;
                }
                j += 1;
            }
            None
        };
        match ch {
            '\n' => {
                out.push((Tok::Nl, pos));
                i += 1;
                line += 1;
                start = i;
            }
            ';' if at(i + 1) == '/' => match block(i + 2, &['/', ';'], &mut line, &mut start) {
                Some((_, n)) => i = n,
                None => {
                    say(t!("комментарий «;/» не закрыт").into(), false);
                    break;
                }
            },
            ';' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '{' => match block(i + 1, &['}'], &mut line, &mut start) {
                Some((s, n)) => {
                    out.push((Tok::Doc(s.trim().replace('\r', "")), pos));
                    i = n;
                }
                None => {
                    say(t!("описание «{» не закрыто").into(), false);
                    break;
                }
            },
            // Продолжение строки.
            '\\' => {
                let mut j = i + 1;
                while at(j) == ' ' || at(j) == '\t' || at(j) == '\r' {
                    j += 1;
                }
                if at(j) == ';' && at(j + 1) != '/' {
                    while j < c.len() && c[j] != '\n' {
                        j += 1;
                    }
                }
                if at(j) == '\n' {
                    line += 1;
                    start = j + 1;
                } else {
                    say(t!("после «\\» должен быть конец строки").into(), false);
                }
                i = j + 1;
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match at(i) {
                        '"' => break,
                        '\\' => {
                            i += 1;
                            match at(i) {
                                'n' => s.push('\n'),
                                't' => s.push('\t'),
                                '\\' => s.push('\\'),
                                '"' => s.push('"'),
                                x => {
                                    say(tf!("неизвестная последовательность «\\{x}» в строке"), false);
                                }
                            }
                        }
                        '\0' | '\n' => {
                            say(t!("строка не закрыта кавычкой").into(), false);
                            i -= 1;
                            break;
                        }
                        x => s.push(x),
                    }
                    i += 1;
                }
                i += 1;
                out.push((Tok::Str(s), pos));
            }
            _ if ch.is_whitespace() || ch == '\u{feff}' => i += 1,
            _ if ch.is_ascii_digit() => {
                let s = i;
                if ch == '0' && matches!(at(i + 1), 'x' | 'X') {
                    i += 2;
                    while at(i).is_ascii_hexdigit() {
                        i += 1;
                    }
                    let t: String = c[s + 2..i].iter().collect();
                    match u32::from_str_radix(&t, 16) {
                        Ok(v) => out.push((Tok::Int(v as i32), pos)),
                        Err(_) => say(tf!("неверное шестнадцатеричное число 0x{t}"), false),
                    }
                    continue;
                }
                while at(i).is_ascii_digit() {
                    i += 1;
                }
                let fl = at(i) == '.' && at(i + 1).is_ascii_digit();
                if fl {
                    i += 1;
                    while at(i).is_ascii_digit() {
                        i += 1;
                    }
                }
                let t: String = c[s..i].iter().collect();
                if fl {
                    out.push((Tok::Float(t.parse().unwrap_or(0.0)), pos));
                } else {
                    let neg = matches!(out.last(), Some((Tok::Op("-"), _)));
                    let v = match t.parse::<i64>() {
                        Ok(v) if v <= i32::MAX as i64 => v as i32,
                        Ok(2147483648) if neg => i32::MIN,
                        // Компилятор CK молча берёт наибольшее число — поступаем так же, но предупреждаем.
                        _ => {
                            say(tf!("число {t} не помещается в Int: будет взято {}", i32::MAX), true);
                            i32::MAX
                        }
                    };
                    out.push((Tok::Int(v), pos));
                }
            }
            _ if ch.is_ascii_alphabetic() || ch == '_' => {
                let s = i;
                while at(i).is_ascii_alphanumeric() || at(i) == '_' {
                    i += 1;
                }
                out.push((Tok::Id(c[s..i].iter().collect()), pos));
            }
            _ => match OPS.iter().find(|o| c[i..].iter().copied().take(o.len()).eq(o.chars())) {
                Some(o) => {
                    out.push((Tok::Op(o), pos));
                    i += o.len();
                }
                None => {
                    say(tf!("недопустимый символ «{ch}»"), false);
                    i += 1;
                }
            },
        }
    }
    let p = (line, (i.max(start) - start) as u32 + 1);
    out.push((Tok::Nl, p));
    out.push((Tok::Eof, p));
    (out, err)
}

/// Тип как написан: имя и признак массива.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TyName {
    pub name: String,
    pub array: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    None,
    Bool(bool),
    Int(i32),
    Float(f32),
    Str(String),
}
#[derive(Clone, Debug)]
pub struct Expr {
    pub pos: Pos,
    pub kind: Ek,
}
#[derive(Clone, Debug)]
pub enum Ek {
    Lit(Lit),
    Id(String),
    Un(&'static str, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Cast(Box<Expr>, TyName),
    /// Вызов: объект слева (если есть), имя, аргументы с необязательными именами.
    Call(Option<Box<Expr>>, String, Vec<(Option<String>, Expr)>),
    Dot(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    New(String, i32),
}
#[derive(Clone, Debug)]
pub struct Stmt {
    pub line: u32,
    pub pos: Pos,
    pub kind: Sk,
}
#[derive(Clone, Debug)]
pub enum Sk {
    Decl(TyName, String, Option<Expr>),
    Assign(Expr, &'static str, Expr),
    Expr(Expr),
    Return(Option<Expr>),
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>),
    While(Expr, Vec<Stmt>),
}
#[derive(Clone, Debug)]
pub struct Param {
    pub ty: TyName,
    pub name: String,
    pub default: Option<Lit>,
}
#[derive(Clone, Debug)]
pub struct FnDef {
    pub pos: Pos,
    pub name: String,
    pub ret: Option<TyName>,
    pub event: bool,
    pub params: Vec<Param>,
    pub global: bool,
    pub native: bool,
    pub flags: Vec<(String, Pos)>,
    pub doc: String,
    pub body: Vec<Stmt>,
}
#[derive(Clone, Debug)]
pub struct VarDef {
    pub pos: Pos,
    pub ty: TyName,
    pub name: String,
    pub init: Option<Lit>,
    pub flags: Vec<(String, Pos)>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum PropKind {
    Auto,
    ReadOnly,
    Full,
}
#[derive(Clone, Debug)]
pub struct PropDef {
    pub pos: Pos,
    pub ty: TyName,
    pub name: String,
    pub init: Option<Lit>,
    pub kind: PropKind,
    pub flags: Vec<(String, Pos)>,
    pub doc: String,
    pub get: Option<Rc<FnDef>>,
    pub set: Option<Rc<FnDef>>,
}
#[derive(Clone, Debug, Default)]
pub struct Script {
    pub name: String,
    pub pos: Pos,
    pub parent: Option<(String, Pos)>,
    pub flags: Vec<(String, Pos)>,
    pub doc: String,
    pub imports: Vec<(String, Pos)>,
    pub vars: Vec<VarDef>,
    pub props: Vec<PropDef>,
    /// Состояния: имя (пустое — по умолчанию), auto, функции.
    pub states: Vec<(String, bool, Vec<Rc<FnDef>>)>,
}

struct P {
    t: Vec<(Tok, Pos)>,
    i: usize,
    err: Vec<Diag>,
}
struct Stop;
type R<T> = Result<T, Stop>;

const RESERVED: &[&str] = &[
    "scriptname", "extends", "import", "function", "endfunction", "event", "endevent", "state", "endstate", "property", "endproperty", "auto", "autoreadonly", "if",
    "elseif", "else", "endif", "while", "endwhile", "return", "global", "native", "new", "as", "true", "false", "none", "self", "parent", "int", "float", "bool", "string",
];

impl P {
    fn tok(&self) -> &Tok {
        &self.t[self.i].0
    }
    fn pos(&self) -> Pos {
        self.t[self.i].1
    }
    fn fail<T>(&mut self, m: impl Into<String>) -> R<T> {
        let p = self.pos();
        self.err.push(Diag { line: p.0, col: p.1, msg: m.into(), warn: false });
        Err(Stop)
    }
    fn show(&self) -> String {
        match self.tok() {
            Tok::Id(s) => format!("«{s}»"),
            Tok::Op(s) => format!("«{s}»"),
            Tok::Int(v) => v.to_string(),
            Tok::Float(v) => v.to_string(),
            Tok::Str(_) => t!("строка").into(),
            Tok::Doc(_) => t!("описание {}").into(),
            Tok::Nl => t!("конец строки").into(),
            Tok::Eof => t!("конец файла").into(),
        }
    }
    fn next(&mut self) -> Tok {
        let t = self.t[self.i].0.clone();
        if self.i + 1 < self.t.len() {
            self.i += 1;
        }
        t
    }
    fn is(&self, w: &str) -> bool {
        matches!(self.tok(), Tok::Id(s) if s.eq_ignore_ascii_case(w))
    }
    fn is_at(&self, d: usize, w: &str) -> bool {
        matches!(self.t.get(self.i + d), Some((Tok::Id(s), _)) if s.eq_ignore_ascii_case(w))
    }
    fn word(&mut self, w: &str) -> bool {
        let ok = self.is(w);
        if ok {
            self.next();
        }
        ok
    }
    fn op(&mut self, o: &str) -> bool {
        let ok = matches!(self.tok(), Tok::Op(x) if *x == o);
        if ok {
            self.next();
        }
        ok
    }
    fn need(&mut self, o: &str) -> R<()> {
        if self.op(o) { Ok(()) } else { let s = self.show(); self.fail(tf!("ожидалось «{o}», а здесь {s}")) }
    }
    fn ident(&mut self, what: &str) -> R<String> {
        match self.tok().clone() {
            Tok::Id(s) if !RESERVED.contains(&s.to_lowercase().as_str()) => {
                self.next();
                Ok(s)
            }
            _ => {
                let s = self.show();
                self.fail(tf!("ожидалось {what}, а здесь {s}"))
            }
        }
    }
    fn eol(&mut self) -> R<()> {
        match self.tok() {
            Tok::Nl => {
                self.next();
                Ok(())
            }
            Tok::Eof => Ok(()),
            _ => {
                let s = self.show();
                self.fail(tf!("лишнее в конце строки: {s}"))
            }
        }
    }
    fn skip_nl(&mut self) {
        while matches!(self.tok(), Tok::Nl) {
            self.next();
        }
    }
    fn skip_line(&mut self) {
        while !matches!(self.tok(), Tok::Nl | Tok::Eof) {
            self.next();
        }
    }
    fn doc(&mut self) -> String {
        let save = self.i;
        self.skip_nl();
        if let Tok::Doc(s) = self.tok().clone() {
            self.next();
            return s;
        }
        self.i = save;
        String::new()
    }
    fn ty(&mut self) -> R<TyName> {
        let name = match self.tok().clone() {
            Tok::Id(s) if !RESERVED.contains(&s.to_lowercase().as_str()) || ["int", "float", "bool", "string"].contains(&s.to_lowercase().as_str()) => s,
            _ => {
                let s = self.show();
                return self.fail(tf!("ожидался тип, а здесь {s}"));
            }
        };
        self.next();
        let array = self.op("[");
        if array {
            self.need("]")?;
        }
        Ok(TyName { name, array })
    }
    fn lit(&mut self) -> R<Lit> {
        let neg = self.op("-");
        let l = match self.tok().clone() {
            Tok::Int(v) => Lit::Int(if neg { v.wrapping_neg() } else { v }),
            Tok::Float(v) => Lit::Float(if neg { -v } else { v }),
            Tok::Str(s) if !neg => Lit::Str(s),
            Tok::Id(s) if !neg && s.eq_ignore_ascii_case("true") => Lit::Bool(true),
            Tok::Id(s) if !neg && s.eq_ignore_ascii_case("false") => Lit::Bool(false),
            Tok::Id(s) if !neg && s.eq_ignore_ascii_case("none") => Lit::None,
            _ => {
                let s = self.show();
                return self.fail(tf!("здесь допустимо только готовое значение (число, строка, true/false, none), а не {s}"));
            }
        };
        self.next();
        Ok(l)
    }
    /// Слова в конце объявления: global, native, auto и пользовательские флаги.
    fn flags(&mut self) -> Vec<(String, Pos)> {
        let mut v = vec![];
        while let Tok::Id(s) = self.tok().clone() {
            v.push((s, self.pos()));
            self.next();
        }
        v
    }

    fn script(&mut self) -> R<Script> {
        self.skip_nl();
        // Описание перед заголовком допускается и никуда не попадает.
        while matches!(self.tok(), Tok::Doc(_)) {
            self.next();
            self.skip_nl();
        }
        if !self.word("scriptname") {
            let s = self.show();
            return self.fail(tf!("скрипт должен начинаться со ScriptName, а здесь {s}"));
        }
        let mut s = Script { pos: self.pos(), name: self.ident(t!("имя скрипта"))?, ..Default::default() };
        if self.word("extends") {
            let p = self.pos();
            s.parent = Some((self.ident(t!("имя родительского скрипта"))?, p));
        }
        s.flags = self.flags();
        if self.eol().is_err() {
            self.skip_line();
        }
        s.doc = self.doc();
        s.states.push((String::new(), false, vec![]));
        loop {
            self.skip_nl();
            if matches!(self.tok(), Tok::Eof) {
                break;
            }
            let from = self.i;
            if self.item(&mut s).is_err() {
                self.recover(from);
            }
        }
        Ok(s)
    }
    /// После ошибки внутри функции или состояния продолжаем со следующего объявления.
    fn recover(&mut self, from: usize) {
        self.skip_line();
        if self.i == from {
            self.next();
        }
    }
    fn item(&mut self, s: &mut Script) -> R<()> {
        if self.word("import") {
            let p = self.pos();
            let n = self.ident(t!("имя скрипта"))?;
            s.imports.push((n, p));
            return self.eol();
        }
        let auto = self.is("auto") && self.is_at(1, "state");
        if auto || self.is("state") {
            if auto {
                self.next();
            }
            self.next();
            let name = self.ident(t!("имя состояния"))?;
            self.eol()?;
            let mut f = vec![];
            loop {
                self.skip_nl();
                if self.word("endstate") {
                    break;
                }
                if matches!(self.tok(), Tok::Eof) {
                    return self.fail(tf!("состояние {name} не закрыто: нет EndState"));
                }
                match self.function() {
                    Ok(x) => f.push(Rc::new(x)),
                    Err(_) => {
                        self.skip_line();
                        // Дальше внутри состояния могут идти нормальные функции.
                        while !matches!(self.tok(), Tok::Eof) && !self.is("endstate") && !self.starts_function() {
                            self.next();
                        }
                    }
                }
            }
            s.states.push((name, auto, f));
            return self.eol();
        }
        if self.starts_function() {
            let f = self.function()?;
            s.states[0].2.push(Rc::new(f));
            return Ok(());
        }
        let pos = self.pos();
        let ty = self.ty()?;
        if self.word("property") {
            let p = self.property(ty)?;
            s.props.push(p);
            return Ok(());
        }
        let pos = (pos.0, self.pos().1);
        let name = self.ident(t!("имя переменной"))?;
        let init = if self.op("=") { Some(self.lit()?) } else { None };
        let flags = self.flags();
        s.vars.push(VarDef { pos, ty, name, init, flags });
        self.eol()
    }
    fn starts_function(&self) -> bool {
        // Function, Event, Тип Function, Тип[] Function
        self.is("function") || self.is("event") || self.is_at(1, "function") || (self.is_at(3, "function") && matches!(self.t.get(self.i + 1), Some((Tok::Op("["), _))))
    }
    fn property(&mut self, ty: TyName) -> R<PropDef> {
        let pos = self.pos();
        let name = self.ident(t!("имя свойства"))?;
        let init = if self.op("=") { Some(self.lit()?) } else { None };
        let mut flags = self.flags();
        let mut take = |w: &str| {
            let i = flags.iter().position(|f| f.0.eq_ignore_ascii_case(w));
            i.map(|i| flags.remove(i)).is_some()
        };
        let kind = if take("auto") { PropKind::Auto } else if take("autoreadonly") { PropKind::ReadOnly } else { PropKind::Full };
        self.eol()?;
        let doc = self.doc();
        let mut p = PropDef { pos, ty, name, init, kind, flags, doc, get: None, set: None };
        if p.kind != PropKind::Full {
            return Ok(p);
        }
        loop {
            self.skip_nl();
            if self.word("endproperty") {
                break;
            }
            if !self.starts_function() {
                let s = self.show();
                return self.fail(tf!("свойство {}: ожидались Function Get/Set или EndProperty, а здесь {s} (может быть, забыто Auto?)", p.name));
            }
            let f = Rc::new(self.function()?);
            let slot = if f.name.eq_ignore_ascii_case("get") { &mut p.get } else { &mut p.set };
            *slot = Some(f);
        }
        self.eol()?;
        Ok(p)
    }
    fn function(&mut self) -> R<FnDef> {
        let mut ret = None;
        if !self.starts_function() {
            let s = self.show();
            return self.fail(tf!("ожидались Function или Event, а здесь {s}"));
        }
        if !self.is("function") && !self.is("event") {
            ret = Some(self.ty()?);
        }
        let event = self.is("event");
        self.next();
        let pos = self.pos();
        let name = match self.tok().clone() {
            Tok::Id(s) => {
                self.next();
                s
            }
            _ => self.ident(t!("имя функции"))?,
        };
        self.need("(")?;
        let mut params = vec![];
        while !self.op(")") {
            if !params.is_empty() {
                self.need(",")?;
            }
            let ty = self.ty()?;
            let name = self.ident(t!("имя параметра"))?;
            let default = if self.op("=") { Some(self.lit()?) } else { None };
            params.push(Param { ty, name, default });
        }
        let mut flags = self.flags();
        let mut take = |w: &str| {
            let i = flags.iter().position(|f| f.0.eq_ignore_ascii_case(w));
            i.map(|i| flags.remove(i)).is_some()
        };
        let (global, native) = (take("global"), take("native"));
        self.eol()?;
        let doc = self.doc();
        let mut f = FnDef { pos, name, ret, event, params, global, native, flags, doc, body: vec![] };
        if !native {
            let end = if event { "endevent" } else { "endfunction" };
            f.body = self.block(&[end], &f.name.clone())?;
            self.next();
            self.eol()?;
        }
        Ok(f)
    }
    /// Операторы до одного из завершающих слов; само слово остаётся непрочитанным.
    fn block(&mut self, ends: &[&str], what: &str) -> R<Vec<Stmt>> {
        let mut v = vec![];
        loop {
            self.skip_nl();
            if ends.iter().any(|e| self.is(e)) {
                return Ok(v);
            }
            const OTHER: [&str; 11] = ["endfunction", "endevent", "endif", "endwhile", "else", "elseif", "endstate", "endproperty", "function", "event", "state"];
            if matches!(self.tok(), Tok::Eof) || OTHER.iter().any(|e| self.is(e)) {
                let s = self.show();
                return self.fail(tf!("{what}: ожидалось {}, а здесь {s}", ends.join(" / ")));
            }
            match self.stmt() {
                Ok(s) => v.push(s),
                Err(_) => self.skip_line(),
            }
        }
    }
    fn stmt(&mut self) -> R<Stmt> {
        let pos = self.pos();
        let mk = |kind| Stmt { line: pos.0, pos, kind };
        if self.word("return") {
            let e = if matches!(self.tok(), Tok::Nl | Tok::Eof) { None } else { Some(self.expr()?) };
            self.eol()?;
            return Ok(mk(Sk::Return(e)));
        }
        if self.word("if") {
            let mut arms = vec![];
            let mut other = None;
            let c = self.cond();
            arms.push((c, self.block(&["elseif", "else", "endif"], "If")?));
            loop {
                if self.word("elseif") {
                    let c = self.cond();
                    arms.push((c, self.block(&["elseif", "else", "endif"], "ElseIf")?));
                } else if self.word("else") {
                    if self.eol().is_err() {
                        self.skip_line();
                    }
                    other = Some(self.block(&["endif"], "Else")?);
                } else {
                    self.next();
                    self.eol()?;
                    return Ok(mk(Sk::If(arms, other)));
                }
            }
        }
        if self.word("while") {
            let c = self.cond();
            let b = self.block(&["endwhile"], "While")?;
            self.next();
            self.eol()?;
            return Ok(mk(Sk::While(c, b)));
        }
        // Объявление: Тип имя … или Тип[] имя …
        let id = |d: usize| matches!(self.t.get(self.i + d), Some((Tok::Id(_), _)));
        let br = |d: usize, o: &str| matches!(self.t.get(self.i + d), Some((Tok::Op(x), _)) if *x == o);
        let decl = id(0) && ((id(1) && !self.is_at(1, "as")) || (br(1, "[") && br(2, "]")));
        if decl {
            let ty = self.ty()?;
            let name = self.ident(t!("имя переменной"))?;
            let e = if self.op("=") { Some(self.expr()?) } else { None };
            self.eol()?;
            return Ok(mk(Sk::Decl(ty, name, e)));
        }
        let e = self.expr()?;
        for o in ["=", "+=", "-=", "*=", "/=", "%="] {
            if self.op(o) {
                let v = self.expr()?;
                self.eol()?;
                return Ok(mk(Sk::Assign(e, o, v)));
            }
        }
        self.eol()?;
        Ok(mk(Sk::Expr(e)))
    }
    /// Условие If/While; при ошибке тело всё равно разбираем дальше.
    fn cond(&mut self) -> Expr {
        let pos = self.pos();
        let r = self.expr().and_then(|e| self.eol().map(|_| e));
        r.unwrap_or_else(|_| {
            self.skip_line();
            Expr { pos, kind: Ek::Lit(Lit::Bool(true)) }
        })
    }

    fn bin(&mut self, lv: usize) -> R<Expr> {
        const LV: [&[&str]; 5] = [&["||"], &["&&"], &["==", "!=", ">=", "<=", ">", "<"], &["+", "-"], &["*", "/", "%"]];
        if lv == LV.len() {
            return self.unary();
        }
        let mut l = self.bin(lv + 1)?;
        loop {
            let pos = self.pos();
            let Some(o) = LV[lv].iter().find(|o| matches!(self.tok(), Tok::Op(x) if x == *o)) else { return Ok(l) };
            self.next();
            let r = self.bin(lv + 1)?;
            l = Expr { pos, kind: Ek::Bin(o, Box::new(l), Box::new(r)) };
        }
    }
    pub fn expr(&mut self) -> R<Expr> {
        self.bin(0)
    }
    fn unary(&mut self) -> R<Expr> {
        let pos = self.pos();
        for o in ["-", "!"] {
            if self.op(o) {
                // Минус перед числом — часть самого числа.
                if o == "-" {
                    match self.tok().clone() {
                        Tok::Int(v) => {
                            self.t[self.i].0 = Tok::Int(v.wrapping_neg());
                            return self.cast();
                        }
                        Tok::Float(v) => {
                            self.t[self.i].0 = Tok::Float(-v);
                            return self.cast();
                        }
                        _ => {}
                    }
                }
                let e = self.cast()?;
                return Ok(Expr { pos, kind: Ek::Un(o, Box::new(e)) });
            }
        }
        self.cast()
    }
    fn cast(&mut self) -> R<Expr> {
        let mut e = self.dot()?;
        while self.is("as") {
            let pos = self.pos();
            self.next();
            let t = self.ty()?;
            e = Expr { pos, kind: Ek::Cast(Box::new(e), t) };
        }
        Ok(e)
    }
    fn dot(&mut self) -> R<Expr> {
        let mut e = self.atom()?;
        loop {
            let pos = self.pos();
            if self.op("[") {
                let i = self.expr()?;
                self.need("]")?;
                e = Expr { pos, kind: Ek::Index(Box::new(e), Box::new(i)) };
            } else if self.op(".") {
                let pos = self.pos();
                let n = match self.tok().clone() {
                    Tok::Id(s) => {
                        self.next();
                        s
                    }
                    _ => self.ident(t!("имя функции или свойства"))?,
                };
                e = if self.op("(") { Expr { pos, kind: Ek::Call(Some(Box::new(e)), n, self.args()?) } } else { Expr { pos, kind: Ek::Dot(Box::new(e), n) } };
            } else {
                return Ok(e);
            }
        }
    }
    fn args(&mut self) -> R<Vec<(Option<String>, Expr)>> {
        let mut v = vec![];
        while !self.op(")") {
            if !v.is_empty() {
                self.need(",")?;
            }
            let named = matches!(self.tok(), Tok::Id(_)) && matches!(self.t.get(self.i + 1), Some((Tok::Op("="), _)));
            let n = if named {
                let n = self.ident(t!("имя параметра"))?;
                self.next();
                Some(n)
            } else {
                None
            };
            v.push((n, self.expr()?));
        }
        Ok(v)
    }
    fn atom(&mut self) -> R<Expr> {
        let pos = self.pos();
        let kind = match self.tok().clone() {
            Tok::Op("(") => {
                self.next();
                let e = self.expr()?;
                self.need(")")?;
                return Ok(e);
            }
            Tok::Int(v) => Ek::Lit(Lit::Int(v)),
            Tok::Float(v) => Ek::Lit(Lit::Float(v)),
            Tok::Str(s) => Ek::Lit(Lit::Str(s)),
            Tok::Id(s) => match s.to_lowercase().as_str() {
                "true" => Ek::Lit(Lit::Bool(true)),
                "false" => Ek::Lit(Lit::Bool(false)),
                "none" => Ek::Lit(Lit::None),
                "new" => {
                    self.next();
                    let TyName { name, .. } = {
                        let Tok::Id(n) = self.next() else { return self.fail(t!("после new нужен тип элементов")) };
                        TyName { name: n, array: false }
                    };
                    self.need("[")?;
                    let Tok::Int(n) = self.tok().clone() else { return self.fail(t!("размер массива должен быть числом от 1 до 128")) };
                    self.next();
                    self.need("]")?;
                    return Ok(Expr { pos, kind: Ek::New(name, n) });
                }
                l if RESERVED.contains(&l) && l != "self" && l != "parent" => {
                    return self.fail(tf!("здесь нужно выражение, а не «{s}»"));
                }
                _ => {
                    self.next();
                    if self.op("(") {
                        let a = self.args()?;
                        return Ok(Expr { pos, kind: Ek::Call(None, s, a) });
                    }
                    return Ok(Expr { pos, kind: Ek::Id(s) });
                }
            },
            _ => {
                let s = self.show();
                return self.fail(tf!("здесь нужно выражение, а не {s}"));
            }
        };
        self.next();
        Ok(Expr { pos, kind })
    }
}

/// Разобрать исходник. Скрипт возвращается и при ошибках, если найден хотя бы заголовок.
pub fn parse(src: &str) -> (Option<Script>, Vec<Diag>) {
    let (t, mut err) = lex(src);
    let mut p = P { t, i: 0, err: vec![] };
    let s = p.script().ok();
    err.append(&mut p.err);
    err.sort_by_key(|d| (d.line, d.col));
    err.dedup_by_key(|d| d.line);
    (s, err)
}
