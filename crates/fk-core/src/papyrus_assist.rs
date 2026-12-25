//! Подсказки при наборе Papyrus: что можно написать в этом месте и какие параметры у вызова.
//!
//! Недописанная строка не разбирается, поэтому объявления берутся из скрипта без неё, а сама строка читается по словам.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Local,
    Property,
    Function,
    Event,
    Type,
    Keyword,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Tip {
    pub kind: Kind,
    pub label: String,
    /// Что вставить вместо набранного начала слова.
    pub insert: String,
    /// Где после вставки встанет курсор: сколько знаков от начала вставки.
    pub caret: usize,
    /// Подпись справа: тип, параметры, откуда взято.
    pub detail: String,
}
/// Параметры вызова, внутри которого стоит курсор.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub name: String,
    pub ret: String,
    pub params: Vec<String>,
    /// Какой параметр сейчас набирается.
    pub at: usize,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Help {
    /// С какого знака начинается заменяемое слово.
    pub from: usize,
    pub tips: Vec<Tip>,
    pub call: Option<Call>,
}
const MOST: usize = 60;
const WORDS: [&str; 22] = ["If", "ElseIf", "Else", "EndIf", "While", "EndWhile", "Return", "Function", "EndFunction", "Event", "EndEvent", "State", "EndState", "Property", "EndProperty", "Import", "Self", "Parent", "None", "True", "False", "New"];
const BASIC: [&str; 4] = ["Int", "Float", "Bool", "String"];

/// Что стоит слева от точки.
enum Side {
    Of(T),
    /// Имя скрипта: через него вызывают общие функции.
    Script(Arc<Info>),
}
struct Place<'a> {
    env: &'a Env,
    own: Vec<Arc<Info>>,
    imports: Vec<String>,
    vars: FxHashMap<String, (String, T)>,
}
fn id(t: &Tok) -> Option<&str> {
    if let Tok::Id(s) = t { Some(s) } else { None }
}
fn is(t: Option<&Tok>, o: &str) -> bool {
    matches!(t, Some(Tok::Op(x)) if *x == o)
}
fn word(t: Option<&Tok>, w: &str) -> bool {
    t.and_then(id).is_some_and(|x| x.eq_ignore_ascii_case(w))
}
/// Скобка, которая открывает закрытую на месте `i`.
fn open_of(t: &[Tok], i: usize) -> Option<usize> {
    let mut deep = 0;
    for j in (0..=i).rev() {
        match &t[j] {
            Tok::Op(")" | "]") => deep += 1,
            Tok::Op("(" | "[") => { deep -= 1; if deep == 0 { return Some(j) } }
            _ => {}
        }
    }
    None
}
/// Начало цепочки `а.б(…)[…].в`, которая кончается на месте `end` (не включая его).
fn chain_start(t: &[Tok], end: usize) -> Option<usize> {
    let mut i = end;
    loop {
        while i > 0 && (is(t.get(i - 1), ")") || is(t.get(i - 1), "]")) {
            i = open_of(t, i - 1)?;
            // Скобки без имени перед ними — выражение в скобках: дальше влево цепочка не идёт.
            if is(t.get(i), "(") && !(i > 0 && t[i - 1].clone().pipe(|x| id(&x).is_some())) {
                return Some(i);
            }
        }
        if i == 0 || id(&t[i - 1]).is_none() {
            return None;
        }
        i -= 1;
        if i > 0 && is(t.get(i - 1), ".") { i -= 1 } else { return Some(i) }
    }
}
trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl Pipe for Tok {}

