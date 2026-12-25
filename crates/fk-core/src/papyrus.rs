//! Компилятор Papyrus: проверка типов и генерация .pex.
//!
//! Объявления чужих скриптов берутся из исходников (.psc), а если их нет — из скомпилированных
//! файлов: там есть всё, кроме значений параметров по умолчанию.
use crate::papyrus_ast::*;
use crate::pex::Library;
use crate::pexfile::{self, op, DebugFn, Func, Instr, Object, Pex, Property, Var, V};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "papyrus_assist.rs"]
pub mod assist;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum T {
    None,
    Int,
    Float,
    Bool,
    Str,
    /// Имя скрипта в нижнем регистре.
    Obj(Arc<str>),
    Arr(Box<T>),
}
impl T {
    fn parse(n: &str, array: bool) -> T {
        let t = match n.to_lowercase().as_str() {
            "int" => T::Int,
            "float" => T::Float,
            "bool" => T::Bool,
            "string" => T::Str,
            "none" | "" => T::None,
            l => T::Obj(l.into()),
        };
        if array { T::Arr(Box::new(t)) } else { t }
    }
    fn from_pex(s: &str) -> T {
        match s.strip_suffix("[]") {
            Some(e) => T::parse(e, true),
            None => T::parse(s, false),
        }
    }
    fn of(t: &TyName) -> T {
        T::parse(&t.name, t.array)
    }
}
impl std::fmt::Display for T {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            T::None => f.write_str("None"),
            T::Int => f.write_str("Int"),
            T::Float => f.write_str("Float"),
            T::Bool => f.write_str("Bool"),
            T::Str => f.write_str("String"),
            T::Obj(n) => f.write_str(n),
            T::Arr(e) => write!(f, "{e}[]"),
        }
    }
}

#[derive(Clone, Debug)]
enum Def {
    Required,
    Lit(Lit),
    /// Скрипт известен только по .pex: есть ли значение по умолчанию, неизвестно.
    Unknown,
}
#[derive(Clone, Debug)]
struct Sig {
    name: String,
    ret: T,
    params: Vec<(String, T, Def)>,
    global: bool,
    /// Событие; по .pex его видно только по имени.
    event: bool,
}
#[derive(Clone, Debug)]
struct PropInfo {
    name: String,
    ty: T,
    read: bool,
    write: bool,
    /// Имя переменной автоматического свойства.
    auto: Option<String>,
}
#[derive(Debug, Default)]
struct Info {
    name: String,
    parent: Option<String>,
    props: FxHashMap<String, PropInfo>,
    funcs: FxHashMap<String, Arc<Sig>>,
}

fn sig_of(f: &FnDef) -> Sig {
    Sig {
        name: f.name.clone(),
        ret: f.ret.as_ref().map_or(T::None, T::of),
        params: f.params.iter().map(|p| (p.name.clone(), T::of(&p.ty), p.default.clone().map_or(Def::Required, Def::Lit))).collect(),
        global: f.global,
        event: f.event,
    }
}
fn info_of(s: &Script) -> Info {
    let mut i = Info { name: s.name.clone(), parent: s.parent.as_ref().map(|p| p.0.clone()), ..Default::default() };
    for p in &s.props {
        let full = p.kind == PropKind::Full;
        i.props.insert(
            p.name.to_lowercase(),
            PropInfo {
                name: p.name.clone(),
                ty: T::of(&p.ty),
                read: !full || p.get.is_some(),
                write: p.kind == PropKind::Auto || p.set.is_some(),
                auto: (p.kind == PropKind::Auto).then(|| format!("::{}_var", p.name)),
            },
        );
    }
    for f in s.states.iter().flat_map(|s| &s.2) {
        i.funcs.entry(f.name.to_lowercase()).or_insert_with(|| Arc::new(sig_of(f)));
    }
    i
}
fn info_of_pex(o: &Object) -> Info {
    let mut i = Info { name: o.name.clone(), parent: (!o.parent.is_empty()).then(|| o.parent.clone()), ..Default::default() };
    for p in &o.props {
        i.props.insert(p.name.to_lowercase(), PropInfo { name: p.name.clone(), ty: T::from_pex(&p.ty), read: p.flags & 1 != 0, write: p.flags & 2 != 0, auto: None });
    }
    for (n, f) in o.states.iter().flat_map(|s| &s.1) {
        let s = Sig {
            name: n.clone(),
            ret: T::from_pex(&f.ret),
            params: f.params.iter().map(|(n, t)| (n.clone(), T::from_pex(t), Def::Unknown)).collect(),
            global: f.flags & 1 != 0,
            event: n.starts_with("On") && f.flags & 1 == 0,
        };
        i.funcs.entry(n.to_lowercase()).or_insert_with(|| Arc::new(s));
    }
    i
}

/// Где искать скрипты: открытые в редакторе тексты, папки исходников, архив исходников CK, скомпилированные файлы.
pub struct Env {
    open: FxHashMap<String, String>,
    files: FxHashMap<String, PathBuf>,
    /// `Scripts.zip` из Creation Kit: многие его так и не распаковывают.
    zip: Option<RefCell<zip::ZipArchive<std::fs::File>>>,
    zipped: FxHashMap<String, usize>,
    /// Имя скрипта так, как оно пишется: ключ — в нижнем регистре.
    cased: FxHashMap<String, String>,
    lib: Option<Arc<Library>>,
    cache: RefCell<FxHashMap<String, Option<Arc<Info>>>>,
    /// Пользовательские флаги (Hidden, Conditional) и их номера.
    pub flags: Vec<(String, u8)>,
    /// Повторять и огрехи компилятора CK. В `Дай().Число += 1` он вызывает `Дай()` дважды: при чтении и при записи.
    /// Нужно только для сверки с ним; обычно объект вычисляется один раз.
    pub ck_exact: bool,
}
impl Env {
    /// Папки перечисляются по убыванию важности.
    pub fn new(dirs: &[PathBuf], lib: Option<Arc<Library>>) -> Env {
        let mut files = FxHashMap::default();
        let mut cased: FxHashMap<String, String> = FxHashMap::default();
        for d in dirs {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if let Some(s) = n.strip_suffix(".psc") {
                    cased.entry(s.to_string()).or_insert_with(|| e.path().file_stem().unwrap_or_default().to_string_lossy().into_owned());
                    files.entry(s.to_string()).or_insert_with(|| e.path());
                }
            }
        }
        Env { open: FxHashMap::default(), files, zip: None, zipped: FxHashMap::default(), cased, lib, cache: RefCell::default(), flags: vec![("hidden".into(), 0), ("conditional".into(), 1)], ck_exact: false }
    }
    /// Всё, что относится к папке Data.
    pub fn of_data(data: &Path, lib: Option<Arc<Library>>) -> Env {
        let mut e = Env::new(&crate::env::source_dirs(data), lib);
        if let Some(z) = std::fs::File::open(crate::env::subdir(data, "Scripts.zip")).ok().and_then(|f| zip::ZipArchive::new(f).ok()) {
            for n in z.file_names() {
                let l = n.rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
                if let Some(s) = l.strip_suffix(".psc") {
                    e.zipped.extend(z.index_for_name(n).map(|i| (s.to_string(), i)));
                    let own = n.rsplit(['/', '\\']).next().unwrap_or("");
                    e.cased.entry(s.to_string()).or_insert_with(|| own[..s.len().min(own.len())].to_string());
                }
            }
            e.zip = Some(RefCell::new(z));
        }
        e
    }
    pub fn source(&self, name: &str) -> Option<&Path> {
        self.files.get(&name.to_lowercase()).map(|p| p.as_path())
    }
    /// Исходник с диска или из архива CK.
    pub fn text(&self, name: &str) -> Option<String> {
        let l = name.to_lowercase();
        if let Some(p) = self.files.get(&l) {
            return std::fs::read(p).ok().map(|b| decode_source(&b));
        }
        let mut z = self.zip.as_ref()?.borrow_mut();
        let mut b = vec![];
        std::io::Read::read_to_end(&mut z.by_index(*self.zipped.get(&l)?).ok()?, &mut b).ok()?;
        Some(decode_source(&b))
    }
    pub fn names(&self) -> Vec<String> {
        self.files.keys().chain(self.zipped.keys().filter(|k| !self.files.contains_key(*k))).map(|k| self.proper(k)).collect()
    }
    /// Имя скрипта, как его пишут; сам скрипт при этом не читается.
    fn proper(&self, name: &str) -> String {
        let l = name.to_lowercase();
        self.cased.get(&l).cloned().or_else(|| self.cache.borrow().get(&l).and_then(|i| i.as_ref().map(|i| i.name.clone()))).or_else(|| self.lib.as_ref()?.cased(&l)).unwrap_or_else(|| name.to_string())
    }
    /// Все известные скрипты: с диска, из архива CK, открытые и собранные без исходника.
    fn every(&self) -> Vec<String> {
        let mut v = self.names();
        let mut seen: FxHashSet<String> = v.iter().map(|n| n.to_lowercase()).collect();
        for k in self.open.keys().filter(|k| seen.insert((*k).clone())) {
            v.push(self.info(k).map_or_else(|| k.clone(), |i| i.name.clone()));
        }
        v.extend(self.lib.iter().flat_map(|l| l.names()).filter(|n| !seen.contains(&n.to_lowercase())));
        v
    }
    /// Текст, который сейчас правят: другие скрипты видят его, а не файл на диске.
    pub fn set_open(&mut self, name: &str, text: &str) {
        let l = name.to_lowercase();
        self.cache.borrow_mut().remove(&l);
        self.open.insert(l, text.to_string());
    }
    pub fn sources(&self) -> usize {
        self.files.len() + self.zipped.len()
    }
    fn info(&self, name: &str) -> Option<Arc<Info>> {
        let l = name.to_lowercase();
        if let Some(i) = self.cache.borrow().get(&l) {
            return i.clone();
        }
        let src = self.open.get(&l).cloned().or_else(|| self.text(&l));
        let i = src
            .and_then(|s| parse(&s).0)
            .map(|s| info_of(&s))
            .or_else(|| self.lib.as_ref()?.object(&l).map(|o| info_of_pex(&o)))
            .map(Arc::new);
        self.cache.borrow_mut().insert(l, i.clone());
        i
    }
    /// Скрипт и его предки.
    fn chain(&self, name: &str) -> Vec<Arc<Info>> {
        let mut v: Vec<Arc<Info>> = vec![];
        let mut cur = Some(name.to_string());
        while let Some(i) = cur.and_then(|n| self.info(&n)) {
            if v.iter().any(|x| x.name.eq_ignore_ascii_case(&i.name)) || v.len() > 64 {
                break;
            }
            cur = i.parent.clone();
            v.push(i);
        }
        v
    }
    fn is_a(&self, a: &str, b: &str) -> bool {
        a.eq_ignore_ascii_case(b) || self.chain(a).iter().any(|i| i.name.eq_ignore_ascii_case(b) || i.parent.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(b)))
    }
}

pub fn decode_source(b: &[u8]) -> String {
    crate::strings::decode(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b))
}

pub struct Output {
    pub name: String,
    pub pex: Option<Pex>,
    pub diags: Vec<Diag>,
}

/// Скомпилировать исходник. `file` — имя для отладочных сведений.
pub fn compile(src: &str, file: &str, env: &Env) -> Output {
    let (s, mut diags) = parse(src);
    let Some(s) = s else { return Output { name: String::new(), pex: None, diags } };
    if diags.iter().all(|d| d.warn) {
        let stem = Path::new(file).file_stem().unwrap_or_default().to_string_lossy().to_string();
        if !file.is_empty() && !stem.eq_ignore_ascii_case(&s.name) {
            diags.push(Diag { line: s.pos.0, col: s.pos.1, msg: tf!("имя скрипта «{}» не совпадает с именем файла «{stem}» — игра его не найдёт", s.name), warn: false });
        }
        let info = Arc::new(info_of(&s));
        env.cache.borrow_mut().insert(s.name.to_lowercase(), Some(info.clone()));
        let mut c = Compiler { env, s: &s, chain: env.chain(&s.name), diags, temp: 0, vars: FxHashMap::default(), debug: vec![], pos: s.pos };
        let object = c.script();
        c.diags.sort_by_key(|d| (d.line, d.col));
        let (diags, debug) = (c.diags, c.debug);
        let ok = diags.iter().all(|d| d.warn);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let pex = Pex { time: now, source: file.to_string(), user: String::new(), machine: String::new(), debug: Some((now, debug)), user_flags: env.flags.clone(), object };
        return Output { name: s.name.clone(), pex: ok.then_some(pex), diags };
    }
    Output { name: s.name, pex: None, diags }
}

struct Compiler<'e, 's> {
    env: &'e Env,
    s: &'s Script,
    chain: Vec<Arc<Info>>,
    diags: Vec<Diag>,
    temp: usize,
    vars: FxHashMap<String, (String, T)>,
    debug: Vec<DebugFn>,
    pos: Pos,
}

/// Значение выражения: операнд и его тип. Временную переменную после использования возвращают.
#[derive(Clone, Debug)]
struct Val {
    v: V,
    t: T,
}
struct Fail;
type R<X> = Result<X, Fail>;

/// Переменные одного блока. Как и в CK, переменная видна во всём блоке, даже выше своего объявления.
#[derive(Default)]
struct Scope {
    vars: FxHashMap<String, (String, T)>,
    /// Объявления, до которых сборка ещё не дошла.
    later: FxHashMap<String, (String, TyName, Pos)>,
    /// Использованы раньше объявления.
    early: FxHashSet<String>,
}

struct F {
    code: Vec<Instr>,
    lines: Vec<u16>,
    line: u32,
    locals: Vec<(String, T)>,
    free: Vec<(String, T)>,
    scopes: Vec<Scope>,
    names: FxHashSet<String>,
    ret: T,
    global: bool,
}
impl F {
    fn emit(&mut self, o: &str, args: Vec<V>) -> usize {
        self.emit_call(o, args, vec![])
    }
    fn emit_call(&mut self, o: &str, args: Vec<V>, extra: Vec<V>) -> usize {
        self.code.push(Instr { op: op(o), args, extra });
        self.lines.push(self.line as u16);
        self.code.len() - 1
    }
    /// Направить переход `at` на следующую команду.
    fn patch(&mut self, at: usize) {
        let d = V::Int((self.code.len() - at) as i32);
        *self.code[at].args.last_mut().unwrap() = d;
    }
    fn release(&mut self, v: &Val) {
        if let V::Id(n) = &v.v {
            if n.starts_with("::temp") && !self.free.iter().any(|f| f.0 == *n) {
                self.free.push((n.clone(), v.t.clone()));
            }
        }
    }
}

fn lit_val(l: &Lit) -> Val {
    match l {
        Lit::None => Val { v: V::None, t: T::None },
        Lit::Bool(b) => Val { v: V::Bool(*b), t: T::Bool },
        Lit::Int(i) => Val { v: V::Int(*i), t: T::Int },
        Lit::Float(f) => Val { v: V::Float(*f), t: T::Float },
        Lit::Str(s) => Val { v: V::Str(s.clone()), t: T::Str },
    }
}

impl Compiler<'_, '_> {
    fn err<X>(&mut self, pos: Pos, m: impl Into<String>) -> R<X> {
        self.diags.push(Diag { line: pos.0, col: pos.1, msg: m.into(), warn: false });
        Err(Fail)
    }
    fn warn(&mut self, pos: Pos, m: impl Into<String>) {
        self.diags.push(Diag { line: pos.0, col: pos.1, msg: m.into(), warn: true });
    }
    fn uflags(&mut self, f: &[(String, Pos)]) -> u32 {
        let mut r = 0;
        for (n, p) in f {
            match self.env.flags.iter().find(|x| x.0.eq_ignore_ascii_case(n)) {
                Some((_, b)) => r |= 1 << b,
                None => {
                    let _ = self.err::<()>(*p, tf!("неизвестный флаг «{n}»"));
                }
            }
        }
        r
    }
    fn check_ty(&mut self, t: &TyName, pos: Pos) -> T {
        let r = T::of(t);
        let e = if let T::Arr(e) = &r { e } else { &r };
        if let T::Obj(n) = e {
            if self.env.info(n).is_none() {
                let _ = self.err::<()>(pos, tf!("неизвестный тип «{}»: нет ни {}.psc, ни {}.pex", t.name, t.name, t.name));
            }
        }
        r
    }
    /// Готовое значение, приведённое к типу переменной.
    fn literal(&mut self, l: &Option<Lit>, t: &T, pos: Pos) -> V {
        let Some(l) = l else { return V::None };
        match (l, t) {
            (Lit::Int(i), T::Float) => V::Float(*i as f32),
            (Lit::None, T::Obj(_) | T::Arr(_)) => V::None,
            (l, t) if lit_val(l).t == *t => lit_val(l).v,
            _ => {
                let _ = self.err::<()>(pos, tf!("значение по умолчанию не подходит типу {t}"));
                V::None
            }
        }
    }