impl Place<'_> {
    fn func(&self, of: &[Arc<Info>], n: &str) -> Option<Arc<Sig>> {
        of.iter().find_map(|i| i.funcs.get(&n.to_lowercase()).cloned())
    }
    fn prop(&self, of: &[Arc<Info>], n: &str) -> Option<T> {
        of.iter().find_map(|i| i.props.get(&n.to_lowercase()).map(|p| p.ty.clone()))
    }
    fn free_func(&self, n: &str) -> Option<Arc<Sig>> {
        self.func(&self.own, n).or_else(|| self.imports.iter().find_map(|i| self.env.info(i)?.funcs.get(&n.to_lowercase()).filter(|f| f.global).cloned()))
    }
    /// Тип выражения `t`: понимает приведение `as`, скобки, вызовы, поля и элементы массивов.
    fn ty(&self, t: &[Tok]) -> Option<Side> {
        let mut deep = 0;
        // Последнее `as` вне скобок решает всё.
        for i in (0..t.len()).rev() {
            match &t[i] {
                Tok::Op(")" | "]") => deep += 1,
                Tok::Op("(" | "[") => deep -= 1,
                Tok::Id(w) if deep == 0 && w.eq_ignore_ascii_case("as") => return t.get(i + 1).and_then(id).map(|n| Side::Of(T::parse(n, is(t.get(i + 2), "[")))),
                _ => {}
            }
        }
        let mut i = chain_start(t, t.len()).unwrap_or(0);
        let mut now = match t.get(i)? {
            Tok::Op("(") => {
                let end = (i + 1..t.len()).find(|j| is(t.get(*j), ")") && open_of(t, *j) == Some(i))?;
                let s = self.ty(&t[i + 1..end])?;
                i = end + 1;
                s
            }
            Tok::Str(_) => return Some(Side::Of(T::Str)),
            Tok::Int(_) => return Some(Side::Of(T::Int)),
            Tok::Float(_) => return Some(Side::Of(T::Float)),
            Tok::Id(n) => {
                i += 1;
                if is(t.get(i), "(") {
                    let f = self.free_func(n)?;
                    i = self.skip(t, i)?;
                    Side::Of(f.ret.clone())
                } else if n.eq_ignore_ascii_case("self") {
                    Side::Of(T::Obj(self.own.first()?.name.to_lowercase().into()))
                } else if n.eq_ignore_ascii_case("parent") {
                    Side::Of(T::Obj(self.own.first()?.parent.clone()?.to_lowercase().into()))
                } else if let Some(v) = self.vars.get(&n.to_lowercase()) {
                    Side::Of(v.1.clone())
                } else if let Some(p) = self.prop(&self.own, n) {
                    Side::Of(p)
                } else {
                    Side::Script(self.env.info(n)?)
                }
            }
            _ => return None,
        };
        while i < t.len() {
            if is(t.get(i), "[") {
                i = self.skip(t, i)?;
                now = match now { Side::Of(T::Arr(e)) => Side::Of(*e), _ => return None };
                continue;
            }
            if !is(t.get(i), ".") { return None }
            let n = id(t.get(i + 1)?)?;
            i += 2;
            let call = is(t.get(i), "(");
            if call { i = self.skip(t, i)? }
            now = Side::Of(match &now {
                Side::Script(s) => s.funcs.get(&n.to_lowercase()).filter(|f| f.global && call)?.ret.clone(),
                Side::Of(T::Obj(o)) => { let c = self.env.chain(o); if call { self.func(&c, n)?.ret.clone() } else { self.prop(&c, n)? } }
                Side::Of(T::Arr(_)) => T::Int,
                _ => return None,
            });
        }
        Some(now)
    }
    fn skip(&self, t: &[Tok], i: usize) -> Option<usize> {
        (i + 1..t.len()).find(|j| matches!(&t[*j], Tok::Op(")" | "]")) && open_of(t, *j) == Some(i)).map(|j| j + 1)
    }
    fn members(&self, s: &Side) -> Vec<Tip> {
        let mut out = vec![];
        match s {
            Side::Script(i) => out.extend(i.funcs.values().filter(|f| f.global).map(|f| call_tip(f, &i.name, &|t| self.show(t)))),
            Side::Of(T::Obj(o)) => {
                let mut seen: FxHashSet<String> = FxHashSet::default();
                for i in self.env.chain(o) {
                    for (k, p) in &i.props { if seen.insert(k.clone()) { out.push(plain(Kind::Property, &p.name, format!("{} · {}", self.show(&p.ty), i.name))) } }
                    // Общие функции через объект не вызывают.
                    for (k, f) in i.funcs.iter().filter(|f| !f.1.global) { if seen.insert(k.clone()) { out.push(call_tip(f, &i.name, &|t| self.show(t))) } }
                }
            }
            Side::Of(T::Arr(e)) => {
                out.push(plain(Kind::Property, "Length", "Int".into()));
                for n in ["Find", "RFind"] {
                    out.push(Tip { kind: Kind::Function, label: n.into(), insert: format!("{n}("), caret: n.len() + 1, detail: format!("({} akElement, Int aiStart) → Int", self.show(e)) });
                }
            }
            _ => {}
        }
        out
    }
    /// Имя типа так, как его пишут в исходниках.
    fn show(&self, t: &T) -> String {
        match t {
            T::Obj(n) => self.env.proper(n),
            T::Arr(e) => format!("{}[]", self.show(e)),
            t => t.to_string(),
        }
    }
}
fn plain(kind: Kind, n: &str, detail: String) -> Tip {
    Tip { kind, label: n.into(), insert: n.into(), caret: n.chars().count(), detail }
}
fn params(f: &Sig, show: &dyn Fn(&T) -> String) -> Vec<String> {
    f.params.iter().map(|(n, t, d)| {
        let v = match d { Def::Lit(l) => match l { Lit::None => " = None".into(), Lit::Bool(b) => format!(" = {b}"), Lit::Int(i) => format!(" = {i}"), Lit::Float(f) => format!(" = {f:?}"), Lit::Str(s) => format!(" = {s:?}") }, _ => String::new() };
        format!("{} {n}{v}", show(t))
    }).collect()
}
fn call_tip(f: &Sig, from: &str, show: &dyn Fn(&T) -> String) -> Tip {
    let none = f.params.is_empty();
    let insert = format!("{}{}", f.name, if none { "()" } else { "(" });
    Tip { kind: if f.event { Kind::Event } else { Kind::Function }, label: f.name.clone(), caret: insert.chars().count(), insert, detail: format!("({}){} · {from}", params(f, show).join(", "), if f.ret == T::None { String::new() } else { format!(" → {}", show(&f.ret)) }) }
}