    fn script(&mut self) -> Object {
        let s = self.s;
        let mut o = Object { name: s.name.clone(), doc: s.doc.clone(), uflags: self.uflags(&s.flags), ..Default::default() };
        if let Some((p, pos)) = &s.parent {
            o.parent = p.clone();
            if self.env.info(p).is_none() {
                let _ = self.err::<()>(*pos, tf!("не найден родительский скрипт «{p}» (нужен {p}.psc или {p}.pex)"));
            }
        }
        for (n, p) in &s.imports {
            if self.env.info(n).is_none() {
                let _ = self.err::<()>(*p, tf!("не найден импортируемый скрипт «{n}»"));
            }
        }
        let mut seen: FxHashSet<String> = FxHashSet::default();
        for v in &s.vars {
            let t = self.check_ty(&v.ty, v.pos);
            if !seen.insert(v.name.to_lowercase()) {
                let _ = self.err::<()>(v.pos, tf!("переменная «{}» объявлена дважды", v.name));
            }
            self.hidden_by_property(&v.name, t!("переменная"), v.pos);
            let init = self.literal(&v.init, &t, v.pos);
            let uflags = self.uflags(&v.flags);
            self.vars.insert(v.name.to_lowercase(), (v.name.clone(), t.clone()));
            o.vars.push(Var { name: v.name.clone(), ty: t.to_string(), uflags, init });
        }
        for p in &s.props {
            let t = self.check_ty(&p.ty, p.pos);
            if !seen.insert(p.name.to_lowercase()) {
                let _ = self.err::<()>(p.pos, tf!("имя «{}» уже занято", p.name));
            }
            if self.chain.iter().skip(1).any(|i| i.props.contains_key(&p.name.to_lowercase())) {
                let _ = self.err::<()>(p.pos, tf!("свойство «{}» уже есть у родительского скрипта", p.name));
            }
            let init = self.literal(&p.init, &t, p.pos);
            let uf = self.uflags(&p.flags);
            let mut q = Property { name: p.name.clone(), ty: t.to_string(), doc: p.doc.clone(), uflags: uf, ..Default::default() };
            match p.kind {
                PropKind::Auto => {
                    let v = format!("::{}_var", p.name);
                    q.flags = 7;
                    q.auto_var = Some(v.clone());
                    // Conditional относится к переменной: по ней условия и читают значение.
                    let cond = self.env.flags.iter().find(|f| f.0 == "conditional").map_or(0, |f| 1 << f.1);
                    q.uflags = uf & !cond;
                    o.vars.push(Var { name: v, ty: t.to_string(), uflags: uf & cond, init });
                }
                PropKind::ReadOnly => {
                    if p.init.is_none() {
                        let _ = self.err::<()>(p.pos, t!("у AutoReadOnly должно быть значение").to_string());
                    }
                    q.flags = 1;
                    q.get = Some(Func { ret: t.to_string(), code: vec![Instr { op: op("return"), args: vec![init], extra: vec![] }], ..Default::default() });
                    self.debug.push(DebugFn { object: s.name.clone(), state: String::new(), name: p.name.clone(), kind: 1, lines: vec![p.pos.0 as u16] });
                }
                PropKind::Full => {
                    if p.get.is_none() && p.set.is_none() {
                        let _ = self.err::<()>(p.pos, t!("у свойства нет ни Get, ни Set").to_string());
                    }
                    if let Some(f) = &p.get {
                        if f.ret.as_ref().map(T::of) != Some(t.clone()) || !f.params.is_empty() {
                            let _ = self.err::<()>(f.pos, tf!("Get должна возвращать {t} и не иметь параметров"));
                        }
                        q.flags |= 1;
                        q.get = Some(self.function(f, "", Some((&p.name, 1))));
                    }
                    if let Some(f) = &p.set {
                        if f.ret.is_some() || f.params.len() != 1 || T::of(&f.params[0].ty) != t {
                            let _ = self.err::<()>(f.pos, tf!("Set должна принимать один параметр типа {t} и ничего не возвращать"));
                        }
                        q.flags |= 2;
                        q.set = Some(self.function(f, "", Some((&p.name, 2))));
                    }
                }
            }
            o.props.push(q);
        }
        let mut states: FxHashSet<String> = FxHashSet::default();
        for (n, auto, fs) in &s.states {
            let again = !states.insert(n.to_lowercase());
            if again {
                // CK объединяет такие блоки; в скриптах игры это встречается.
                self.warn(fs.first().map_or(s.pos, |f| f.pos), tf!("состояние «{n}» объявлено несколько раз — блоки объединены"));
            }
            if *auto {
                if !o.auto_state.is_empty() {
                    let _ = self.err::<()>(s.pos, t!("auto может быть только у одного состояния").to_string());
                }
                o.auto_state = n.clone();
            }
            let mut out: Vec<(String, Func)> = vec![];
            let at = o.states.iter().position(|x| x.0.eq_ignore_ascii_case(n));
            if let Some(i) = at {
                out = std::mem::take(&mut o.states[i].1);
            }
            for f in fs {
                if out.iter().any(|x| x.0.eq_ignore_ascii_case(&f.name)) {
                    let _ = self.err::<()>(f.pos, tf!("функция «{}» объявлена дважды", f.name));
                }
                self.check_override(f, n);
                out.push((f.name.clone(), self.function(f, n, None)));
            }
            if n.is_empty() {
                // Каждому скрипту компилятор добавляет переключение состояний, а скрипту без родителя —
                // ещё и пустые события: иначе GotoState у всех наследников вызвал бы несуществующую функцию.
                let root = s.parent.is_none();
                for (n, doc, ret, params, code) in [
                    ("onBeginState", "Event received when this state is switched to", "None", vec![], vec![]),
                    ("onEndState", "Event received when this state is switched away from", "None", vec![], vec![]),
                    ("GetState", "Function that returns the current state", "String", vec![], vec![Instr { op: op("return"), args: vec![V::Id("::State".into())], extra: vec![] }]),
                    (
                        "GotoState",
                        "Function that switches this object to the specified state",
                        "None",
                        vec![("newState".to_string(), "String".to_string())],
                        vec![
                            Instr { op: op("callmethod"), args: vec![V::Id("onEndState".into()), V::Id("self".into()), V::Id("::NoneVar".into())], extra: vec![] },
                            Instr { op: op("assign"), args: vec![V::Id("::State".into()), V::Id("newState".into())], extra: vec![] },
                            Instr { op: op("callmethod"), args: vec![V::Id("onBeginState".into()), V::Id("self".into()), V::Id("::NoneVar".into())], extra: vec![] },
                        ],
                    ),
                ] {
                    if !out.iter().any(|x| x.0.eq_ignore_ascii_case(n)) && (root || !n.starts_with("on")) {
                        let locals = if n == "GotoState" { vec![("::NoneVar".to_string(), "None".to_string())] } else { vec![] };
                        out.push((n.into(), Func { ret: ret.into(), doc: doc.into(), params, locals, code, ..Default::default() }));
                    }
                }
            }
            match at {
                Some(i) => o.states[i].1 = out,
                None => o.states.push((n.clone(), out)),
            }
        }
        o
    }

    /// Переопределение обязано совпадать по параметрам и результату.
    fn check_override(&mut self, f: &FnDef, state: &str) {
        let key = f.name.to_lowercase();
        let base = if state.is_empty() { None } else { self.s.states[0].2.iter().find(|x| x.name.to_lowercase() == key).map(|x| Arc::new(sig_of(x))) };
        let up = base.or_else(|| self.chain.iter().skip(1).find_map(|i| i.funcs.get(&key).cloned()));
        let me = sig_of(f);
        match up {
            Some(b) if b.global != me.global => {}
            Some(b) => {
                let same = b.ret == me.ret && b.params.len() == me.params.len() && b.params.iter().zip(&me.params).all(|(a, b)| a.1 == b.1);
                if !same {
                    let p: Vec<String> = b.params.iter().map(|p| format!("{} {}", p.1, p.0)).collect();
                    let r = if b.ret == T::None { String::new() } else { format!("{} ", b.ret) };
                    let _ = self.err::<()>(f.pos, tf!("«{}» не совпадает с исходным объявлением: {r}{}({})", f.name, b.name, p.join(", ")));
                }
            }
            None if !state.is_empty() && !matches!(key.as_str(), "onbeginstate" | "onendstate") => {
                let _ = self.err::<()>(f.pos, tf!("функция «{}» есть только в состоянии {state}: объявите её и вне состояний", f.name));
            }
            None => {}
        }
    }

    fn function(&mut self, d: &FnDef, state: &str, prop: Option<(&str, u8)>) -> Func {
        let ret = d.ret.as_ref().map_or(T::None, |t| self.check_ty(t, d.pos));
        let mut f = F { code: vec![], lines: vec![], line: d.pos.0, locals: vec![], free: vec![], scopes: vec![Scope::default()], names: FxHashSet::default(), ret: ret.clone(), global: d.global };
        let mut params = vec![];
        for p in &d.params {
            let t = self.check_ty(&p.ty, d.pos);
            if let Some(l) = &p.default {
                self.literal(&Some(l.clone()), &t, d.pos);
            }
            f.names.insert(p.name.to_lowercase());
            if f.scopes[0].vars.insert(p.name.to_lowercase(), (p.name.clone(), t.clone())).is_some() {
                let _ = self.err::<()>(d.pos, tf!("параметр «{}» повторяется", p.name));
            }
            if self.vars.contains_key(&p.name.to_lowercase()) {
                let _ = self.err::<()>(d.pos, tf!("параметр «{}» назван как переменная скрипта", p.name));
            }
            if !d.global && !d.native {
                self.hidden_by_property(&p.name, t!("параметр"), d.pos);
            }
            params.push((p.name.clone(), t.to_string()));
        }
        self.block(&mut f, &d.body);
        if ret != T::None && !d.native && !returns(&d.body) {
            self.diags.push(Diag { line: d.pos.0, col: d.pos.1, msg: tf!("«{}» не во всех случаях возвращает значение", d.name), warn: true });
        }
        let uflags = self.uflags(&d.flags);
        if !d.native {
            let (name, kind) = prop.map_or((d.name.clone(), 0), |p| (p.0.to_string(), p.1));
            self.debug.push(DebugFn { object: self.s.name.clone(), state: state.into(), name, kind, lines: f.lines });
        }
        Func {
            ret: ret.to_string(),
            doc: d.doc.clone(),
            uflags,
            flags: d.global as u8 | (d.native as u8) << 1,
            params,
            locals: f.locals.into_iter().map(|(n, t)| (n, t.to_string())).collect(),
            code: f.code,
        }
    }

    /// CK молча берёт свойство вместо одноимённой переменной. На этом держатся и скрипты игры
    /// (урон ловушек считает функция с «локальной» переменной `damage`), поэтому правило то же, но с предупреждением.
    fn hidden_by_property(&mut self, n: &str, what: &str, pos: Pos) {
        if let Some(i) = self.chain.iter().find(|i| i.props.contains_key(&n.to_lowercase())) {
            let m = tf!("{what} «{n}» совпадает со свойством скрипта {}: здесь и в Creation Kit это имя означает свойство. Выберите другое имя", i.name);
            self.warn(pos, m);
        }
    }

    /// Занять имя под переменную и записать её в блок `at`.
    fn declare(&mut self, f: &mut F, at: usize, n: &str, ty: T) -> String {
        // В разных ветвях имя может повторяться, но в файле переменные общие.
        let mut name = n.to_string();
        let mut i = 0;
        while !f.names.insert(name.to_lowercase()) {
            name = format!("::mangled_{n}_{i}");
            i += 1;
        }
        f.locals.push((name.clone(), ty.clone()));
        f.scopes[at].vars.insert(n.to_lowercase(), (name.clone(), ty));
        name
    }

    /// Локальная переменная или параметр.
    fn local(&mut self, f: &mut F, l: &str) -> Option<(String, T)> {
        for i in (0..f.scopes.len()).rev() {
            if let Some(x) = f.scopes[i].vars.get(l) {
                return Some(x.clone());
            }
            if let Some((n, t, pos)) = f.scopes[i].later.remove(l) {
                let ty = self.check_ty(&t, pos);
                f.scopes[i].early.insert(l.into());
                return Some((self.declare(f, i, &n, ty.clone()), ty));
            }
        }
        None
    }

    fn block(&mut self, f: &mut F, b: &[Stmt]) {
        let mut sc = Scope::default();
        for s in b {
            if let Sk::Decl(t, n, _) = &s.kind {
                sc.later.entry(n.to_lowercase()).or_insert((n.clone(), t.clone(), s.pos));
            }
        }
        f.scopes.push(sc);
        for s in b {
            f.line = s.line;
            // Ошибка в одном операторе не мешает проверить остальные.
            let _ = self.stmt(f, s);
        }
        f.scopes.pop();
    }

    fn stmt(&mut self, f: &mut F, s: &Stmt) -> R<()> {
        self.pos = s.pos;
        match &s.kind {
            Sk::Decl(t, n, e) => {
                let ty = self.check_ty(t, s.pos);
                let l = n.to_lowercase();
                let top = f.scopes.len() - 1;
                let early = f.scopes[top].early.remove(&l);
                if early {
                    self.warn(s.pos, tf!("переменная «{n}» используется выше своего объявления: там она ещё пуста"));
                } else {
                    // Внешняя переменная, объявленная ниже, имени не занимает.
                    let taken = f.scopes[top].vars.contains_key(&l) || f.scopes[..top].iter().any(|x| x.vars.contains_key(&l) && !x.early.contains(&l));
                    if taken {
                        return self.err(s.pos, tf!("переменная «{n}» уже объявлена"));
                    }
                }
                if self.vars.contains_key(&l) || self.chain[0].props.contains_key(&l) {
                    return self.err(s.pos, tf!("имя «{n}» уже занято переменной или свойством скрипта"));
                }
                if !f.global {
                    self.hidden_by_property(n, t!("переменная"), s.pos);
                }
                // Объявление без значения кода не создаёт — как и в CK: переменная уже пуста,
                // а внутри цикла сохраняет прежнее значение.
                let v = match e {
                    Some(e) => {
                        let v = self.expr(f, e)?;
                        Some(self.coerce(f, v, &ty, e.pos)?)
                    }
                    None => None,
                };
                let name = match f.scopes[top].vars.get(&l) {
                    Some(x) => x.0.clone(),
                    None => {
                        f.scopes[top].later.remove(&l);
                        self.declare(f, top, n, ty)
                    }
                };
                if let Some(v) = v {
                    f.emit("assign", vec![V::Id(name), v.v.clone()]);
                    f.release(&v);
                }
            }
            Sk::Return(e) => match e {
                None if f.ret == T::None => {
                    f.emit("return", vec![V::None]);
                }
                None => return self.err(s.pos, tf!("нужно вернуть значение типа {}", f.ret)),
                Some(e) => {
                    let v = self.expr(f, e)?;
                    if f.ret == T::None {
                        if !matches!(v.v, V::None) {
                            return self.err(e.pos, t!("функция ничего не возвращает: уберите значение или укажите тип перед Function"));
                        }
                        f.emit("return", vec![V::None]);
                        return Ok(());
                    }
                    let t = f.ret.clone();
                    let v = self.coerce(f, v, &t, e.pos)?;
                    f.emit("return", vec![v.v.clone()]);
                    f.release(&v);
                }
            },
            Sk::Expr(e) => {
                let v = self.expr(f, e)?;
                f.release(&v);
            }
            Sk::If(arms, other) => {
                let mut exits = vec![];
                for (c, b) in arms {
                    f.line = c.pos.0;
                    let cond = self.cond(f, c);
                    let j = cond.ok().map(|v| {
                        let j = f.emit("jmpf", vec![v.v.clone(), V::Int(0)]);
                        f.release(&v);
                        j
                    });
                    self.block(f, b);
                    exits.push(f.emit("jmp", vec![V::Int(0)]));
                    if let Some(j) = j {
                        f.patch(j);
                    }
                }
                if let Some(b) = other {
                    self.block(f, b);
                }
                for e in exits {
                    f.patch(e);
                }
            }
            Sk::While(c, b) => {
                let top = f.code.len();
                let v = self.cond(f, c)?;
                let j = f.emit("jmpf", vec![v.v.clone(), V::Int(0)]);
                f.release(&v);
                self.block(f, b);
                let back = top as i32 - f.code.len() as i32;
                f.emit("jmp", vec![V::Int(back)]);
                f.patch(j);
            }
            Sk::Assign(l, o, r) => self.assign(f, l, o, r)?,
        }
        Ok(())
    }