/// Подсказки для места `at` (в знаках) этого исходника.
pub fn help(src: &str, at: usize, env: &Env) -> Help {
    let all: Vec<char> = src.chars().collect();
    let at = at.min(all.len());
    let mut from = at;
    while from > 0 && (all[from - 1].is_alphanumeric() || all[from - 1] == '_') { from -= 1 }
    let mut out = Help { from, ..Default::default() };
    // Логическая строка: предыдущие, если они кончаются на «\».
    let start_of = |i: usize| all[..i].iter().rposition(|c| *c == '\n').map_or(0, |p| p + 1);
    let mut start = start_of(at);
    while start > 1 && all[..start - 1].iter().rev().find(|c| **c != '\r' && **c != ' ' && **c != '\t') == Some(&'\\') { start = start_of(start - 1) }
    let line: String = all[start..from].iter().collect();
    let typed: String = all[from..at].iter().collect();
    if inside_text(&all[..at]) || typed.starts_with(|c: char| c.is_ascii_digit()) { return out }
    let t: Vec<Tok> = lex(&line).0.into_iter().map(|x| x.0).filter(|t| !matches!(t, Tok::Nl | Tok::Eof)).collect();
    // Скрипт без недописанной строки.
    let stop = (at..all.len()).find(|i| all[*i] == '\n').unwrap_or(all.len());
    let rest: String = all[..start].iter().chain(all[start..stop].iter().filter(|c| **c == '\n')).chain(&all[stop..]).collect();
    let Some(s) = parse(&rest).0.or_else(|| parse(src).0) else { return out };
    let me = Arc::new(info_of(&s));
    // Через `Self` спрашивают и сам этот скрипт.
    env.cache.borrow_mut().insert(me.name.to_lowercase(), Some(me.clone()));
    let mut own = vec![me.clone()];
    if let Some(p) = &me.parent { own.extend(env.chain(p)) }
    let row = all[..start].iter().filter(|c| **c == '\n').count() as u32 + 1;
    let mut vars: FxHashMap<String, (String, T)> = s.vars.iter().map(|v| (v.name.to_lowercase(), (v.name.clone(), T::of(&v.ty)))).collect();
    let f = s.states.iter().flat_map(|s| &s.2).chain(s.props.iter().flat_map(|p| p.get.iter().chain(&p.set))).filter(|f| f.pos.0 <= row).max_by_key(|f| f.pos.0);
    // Стоим ли мы ещё внутри этой функции: её конец — первая строка End… после начала.
    let inner = f.filter(|f| f.pos.0 < row && !f.native && !rest.lines().skip(f.pos.0 as usize).take((row - f.pos.0 - 1) as usize).any(|l| { let l = l.trim_start().to_lowercase(); l.starts_with("endfunction") || l.starts_with("endevent") }));
    if let Some(f) = inner {
        fn walk(b: &[Stmt], row: u32, out: &mut FxHashMap<String, (String, T)>) {
            for s in b.iter().filter(|s| s.line < row) {
                match &s.kind {
                    Sk::Decl(t, n, _) => drop(out.insert(n.to_lowercase(), (n.clone(), T::of(t)))),
                    Sk::If(v, e) => v.iter().map(|x| &x.1).chain(e).for_each(|b| walk(b, row, out)),
                    Sk::While(_, b) => walk(b, row, out),
                    _ => {}
                }
            }
        }
        f.params.iter().for_each(|p| drop(vars.insert(p.name.to_lowercase(), (p.name.clone(), T::of(&p.ty)))));
        walk(&f.body, row, &mut vars);
    }
    let p = Place { env, own, imports: s.imports.iter().map(|i| i.0.clone()).collect(), vars };

    // Вызов, внутри скобок которого стоит курсор.
    let mut deep = 0;
    for i in (0..t.len()).rev() {
        match &t[i] {
            Tok::Op(")" | "]") => deep += 1,
            Tok::Op("(" | "[") if deep > 0 => deep -= 1,
            Tok::Op("(") => {
                let Some(n) = i.checked_sub(1).and_then(|j| id(&t[j])) else { break };
                let f = if i >= 2 && is(t.get(i - 2), ".") {
                    match chain_start(&t, i - 2).and_then(|b| p.ty(&t[b..i - 2])) {
                        Some(Side::Script(s)) => s.funcs.get(&n.to_lowercase()).cloned(),
                        Some(Side::Of(T::Obj(o))) => p.func(&env.chain(&o), n),
                        _ => None,
                    }
                } else { p.free_func(n) };
                let Some(f) = f else { break };
                let mut commas = 0;
                let mut deep = 0;
                for x in &t[i + 1..] { match x { Tok::Op("(" | "[") => deep += 1, Tok::Op(")" | "]") => deep -= 1, Tok::Op(",") if deep == 0 => commas += 1, _ => {} } }
                out.call = Some(Call { name: f.name.clone(), ret: if f.ret == T::None { String::new() } else { p.show(&f.ret) }, params: params(&f, &|t| p.show(t)), at: commas });
                break;
            }
            _ => {}
        }
    }

    let types = || -> Vec<Tip> { BASIC.iter().map(|b| plain(Kind::Type, b, String::new())).chain(env.every().iter().map(|n| plain(Kind::Type, n, t!("скрипт").into()))).collect() };
    let last = t.last();
    let mut tips: Vec<Tip> = if is(last, ".") {
        let end = t.len() - 1;
        chain_start(&t, end).and_then(|b| p.ty(&t[b..end])).map(|s| p.members(&s)).unwrap_or_default()
    } else if word(last, "as") || word(last, "extends") || word(last, "import") || word(last, "new") {
        types()
    } else if (word(last, "event") || word(last, "function")) && t.len() == 1 && inner.is_none() {
        // Готовая заготовка родительского события вместе с параметрами.
        let ev = word(last, "event");
        let mut seen: FxHashSet<String> = me.funcs.keys().cloned().collect();
        p.own.iter().skip(1).flat_map(|i| i.funcs.values().map(move |f| (f, i.name.clone()))).filter(|(f, _)| f.event == ev && !f.global).filter(|(f, _)| seen.insert(f.name.to_lowercase())).map(|(f, from)| {
            let head = format!("{}({})\n\t", f.name, params(f, &|t| p.show(t)).join(", "));
            Tip { kind: if ev { Kind::Event } else { Kind::Function }, label: f.name.clone(), caret: head.chars().count(), insert: format!("{head}\nEnd{}", if ev { "Event" } else { "Function" }), detail: format!("({}) · {from}", params(f, &|t| p.show(t)).join(", ")) }
        }).collect()
    } else if typed.is_empty() {
        vec![]
    } else if last.and_then(id).is_some_and(|w| !WORDS.iter().any(|x| x.eq_ignore_ascii_case(w)) && !matches!(w.to_lowercase().as_str(), "auto" | "global" | "native" | "hidden" | "conditional" | "autoreadonly")) {
        // После типа идёт имя новой переменной: подсказывать нечего.
        vec![]
    } else {
        let mut v: Vec<Tip> = p.vars.values().map(|(n, t)| plain(Kind::Local, n, p.show(t))).collect();
        let mut seen: FxHashSet<String> = FxHashSet::default();
        for i in &p.own {
            for (k, x) in &i.props { if seen.insert(k.clone()) { v.push(plain(Kind::Property, &x.name, format!("{} · {}", p.show(&x.ty), i.name))) } }
            for (k, f) in &i.funcs { if seen.insert(k.clone()) { v.push(call_tip(f, &i.name, &|t| p.show(t))) } }
        }
        for i in &p.imports { if let Some(i) = env.info(i) { v.extend(i.funcs.values().filter(|f| f.global).map(|f| call_tip(f, &i.name, &|t| p.show(t)))) } }
        v.extend(WORDS.iter().map(|w| plain(Kind::Keyword, w, String::new())));
        v.extend(types());
        v
    };
    // Сначала то, что начинается с набранного, потом то, в чём оно есть; короткие имена раньше.
    let low = typed.to_lowercase();
    let rank = |x: &Tip| { let l = x.label.to_lowercase(); if l.starts_with(&low) { Some(0) } else if low.len() > 1 && l.contains(&low) { Some(1) } else { None } };
    tips.retain(|x| rank(x).is_some());
    tips.sort_by(|a, b| (rank(a), a.kind, a.label.to_lowercase()).cmp(&(rank(b), b.kind, b.label.to_lowercase())));
    tips.dedup_by(|a, b| a.label.eq_ignore_ascii_case(&b.label));
    // Слово уже набрано целиком, и других продолжений нет.
    if tips.len() == 1 && tips[0].insert == typed { tips.clear() }
    tips.truncate(MOST);
    out.tips = tips;
    out
}
/// Стоит ли место внутри строки, комментария или описания.
fn inside_text(c: &[char]) -> bool {
    let (mut i, n) = (0, c.len());
    while i < n {
        match c[i] {
            '"' => { i += 1; loop { if i >= n { return true } match c[i] { '\\' => i += 2, '"' | '\n' => break, _ => i += 1 } } }
            ';' if c.get(i + 1) == Some(&'/') => { i += 2; while i + 1 < n && !(c[i] == '/' && c[i + 1] == ';') { i += 1 } if i + 1 >= n { return true } i += 1 }
            ';' => { while i < n && c[i] != '\n' { i += 1 } if i >= n { return true } }
            '{' => { while i < n && c[i] != '}' { i += 1 } if i >= n { return true } }
            _ => {}
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `|` в исходнике — место курсора.
    fn at(src: &str) -> Help {
        let mut e = Env::new(&[], None);
        e.set_open("Form", "ScriptName Form\nInt Function GetFormID() native\n");
        e.set_open("ObjectReference", "ScriptName ObjectReference extends Form\nEvent OnInit()\nEndEvent\nEvent OnActivate(ObjectReference akActionRef)\nEndEvent\nFunction AddItem(Form akItem, Int aiCount = 1, Bool abSilent = false) native\nObjectReference[] Function GetNear(Float afRadius) native\n");
        e.set_open("Actor", "ScriptName Actor extends ObjectReference\nFunction Kill(Actor akKiller = None) native\nInt Property Level Auto\n");
        e.set_open("Game", "ScriptName Game Hidden\nActor Function GetPlayer() global native\nFunction Quit() global native\n");
        let i = src.chars().position(|c| c == '|').unwrap();
        help(&src.replace('|', ""), i, &e)
    }
    fn names(h: &Help) -> Vec<&str> { h.tips.iter().map(|t| t.label.as_str()).collect() }
    const HEAD: &str = "ScriptName MyDoor extends ObjectReference\nImport Game\nActor Property Friend Auto\nInt count\nActor[] list\n";
    fn body(line: &str) -> String { format!("{HEAD}Event OnActivate(ObjectReference akActionRef)\n\tInt local = 1\n\tActor who = akActionRef as Actor\n\t{line}\n\tFloat later = 2.0\nEndEvent\n\nFunction Other()\nEndFunction\n") }

    #[test]
    fn members_follow_the_type_of_the_expression() {
        let kill = |line: &str| { let h = at(&body(line)); assert!(names(&h).contains(&"Kill") && names(&h).contains(&"GetFormID"), "{line}: {:?}", names(&h)); h };
        for l in ["who.|", "Friend.|", "(akActionRef as Actor).|", "Game.GetPlayer().|", "GetPlayer().|", "list[count + 1].|", "If !who.|", "x = local + who.|"] {
            kill(l);
        }
        let h = at(&body("who.K|"));
        assert_eq!((h.tips[0].label.as_str(), h.tips[0].insert.as_str(), h.tips[0].caret), ("Kill", "Kill(", 5));
        assert_eq!(h.tips[0].detail, "(Actor akKiller = None) · Actor");
        assert_eq!(names(&at(&body("Self.GetNear(1.0)[0].Add|"))), ["AddItem"]);
        assert_eq!(names(&at(&body("Game.|"))), ["GetPlayer", "Quit"], "через имя скрипта — только общие");
        assert_eq!(names(&at(&body("list.|"))), ["Length", "Find", "RFind"]);
        assert!(at(&body("local.|")).tips.is_empty() && at(&body("nobody.|")).tips.is_empty());
    }
    #[test]
    fn words_know_what_is_visible_here() {
        let h = at(&body("lo|"));
        assert_eq!(h.tips[0].label, "local");
        assert!(!names(&h).contains(&"later"), "объявлена ниже");
        assert!(names(&at(&body("who.AddItem(ak|"))).contains(&"akActionRef"));
        assert!(names(&at(&format!("{HEAD}Function F()\n\tlo|\nEndFunction\n"))).iter().all(|n| *n != "local"), "чужая функция");
        assert_eq!(names(&at(&body("Qu|"))), ["Quit"], "общие функции импортированных скриптов");
        assert_eq!(names(&at(&body("x = akActionRef as Act|"))), ["Actor"]);
        assert!(at(&body("; who.|")).tips.is_empty() && at(&body("Trace(\"who.|")).tips.is_empty() && at(&body("Int wh|")).tips.is_empty());
        assert_eq!(names(&at("ScriptName Fresh extends Obj|")), ["ObjectReference"]);
    }
    #[test]
    fn calls_show_their_parameters() {
        let c = |l: &str| at(&body(l)).call.map(|c| (c.name, c.at));
        assert_eq!(c("who.AddItem(|"), Some(("AddItem".into(), 0)));
        assert_eq!(c("who.AddItem(Game.GetPlayer(), |"), Some(("AddItem".into(), 1)));
        assert_eq!(c("who.AddItem(who, (1 + 2), t|"), Some(("AddItem".into(), 2)));
        assert_eq!(c("who.AddItem(GetPlayer(|"), Some(("GetPlayer".into(), 0)));
        assert_eq!(c("who.AddItem(who)|"), None);
        let h = at(&body("who.AddItem(|")).call.unwrap();
        assert_eq!(h.params, ["Form akItem", "Int aiCount = 1", "Bool abSilent = false"]);
    }
    #[test]
    fn an_event_comes_with_its_whole_frame() {
        let h = at(&format!("{HEAD}Event On|\n"));
        assert_eq!(names(&h), ["OnActivate", "OnInit"]);
        assert_eq!(h.tips[0].insert, "OnActivate(ObjectReference akActionRef)\n\t\nEndEvent");
        assert_eq!(h.tips[0].insert.chars().nth(h.tips[0].caret), Some('\n'), "курсор — внутри заготовки");
        assert!(names(&at(&format!("{HEAD}Event OnInit()\nEndEvent\nEvent On|\n"))).iter().all(|n| *n != "OnInit"), "уже есть");
    }
}