    /// Выполнить разбор, не оставив следов в коде функции: узнать тип или место до настоящей сборки.
    fn dry<X>(&mut self, f: &mut F, g: impl FnOnce(&mut Self, &mut F) -> R<X>) -> Option<X> {
        let (code, lines, locals, free, temp) = (f.code.len(), f.lines.len(), f.locals.len(), f.free.clone(), self.temp);
        let diags = self.diags.len();
        let x = g(self, f).ok();
        f.code.truncate(code);
        f.lines.truncate(lines);
        // Переменные, объявленные ниже по тексту, остаются: место в функции им уже отведено.
        let kept: Vec<_> = f.locals.drain(locals..).filter(|x| f.names.contains(&x.0.to_lowercase())).collect();
        f.locals.extend(kept);
        f.free = free;
        self.temp = temp;
        if x.is_some() {
            // Предупреждения повторятся при настоящей сборке.
            self.diags.truncate(diags);
        }
        x
    }

    /// Условие: машина Papyrus сама понимает любой тип, приводить к Bool не нужно.
    fn cond(&mut self, f: &mut F, c: &Expr) -> R<Val> {
        let v = self.expr(f, c)?;
        if v.t == T::None {
            return self.err(c.pos, t!("условие ничего не возвращает"));
        }
        Ok(v)
    }

    fn assign(&mut self, f: &mut F, l: &Expr, o: &str, r: &Expr) -> R<()> {
        let bin: Option<&'static str> = match o {
            "+=" => Some("+"),
            "-=" => Some("-"),
            "*=" => Some("*"),
            "/=" => Some("/"),
            "%=" => Some("%"),
            _ => None,
        };
        match &l.kind {
            Ek::Index(a, i) => {
                let elem = |c: &mut Self, f: &mut F| -> R<(Val, Val, T)> {
                    let arr = c.expr(f, a)?;
                    let T::Arr(el) = arr.t.clone() else { return c.err(l.pos, tf!("[] применимо только к массиву, а здесь {}", arr.t)) };
                    let ix = c.expr(f, i)?;
                    let ix = c.coerce(f, ix, &T::Int, i.pos)?;
                    Ok((arr, ix, *el))
                };
                let (arr, ix, v) = match bin {
                    None => {
                        // Как и у свойства: сначала значение, затем массив и номер.
                        let v = self.expr(f, r)?;
                        let Some(el) = self.dry(f, |c, f| elem(c, f).map(|x| x.2)) else { return Err(Fail) };
                        let v = self.coerce(f, v, &el, r.pos)?;
                        let v = self.staged(f, &v, &el);
                        let (arr, ix, _) = elem(self, f)?;
                        (arr, ix, v)
                    }
                    // CK составные присваивания элементу массива не принимает вовсе.
                    Some(b) => {
                        let (arr, ix, el) = elem(self, f)?;
                        let cur = self.tmp(f, &el);
                        f.emit("array_get", vec![cur.v.clone(), arr.v.clone(), ix.v.clone()]);
                        let v = self.expr(f, r)?;
                        let v = self.arith(f, b, cur, v, l.pos)?;
                        let v = self.coerce(f, v, &el, r.pos)?;
                        (arr, ix, self.staged(f, &v, &el))
                    }
                };
                f.emit("array_set", vec![arr.v.clone(), ix.v.clone(), v.v.clone()]);
                for x in [&v, &ix, &arr] {
                    f.release(x);
                }
            }
            Ek::Id(_) | Ek::Dot(..) => {
                // Место узнаём заранее, а код объекта ставим после значения: порядок вычисления как в CK.
                let place = self.dry(f, |c, f| c.place(f, l));
                let Some(place) = place else {
                    // Ошибки справа тоже стоит показать сразу.
                    let _ = self.expr(f, r);
                    return Err(Fail);
                };
                let t = place.ty().clone();
                let Place::Prop(_, p) = &place else {
                    let v = match bin {
                        None => self.expr(f, r)?,
                        Some(b) => {
                            let cur = self.load(f, &place, l.pos)?;
                            let v = self.expr(f, r)?;
                            self.arith(f, b, cur, v, l.pos)?
                        }
                    };
                    let v = self.coerce(f, v, &t, r.pos)?;
                    let Place::Var(n, _) = &place else { unreachable!() };
                    f.emit("assign", vec![V::Id(n.clone()), v.v.clone()]);
                    f.release(&v);
                    return Ok(());
                };
                if !p.write {
                    return self.err(l.pos, tf!("свойство «{}» только для чтения", p.name));
                }
                let (v, obj) = match bin {
                    None => {
                        let v = self.expr(f, r)?;
                        (self.coerce(f, v, &t, r.pos)?, None)
                    }
                    Some(b) => {
                        let at = self.place(f, l)?;
                        let cur = self.load(f, &at, l.pos)?;
                        let Place::Prop(o, _) = at else { unreachable!() };
                        if self.env.ck_exact {
                            f.release(&o);
                        }
                        let v = self.expr(f, r)?;
                        let v = self.arith(f, b, cur, v, l.pos)?;
                        (self.coerce(f, v, &t, r.pos)?, (!self.env.ck_exact).then_some(o))
                    }
                };
                let v = self.staged(f, &v, &t);
                let o = match obj {
                    Some(o) => o,
                    None => match self.place(f, l)? {
                        Place::Prop(o, _) => o,
                        Place::Var(..) => unreachable!(),
                    },
                };
                f.emit("propset", vec![V::Id(p.name.clone()), o.v.clone(), v.v.clone()]);
                f.release(&o);
                f.release(&v);
            }
            _ => return self.err(l.pos, t!("слева от «=» должна быть переменная, свойство или элемент массива")),
        }
        Ok(())
    }

    /// Свойству и элементу массива значение передаётся через отдельную переменную: готовых значений эти команды не принимают.
    fn staged(&mut self, f: &mut F, v: &Val, t: &T) -> Val {
        let d = self.tmp(f, t);
        f.emit("assign", vec![d.v.clone(), v.v.clone()]);
        f.release(v);
        d
    }

    fn tmp(&mut self, f: &mut F, t: &T) -> Val {
        if *t == T::None {
            if !f.locals.iter().any(|l| l.0 == "::NoneVar") {
                f.locals.push(("::NoneVar".into(), T::None));
            }
            return Val { v: V::Id("::NoneVar".into()), t: T::None };
        }
        let n = match f.free.iter().position(|x| x.1 == *t) {
            Some(i) => f.free.remove(i).0,
            None => {
                let n = format!("::temp{}", self.temp);
                self.temp += 1;
                f.locals.push((n.clone(), t.clone()));
                n
            }
        };
        Val { v: V::Id(n), t: t.clone() }
    }

    /// Неявное приведение: к строке и логическому — любое, Int к Float, объект к предку, None к ссылке.
    fn implicit(&self, a: &T, b: &T) -> bool {
        a == b
            || match (a, b) {
                (T::None, T::Obj(_) | T::Arr(_)) => true,
                (_, T::Bool | T::Str) => *a != T::None || *b == T::Bool || *b == T::Str,
                (T::Int, T::Float) => true,
                (T::Obj(x), T::Obj(y)) => self.env.is_a(x, y),
                _ => false,
            }
    }
    fn coerce(&mut self, f: &mut F, v: Val, t: &T, pos: Pos) -> R<Val> {
        if v.t == *t {
            return Ok(v);
        }
        if matches!(v.v, V::Id(ref n) if n == "::NoneVar") {
            // CK это пропускает молча, и такие места есть в скриптах самой игры.
            self.warn(pos, t!("функция ничего не возвращает: здесь всегда будет пустое значение"));
            return Ok(self.cast(f, v, t));
        }
        if !self.implicit(&v.t, t) {
            let hint = if self.castable(&v.t, t) { tf!(". Если это верно по смыслу, напишите «as {t}»") } else { String::new() };
            return self.err(pos, tf!("здесь нужен тип {t}, а получен {}{hint}", v.t));
        }
        Ok(self.cast(f, v, t))
    }
    fn cast(&mut self, f: &mut F, v: Val, t: &T) -> Val {
        f.release(&v);
        let d = self.tmp(f, t);
        f.emit("cast", vec![d.v.clone(), v.v]);
        d
    }
    fn castable(&self, a: &T, b: &T) -> bool {
        self.implicit(a, b)
            || match (a, b) {
                (T::Int | T::Float | T::Bool | T::Str, T::Int | T::Float) => true,
                (T::Obj(x), T::Obj(y)) => self.env.is_a(y, x),
                _ => false,
            }
    }

    fn arith(&mut self, f: &mut F, o: &str, a: Val, b: Val, pos: Pos) -> R<Val> {
        if o == "+" && (a.t == T::Str || b.t == T::Str) {
            let a = self.coerce(f, a, &T::Str, pos)?;
            let b = self.coerce(f, b, &T::Str, pos)?;
            return Ok(self.bin(f, "strcat", a, b, T::Str));
        }
        let t = match (&a.t, &b.t) {
            (T::Int, T::Int) => T::Int,
            (T::Int | T::Float, T::Int | T::Float) => T::Float,
            (x, y) => {
                let (x, y) = (x.clone(), y.clone());
                return self.err(pos, tf!("операция «{o}» не определена для {x} и {y}"));
            }
        };
        let (n, isub) = match o {
            "+" => (["iadd", "fadd"], false),
            "-" => (["isub", "fsub"], false),
            "*" => (["imul", "fmul"], false),
            "/" => (["idiv", "fdiv"], false),
            _ => (["imod", "imod"], true),
        };
        if isub && t == T::Float {
            return self.err(pos, t!("остаток «%» считается только для Int"));
        }
        let a = self.coerce(f, a, &t, pos)?;
        let b = self.coerce(f, b, &t, pos)?;
        Ok(self.bin(f, n[(t == T::Float) as usize], a, b, t))
    }
    fn bin(&mut self, f: &mut F, o: &str, a: Val, b: Val, t: T) -> Val {
        f.release(&a);
        f.release(&b);
        let d = self.tmp(f, &t);
        f.emit(o, vec![d.v.clone(), a.v, b.v]);
        d
    }

    fn compare(&mut self, f: &mut F, o: &str, a: Val, b: Val, pos: Pos) -> R<Val> {
        let eq = matches!(o, "==" | "!=");
        // Общий тип сравнения: тот, к которому приводится другой.
        let t = match (&a.t, &b.t) {
            (x, y) if x == y => x.clone(),
            (T::Obj(_) | T::Arr(_), T::None) if eq => a.t.clone(),
            (T::None, T::Obj(_) | T::Arr(_)) if eq => b.t.clone(),
            (T::Str, _) | (_, T::Str) => T::Str,
            (T::Bool, _) | (_, T::Bool) => T::Bool,
            (T::Int | T::Float, T::Int | T::Float) => T::Float,
            (x, y) if self.implicit(x, y) => y.clone(),
            (x, y) if self.implicit(y, x) => x.clone(),
            (x, y) => {
                let (x, y) = (x.clone(), y.clone());
                return self.err(pos, tf!("нельзя сравнить {x} и {y}"));
            }
        };
        if !eq && matches!(t, T::Obj(_) | T::Arr(_) | T::None) {
            return self.err(pos, tf!("операция «{o}» не определена для {t}"));
        }
        if self.env.ck_exact && a.t == T::None && matches!(b.t, T::Obj(_) | T::Arr(_)) {
            // Ошибка CK: в `None == x` он приводит x к None, и сравнение всегда истинно.
            let none = self.tmp(f, &T::None);
            f.emit("cast", vec![none.v.clone(), b.v.clone()]);
            f.release(&b);
            let d = self.bin(f, "cmp_eq", a, none, T::Bool);
            if o == "!=" {
                f.emit("not", vec![d.v.clone(), d.v.clone()]);
            }
            return Ok(d);
        }
        let a = self.coerce(f, a, &t, pos)?;
        let b = self.coerce(f, b, &t, pos)?;
        let n = match o {
            "==" | "!=" => "cmp_eq",
            "<" => "cmp_lt",
            "<=" => "cmp_le",
            ">" => "cmp_gt",
            _ => "cmp_ge",
        };
        let d = self.bin(f, n, a, b, T::Bool);
        if o == "!=" {
            f.emit("not", vec![d.v.clone(), d.v.clone()]);
        }
        Ok(d)
    }

    fn expr(&mut self, f: &mut F, e: &Expr) -> R<Val> {
        match &e.kind {
            Ek::Lit(l) => Ok(lit_val(l)),
            Ek::Id(_) | Ek::Dot(..) => {
                if let Ek::Dot(a, n) = &e.kind {
                    if n.eq_ignore_ascii_case("length") && !self.is_type(f, a) {
                        let v = self.expr(f, a)?;
                        if let T::Arr(_) = v.t {
                            f.release(&v);
                            let d = self.tmp(f, &T::Int);
                            f.emit("array_length", vec![d.v.clone(), v.v]);
                            return Ok(d);
                        }
                        let p = self.prop_of(v, n, e.pos)?;
                        return self.load(f, &p, e.pos);
                    }
                }
                let p = self.place(f, e)?;
                let v = self.load(f, &p, e.pos)?;
                if let Place::Prop(o, _) = &p {
                    if o.v != v.v {
                        f.release(o);
                    }
                }
                Ok(v)
            }
            Ek::Un(o, x) => {
                let v = self.expr(f, x)?;
                if *o == "!" {
                    if v.t == T::None && !matches!(v.v, V::None) {
                        return self.err(x.pos, t!("функция ничего не возвращает"));
                    }
                    f.release(&v);
                    let d = self.tmp(f, &T::Bool);
                    f.emit("not", vec![d.v.clone(), v.v]);
                    return Ok(d);
                }
                let n = match v.t {
                    T::Int => "ineg",
                    T::Float => "fneg",
                    ref t => {
                        let t = t.clone();
                        return self.err(e.pos, tf!("минус не определён для {t}"));
                    }
                };
                f.release(&v);
                let d = self.tmp(f, &v.t);
                f.emit(n, vec![d.v.clone(), v.v]);
                Ok(d)
            }
            Ek::Bin(o @ ("&&" | "||"), a, b) => {
                let x = self.expr(f, a)?;
                if x.t == T::None && !matches!(x.v, V::None) {
                    return self.err(a.pos, t!("функция ничего не возвращает"));
                }
                let d = self.cast(f, x, &T::Bool);
                let j = f.emit(if *o == "&&" { "jmpf" } else { "jmpt" }, vec![d.v.clone(), V::Int(0)]);
                let y = self.expr(f, b)?;
                if y.t == T::None && !matches!(y.v, V::None) {
                    return self.err(b.pos, t!("функция ничего не возвращает"));
                }
                f.emit("cast", vec![d.v.clone(), y.v.clone()]);
                f.release(&y);
                f.patch(j);
                Ok(d)
            }
            Ek::Bin(o, a, b) => {
                let x = self.expr(f, a)?;
                let y = self.expr(f, b)?;
                if matches!(*o, "+" | "-" | "*" | "/" | "%") { self.arith(f, o, x, y, e.pos) } else { self.compare(f, o, x, y, e.pos) }
            }
            Ek::Cast(x, t) => {
                let to = self.check_ty(t, e.pos);
                let v = self.expr(f, x)?;
                if !self.castable(&v.t, &to) {
                    return self.err(e.pos, tf!("{} нельзя привести к {to}", v.t));
                }
                if matches!(v.v, V::None) {
                    return self.coerce(f, v, &to, e.pos);
                }
                Ok(self.cast(f, v, &to))
            }
            Ek::Index(a, i) => {
                let arr = self.expr(f, a)?;
                let T::Arr(el) = arr.t.clone() else { return self.err(e.pos, tf!("[] применимо только к массиву, а здесь {}", arr.t)) };
                let ix = self.expr(f, i)?;
                let ix = self.coerce(f, ix, &T::Int, i.pos)?;
                f.release(&arr);
                f.release(&ix);
                let d = self.tmp(f, &el);
                f.emit("array_get", vec![d.v.clone(), arr.v, ix.v]);
                Ok(d)
            }
            Ek::New(n, size) => {
                if !(1..=128).contains(size) {
                    return self.err(e.pos, tf!("размер массива {size}: допустимо от 1 до 128"));
                }
                let t = self.check_ty(&TyName { name: n.clone(), array: true }, e.pos);
                let d = self.tmp(f, &t);
                f.emit("array_create", vec![d.v.clone(), V::Int(*size)]);
                Ok(d)
            }
            Ek::Call(o, n, a) => self.call(f, o.as_deref(), n, a, e.pos),
        }
    }

    /// Имя слева от точки обозначает скрипт (вызов глобальной функции), а не значение.
    fn is_type(&self, f: &F, e: &Expr) -> bool {
        let Ek::Id(n) = &e.kind else { return false };
        let l = n.to_lowercase();
        !matches!(l.as_str(), "self" | "parent")
            && !f.scopes.iter().any(|s| s.vars.contains_key(&l) || s.later.contains_key(&l))
            && !self.vars.contains_key(&l)
            && !self.chain.iter().any(|i| i.props.contains_key(&l))
            && self.env.info(&l).is_some()
    }

    fn place(&mut self, f: &mut F, e: &Expr) -> R<Place> {
        match &e.kind {
            Ek::Id(n) => {
                let l = n.to_lowercase();
                let prop = self.chain.iter().find_map(|c| c.props.get(&l).cloned());
                // Свойство перекрывает одноимённую переменную — см. `hidden_by_property`.
                if f.global || prop.is_none() {
                    if let Some((n, t)) = self.local(f, &l) {
                        return Ok(Place::Var(n, t));
                    }
                }
                if l == "self" || l == "parent" {
                    if f.global {
                        return self.err(e.pos, tf!("в глобальной функции нет {n}"));
                    }
                    return Ok(Place::Var("self".into(), T::Obj(self.s.name.to_lowercase().into())));
                }
                let var = self.vars.get(&l).cloned();
                if (var.is_some() || prop.is_some()) && f.global {
                    return self.err(e.pos, tf!("«{n}» принадлежит скрипту и недоступно в глобальной функции"));
                }
                match (prop, var) {
                    // Автоматическое свойство, своё или родителя, — это просто переменная: так же делает CK.
                    (Some(PropInfo { auto: Some(v), ty, .. }), _) => Ok(Place::Var(v, ty)),
                    (Some(p), _) => Ok(Place::Prop(Val { v: V::Id("self".into()), t: T::Obj(self.s.name.to_lowercase().into()) }, p)),
                    (None, Some((n, t))) => Ok(Place::Var(n, t)),
                    (None, None) => self.err(e.pos, tf!("неизвестное имя «{n}»")),
                }
            }
            Ek::Dot(o, n) => {
                let v = self.expr(f, o)?;
                self.prop_of(v, n, e.pos)
            }
            _ => self.err(e.pos, t!("ожидалась переменная или свойство")),
        }
    }
    fn prop_of(&mut self, v: Val, n: &str, pos: Pos) -> R<Place> {
        let T::Obj(t) = v.t.clone() else { return self.err(pos, tf!("у значения типа {} нет свойств", v.t)) };
        match self.env.chain(&t).iter().find_map(|i| i.props.get(&n.to_lowercase()).cloned()) {
            Some(p) => Ok(Place::Prop(v, p)),
            None => self.err(pos, tf!("у {t} нет свойства «{n}»")),
        }
    }
    fn load(&mut self, f: &mut F, p: &Place, pos: Pos) -> R<Val> {
        match p {
            Place::Var(n, t) => Ok(Val { v: V::Id(n.clone()), t: t.clone() }),
            Place::Prop(o, p) => {
                if !p.read {
                    return self.err(pos, tf!("свойство «{}» только для записи", p.name));
                }
                let d = self.tmp(f, &p.ty);
                f.emit("propget", vec![V::Id(p.name.clone()), o.v.clone(), d.v.clone()]);
                Ok(d)
            }
        }
    }

    fn call(&mut self, f: &mut F, o: Option<&Expr>, n: &str, args: &[(Option<String>, Expr)], pos: Pos) -> R<Val> {
        let l = n.to_lowercase();
        enum On {
            Static(String),
            Parent,
            Method(Val),
        }
        let me = Val { v: V::Id("self".into()), t: T::Obj(self.s.name.to_lowercase().into()) };
        let builtin = |l: &str| match l {
            "getstate" => Some(Arc::new(Sig { name: "GetState".into(), ret: T::Str, params: vec![], global: false, event: false })),
            "gotostate" => Some(Arc::new(Sig { name: "GotoState".into(), ret: T::None, params: vec![("asNewState".into(), T::Str, Def::Required)], global: false, event: false })),
            _ => None,
        };
        let (on, sig) = match o {
            None => {
                let own = self.chain.iter().find_map(|i| i.funcs.get(&l).map(|s| (i.name.clone(), s.clone())));
                match own {
                    Some((at, s)) if s.global => (On::Static(at), s),
                    Some((_, s)) => {
                        if f.global {
                            return self.err(pos, tf!("«{n}» — обычная функция, из глобальной её вызвать нельзя"));
                        }
                        (On::Method(me), s)
                    }
                    None => {
                        let mut found = None;
                        for (i, _) in &self.s.imports {
                            if let Some(s) = self.env.info(i).and_then(|x| x.funcs.get(&l).filter(|s| s.global).cloned()) {
                                found = Some((On::Static(i.clone()), s));
                                break;
                            }
                        }
                        match found.or_else(|| builtin(&l).filter(|_| !f.global).map(|s| (On::Method(me), s))) {
                            Some(x) => x,
                            None => return self.err(pos, tf!("неизвестная функция «{n}»")),
                        }
                    }
                }
            }
            Some(e) if matches!(&e.kind, Ek::Id(p) if p.eq_ignore_ascii_case("parent")) => {
                match self.chain.iter().skip(1).find_map(|i| i.funcs.get(&l).cloned()).or_else(|| builtin(&l)) {
                    Some(s) => (On::Parent, s),
                    None => return self.err(pos, tf!("у родительского скрипта нет функции «{n}»")),
                }
            }
            Some(e) if self.is_type(f, e) => {
                let Ek::Id(t) = &e.kind else { unreachable!() };
                // Глобальные функции наследуются только по имени того скрипта, где объявлены.
                match self.env.info(t).and_then(|i| i.funcs.get(&l).cloned()) {
                    Some(s) if s.global => (On::Static(t.clone()), s),
                    Some(_) => return self.err(pos, tf!("«{n}» — не глобальная функция: нужен объект типа {t}")),
                    None => return self.err(pos, tf!("в скрипте {t} нет функции «{n}»")),
                }
            }
            Some(e) => {
                let v = self.expr(f, e)?;
                match v.t.clone() {
                    T::Arr(el) => return self.array_call(f, v, &el, &l, args, pos),
                    T::Obj(t) => match self.env.chain(&t).iter().find_map(|i| i.funcs.get(&l).cloned()).or_else(|| builtin(&l)) {
                        Some(s) if s.global => return self.err(pos, tf!("«{n}» — глобальная функция, вызывайте её через имя скрипта")),
                        Some(s) => (On::Method(v), s),
                        None => return self.err(pos, tf!("у {t} нет функции «{n}»")),
                    },
                    t => return self.err(pos, tf!("у значения типа {t} нет функций")),
                }
            }
        };
        let vals = self.args(f, &sig, args, pos)?;
        for v in &vals {
            f.release(v);
        }
        if let On::Method(o) = &on {
            f.release(o);
        }
        let d = self.tmp(f, &sig.ret);
        let extra = vals.into_iter().map(|v| v.v).collect();
        match on {
            On::Static(t) => f.emit_call("callstatic", vec![V::Id(t.to_lowercase()), V::Id(sig.name.clone()), d.v.clone()], extra),
            On::Parent => f.emit_call("callparent", vec![V::Id(sig.name.clone()), d.v.clone()], extra),
            On::Method(o) => f.emit_call("callmethod", vec![V::Id(sig.name.clone()), o.v, d.v.clone()], extra),
        };
        Ok(d)
    }
    /// Аргументы в порядке параметров: сначала по порядку, затем по именам, затем значения по умолчанию.
    fn args(&mut self, f: &mut F, sig: &Sig, args: &[(Option<String>, Expr)], pos: Pos) -> R<Vec<Val>> {
        let mut slot: Vec<Option<&Expr>> = vec![None; sig.params.len()];
        for (i, (name, e)) in args.iter().enumerate() {
            let at = match name {
                Some(n) => sig.params.iter().position(|p| p.0.eq_ignore_ascii_case(n)),
                None => (i < slot.len()).then_some(i),
            };
            let Some(at) = at else {
                return match name {
                    Some(n) => self.err(e.pos, tf!("у «{}» нет параметра «{n}»", sig.name)),
                    None => self.err(e.pos, tf!("у «{}» параметров только {}", sig.name, sig.params.len())),
                };
            };
            if slot[at].replace(e).is_some() {
                return self.err(e.pos, tf!("параметр «{}» задан дважды", sig.params[at].0));
            }
        }
        // Как и в CK: сначала вычисляются все аргументы, затем они приводятся к типам параметров.
        let mut raw = vec![];
        for (s, (pn, t, d)) in slot.iter().zip(&sig.params) {
            raw.push(match (s, d) {
                (Some(e), _) => (self.expr(f, e)?, Some(e.pos)),
                (None, Def::Lit(l)) => match (l, t) {
                    (Lit::Int(i), T::Float) => (Val { v: V::Float(*i as f32), t: T::Float }, None),
                    _ => (Val { v: lit_val(l).v, t: t.clone() }, None),
                },
                (None, Def::Required) => return self.err(pos, tf!("не задан параметр «{pn}» функции «{}»", sig.name)),
                (None, Def::Unknown) => {
                    return self.err(pos, tf!("укажите параметр «{pn}» функции «{}»: исходника этого скрипта нет, и значение по умолчанию неизвестно", sig.name));
                }
            });
        }
        let mut out = vec![];
        for ((v, p), (_, t, _)) in raw.into_iter().zip(&sig.params) {
            out.push(match p {
                Some(p) => self.coerce(f, v, t, p)?,
                None => v,
            });
        }
        Ok(out)
    }
    fn array_call(&mut self, f: &mut F, arr: Val, el: &T, l: &str, args: &[(Option<String>, Expr)], pos: Pos) -> R<Val> {
        let (o, start) = match l {
            "find" => ("array_find", 0),
            "rfind" => ("array_rfind", -1),
            _ => return self.err(pos, tf!("у массива нет функции «{l}»: есть Find, RFind и Length")),
        };
        let sig = Sig {
            name: l.into(),
            ret: T::Int,
            params: vec![("akElement".into(), el.clone(), Def::Required), ("aiStartIndex".into(), T::Int, Def::Lit(Lit::Int(start)))],
            global: false,
            event: false,
        };
        let v = self.args(f, &sig, args, pos)?;
        v.iter().for_each(|x| f.release(x));
        f.release(&arr);
        let d = self.tmp(f, &T::Int);
        f.emit(o, vec![arr.v, d.v.clone(), v[0].v.clone(), v[1].v.clone()]);
        Ok(d)
    }
}

enum Place {
    Var(String, T),
    Prop(Val, PropInfo),
}
impl Place {
    fn ty(&self) -> &T {
        match self {
            Place::Var(_, t) => t,
            Place::Prop(_, p) => &p.ty,
        }
    }
}

fn returns(b: &[Stmt]) -> bool {
    b.iter().any(|s| match &s.kind {
        Sk::Return(_) => true,
        Sk::If(a, Some(e)) => a.iter().all(|x| returns(&x.1)) && returns(e),
        // While True с возвратом внутри.
        Sk::While(c, b) => matches!(c.kind, Ek::Lit(Lit::Bool(true))) && returns(b),
        _ => false,
    })
}

/// Скомпилировать файл и записать .pex рядом с остальными. Возвращает сообщения.
pub fn compile_file(src: &str, file: &str, out: &Path, env: &Env) -> anyhow::Result<Output> {
    let r = compile(src, file, env);
    if let Some(p) = &r.pex {
        std::fs::create_dir_all(out)?;
        let b = pexfile::write(p)?;
        // Самопроверка: файл читается обратно таким же.
        anyhow::ensure!(pexfile::read(&b)? == *p, t!("самопроверка .pex не прошла"));
        crate::plugin::write_atomic(&out.join(format!("{}.pex", r.name)), &b)?;
    }
    Ok(r)
}

/// Компилятор из установленного Creation Kit.
pub fn external(data: &Path) -> Option<PathBuf> {
    let g = data.parent()?;
    let p = crate::env::subdir(&crate::env::subdir(g, "Papyrus Compiler"), "PapyrusCompiler.exe");
    p.is_file().then_some(p)
}

/// Запустить компилятор CK для сохранённого скрипта. Возвращает замечания и полный вывод.
pub fn run_external(exe: &Path, name: &str, data: &Path) -> anyhow::Result<(bool, Vec<Diag>, String)> {
    let dirs: Vec<String> = crate::env::source_dirs(data).iter().filter(|d| d.is_dir()).map(|d| d.display().to_string()).collect();
    let mut c = std::process::Command::new(exe);
    c.arg(format!("{name}.psc")).arg("-f=TESV_Papyrus_Flags.flg").arg(format!("-i={}", dirs.join(";"))).arg(format!("-o={}", crate::env::subdir(data, "Scripts").display()));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let o = c.output()?;
    let t = format!("{}{}", crate::strings::decode(&o.stdout), crate::strings::decode(&o.stderr));
    Ok((o.status.success(), parse_external(&t), t))
}
/// Строки вида `путь\Имя.psc(12,4): текст`.
fn parse_external(t: &str) -> Vec<Diag> {
    t.lines()
        .filter_map(|l| {
            let at = l.to_lowercase().find(".psc(")? + 5;
            let (pos, msg) = l.get(at..)?.split_once(')')?;
            let (a, b) = pos.split_once(',')?;
            Some(Diag { line: a.trim().parse().ok()?, col: b.trim().parse::<u32>().ok()? + 1, msg: msg.trim_start_matches(':').trim().to_string(), warn: false })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sources_are_read_from_ck_archive() {
        let t = tempfile::tempdir().unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(t.path().join("Scripts.zip")).unwrap());
        for (n, x) in [("Source/Scripts/Form.psc", "ScriptName Form Hidden\n"), ("Source\\Scripts\\Quest.psc", "ScriptName Quest extends Form Hidden\n")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, x.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let e = super::Env::of_data(t.path(), None);
        assert_eq!(e.sources(), 2);
        assert!(super::compile("ScriptName My extends Quest\nForm Function Me()\n  Return self\nEndFunction\n", "My.psc", &e).pex.is_some());
        // Файл на диске важнее архива.
        std::fs::create_dir_all(t.path().join("Source/Scripts")).unwrap();
        std::fs::write(t.path().join("Source/Scripts/Form.psc"), "ScriptName Form\n").unwrap();
        assert_eq!(super::Env::of_data(t.path(), None).text("form").unwrap(), "ScriptName Form\n");
    }
    #[test]
    fn external_messages() {
        let v = super::parse_external("Starting 1 compile threads\nC:\\Data\\Source\\Scripts\\My.psc(12,4): variable x is undefined\nNo output generated");
        assert_eq!((v.len(), v[0].line, v[0].col, v[0].msg.as_str()), (1, 12, 5, "variable x is undefined"));
    }
}
