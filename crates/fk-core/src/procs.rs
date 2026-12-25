//! Дерево процедур пакета ИИ и действия перков: то, что в записи лежит плоским списком, — цельными вещами.
//!
//! Дерево записано сверху вниз: у ветви стоит число детей, и они идут сразу за ней. Так во всех проверенных пакетах.
use crate::plugin::{u32at, Sub};
use crate::session::{EOp, EVal, Key, Session};
use crate::tree::{self, Val};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;

/// Виды ветвей: по порядку, одна наугад, все сразу, первая подходящая.
pub const BRANCHES: [&str; 4] = ["Sequence", "Random", "Simultaneous", "Stacked"];
const LEAF: &str = "Procedure";

#[derive(Clone, Debug, PartialEq)]
struct Node {
    subs: Vec<Sub>,
    kids: Vec<Node>,
}
fn zstr(d: &[u8]) -> String {
    crate::strings::decode(d.strip_suffix(b"\0").unwrap_or(d))
}
fn zput(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}
impl Node {
    fn get(&self, sig: &[u8; 4]) -> Option<&Sub> {
        self.subs.iter().find(|x| x.sig == *sig)
    }
    fn kind(&self) -> String {
        self.get(b"ANAM").map(|x| zstr(&x.data)).unwrap_or_default()
    }
    fn branch(&self) -> bool {
        self.get(b"PRCB").is_some()
    }
    fn new(kind: &str) -> Node {
        let mut subs = vec![Sub::new(b"ANAM", zput(kind)), Sub::new(b"CITC", vec![0; 4])];
        if kind != LEAF {
            subs.push(Sub::new(b"PRCB", vec![0; 8]));
        }
        Node { subs, kids: vec![] }
    }
    fn flat(&self, out: &mut Vec<Sub>) {
        for s in &self.subs {
            let mut s = s.clone();
            if s.sig == *b"PRCB" && s.data.len() >= 4 {
                s.data[..4].copy_from_slice(&(self.kids.len() as u32).to_le_bytes());
            }
            out.push(s);
        }
        self.kids.iter().for_each(|k| k.flat(out));
    }
    fn size(&self) -> usize {
        1 + self.kids.iter().map(Node::size).sum::<usize>()
    }
}
/// Запись пакета, разобранная на части.
#[derive(Clone, Debug, PartialEq)]
struct Body {
    head: Vec<Sub>,
    /// Входные данные: подзаписи значения и его номер.
    values: Vec<(Vec<Sub>, u8)>,
    next: Vec<u8>,
    roots: Vec<Node>,
    /// Описания входных данных шаблона: номер, имя, открытое ли.
    names: Vec<(u8, Vec<Sub>)>,
    tail: Vec<Sub>,
}
impl Body {
    fn read(subs: &[Sub]) -> Result<Body> {
        let at = subs.iter().position(|x| x.sig == *b"PKCU").context(t!("у пакета нет счётчиков"))? + 1;
        let mid = subs[at..].iter().position(|x| x.sig == *b"XNAM").context(t!("у пакета нет конца входных данных"))? + at;
        let end = subs[mid..].iter().position(|x| matches!(&x.sig, b"POBA" | b"POEA" | b"POCA")).map_or(subs.len(), |i| mid + i);
        let (mut raw, mut nums): (Vec<Vec<Sub>>, Vec<u8>) = (vec![], vec![]);
        for s in &subs[at..mid] {
            match &s.sig {
                b"ANAM" => raw.push(vec![s.clone()]),
                b"UNAM" => nums.push(s.data.first().copied().unwrap_or(0)),
                _ => raw.last_mut().context(t!("входные данные пакета не распознаны"))?.push(s.clone()),
            }
        }
        ensure!(raw.len() == nums.len(), tf!("у пакета значений {}, а номеров {}", raw.len(), nums.len()));
        let list = &subs[mid + 1..end];
        let cut = list.iter().position(|x| x.sig == *b"UNAM").unwrap_or(list.len());
        let mut steps: Vec<Node> = vec![];
        for s in &list[..cut] {
            match (&s.sig, steps.last_mut()) {
                (b"ANAM", _) => steps.push(Node { subs: vec![s.clone()], kids: vec![] }),
                (_, Some(n)) => n.subs.push(s.clone()),
                _ => bail!(t!("дерево процедур не распознано")),
            }
        }
        let mut it = steps.into_iter();
        fn take(it: &mut impl Iterator<Item = Node>, deep: usize) -> Result<Option<Node>> {
            ensure!(deep < 64, t!("дерево процедур слишком глубокое"));
            let Some(mut n) = it.next() else { return Ok(None) };
            let kids = n.get(b"PRCB").filter(|x| x.data.len() >= 4).map_or(0, |x| u32at(&x.data, 0));
            for _ in 0..kids {
                n.kids.push(take(it, deep + 1)?.context(t!("в дереве процедур меньше шагов, чем обещают ветви"))?);
            }
            Ok(Some(n))
        }
        let mut roots = vec![];
        while let Some(n) = take(&mut it, 0)? {
            roots.push(n);
        }
        let mut names: Vec<(u8, Vec<Sub>)> = vec![];
        for s in &list[cut..] {
            if s.sig == *b"UNAM" {
                names.push((s.data.first().copied().unwrap_or(0), vec![s.clone()]));
            } else {
                names.last_mut().unwrap().1.push(s.clone());
            }
        }
        Ok(Body { head: subs[..at].to_vec(), values: raw.into_iter().zip(nums).collect(), next: subs[mid].data.clone(), roots, names, tail: subs[end..].to_vec() })
    }
    fn write(&self) -> Vec<Sub> {
        let mut v = self.head.clone();
        v.extend(self.values.iter().flat_map(|x| x.0.clone()));
        v.extend(self.values.iter().map(|x| Sub::new(b"UNAM", vec![x.1])));
        v.push(Sub::new(b"XNAM", self.next.clone()));
        self.roots.iter().for_each(|n| n.flat(&mut v));
        v.extend(self.names.iter().flat_map(|x| x.1.clone()));
        v.extend(self.tail.iter().cloned());
        v
    }
    /// Место шага: список, в котором он лежит, и его номер там. Нумерация — как в записи, сверху вниз.
    fn slot(&mut self, at: usize) -> Option<(&mut Vec<Node>, usize)> {
        fn find(v: &mut Vec<Node>, mut at: usize) -> Option<(&mut Vec<Node>, usize)> {
            let mut i = 0;
            while i < v.len() {
                if at == 0 {
                    return Some((v, i));
                }
                let n = v[i].size();
                if at < n {
                    return find(&mut v[i].kids, at - 1);
                }
                at -= n;
                i += 1;
            }
            None
        }
        find(&mut self.roots, at)
    }
    fn node(&mut self, at: usize) -> Result<&mut Node> {
        let (v, i) = self.slot(at).context(t!("такого шага нет"))?;
        Ok(&mut v[i])
    }
}

/// Шаг дерева для показа.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub deep: usize,
    pub parent: Option<usize>,
    pub kids: Vec<usize>,
    /// `None` — процедура, иначе вид ветви.
    pub branch: Option<String>,
    pub proc: String,
    pub repeat: bool,
    pub wait_all: bool,
    /// Успех завершает весь пакет.
    pub ends: bool,
    pub inputs: Vec<u8>,
    pub conditions: usize,
}
/// Входное значение пакета: номер, вид (`Location`, `Bool`…), имя, открыто ли оно пакетам по этому шаблону.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub index: u8,
    pub kind: String,
    pub name: String,
    pub public: bool,
}
/// Правка дерева.
#[derive(Clone, Debug, PartialEq)]
pub enum Tweak {
    /// Новая ветвь последним ребёнком этого шага или в корень.
    Branch(Option<usize>, String),
    /// Новая процедура; входные значения берутся по образцу из другого шаблона.
    Proc(Option<usize>, String),
    Remove(usize),
    /// Шаг с детьми — ребёнком `to` на это место.
    Move(usize, Option<usize>, usize),
    /// Обернуть шаг новой ветвью.
    Wrap(usize, String),
    Kind(usize, String),
    Repeat(usize, bool),
    WaitAll(usize, bool),
    Ends(usize, bool),
    /// Какое входное значение подставить на это место.
    Use(usize, usize, u8),
}

impl Session {
    fn body(&self, pack: Key) -> Result<Body> {
        ensure!(self.sig_of(pack) == Some(*b"PACK"), tf!("{}: это не пакет", self.describe(pack)));
        let p = *self.versions(pack).last().context(t!("запись не найдена"))?;
        Body::read(&self.rec(pack, p).context(t!("запись не найдена"))?.subs()?)
    }
    /// Дерево процедур пакета. Номер шага — его место в записи.
    pub fn steps(&self, pack: Key) -> Result<Vec<Step>> {
        fn walk(v: &[Node], deep: usize, up: Option<usize>, out: &mut Vec<Step>) {
            for n in v {
                let me = out.len();
                let flag = |bit: u32| n.get(b"PRCB").filter(|x| x.data.len() >= 8).is_some_and(|x| u32at(&x.data, 4) & bit != 0);
                out.push(Step {
                    deep, parent: up, kids: vec![],
                    branch: n.branch().then(|| n.kind()),
                    proc: n.get(b"PNAM").map(|x| zstr(&x.data)).unwrap_or_default(),
                    repeat: flag(1), wait_all: flag(2),
                    ends: n.get(b"FNAM").is_some_and(|x| x.data.iter().any(|b| *b != 0)),
                    inputs: n.subs.iter().filter(|x| x.sig == *b"PKC2").filter_map(|x| x.data.first().copied()).collect(),
                    conditions: n.subs.iter().filter(|x| x.sig == *b"CTDA").count(),
                });
                if let Some(p) = up { out[p].kids.push(me) }
                walk(&n.kids, deep + 1, Some(me), out);
            }
        }
        let mut out = vec![];
        walk(&self.body(pack)?.roots, 0, None, &mut out);
        Ok(out)
    }
    /// Входные значения пакета вместе с именами.
    pub fn pack_inputs(&self, pack: Key) -> Vec<Input> {
        let Ok(b) = self.body(pack) else { return vec![] };
        b.values.iter().map(|(v, i)| {
            let d = b.names.iter().find(|n| n.0 == *i).map(|n| &n.1);
            let get = |sig: &[u8; 4]| d.and_then(|d| d.iter().find(|x| x.sig == *sig));
            Input { index: *i, kind: v.first().map(|x| zstr(&x.data)).unwrap_or_default(), name: get(b"BNAM").map(|x| zstr(&x.data)).unwrap_or_default(), public: get(b"PNAM").is_some_and(|x| x.data.iter().any(|b| *b != 0)) }
        }).collect()
    }
    /// Процедуры, которые встречаются в шаблонах открытых плагинов: имя и где лежит образец — тот, у которого больше
    /// всего именованных входных значений.
    pub fn known_procs(&self) -> Vec<(String, Key, usize)> {
        let mut best: std::collections::BTreeMap<String, (usize, Key, usize)> = Default::default();
        // Деревья есть только у шаблонов (вид 19), а пакетов в игре тысячи: остальные отсеиваем по первому полю.
        let mut all: Vec<Key> = self.rows.par_iter().filter(|r| r.alive && r.sig == *b"PACK").map(|r| r.key).filter(|k| {
            let mut is = false;
            self.peek(*k, &mut |s, d| { is |= s == *b"PKDT" && d.get(4) == Some(&19); s != *b"PKDT" });
            is
        }).collect();
        all.sort_unstable();
        for k in all {
            let Ok(v) = self.steps(k) else { continue };
            let names = self.pack_inputs(k);
            for (i, s) in v.iter().enumerate().filter(|s| s.1.branch.is_none() && !s.1.proc.is_empty()) {
                let score = s.inputs.iter().filter(|x| names.iter().any(|n| n.index == **x && !n.name.is_empty())).count();
                let e = best.entry(s.proc.clone()).or_insert((score, k, i));
                if score > e.0 { *e = (score, k, i) }
            }
        }
        best.into_iter().map(|(n, (_, k, i))| (n, k, i)).collect()
    }
    /// Поправить дерево процедур. Возвращает номер шага, который после правки стоит выбрать.
    pub fn tweak(&mut self, pack: Key, t: &Tweak) -> Result<usize> {
        let known = if let Tweak::Proc(..) = t { self.known_procs() } else { vec![] };
        let what = match t { Tweak::Branch(..) => t!("новая ветвь"), Tweak::Proc(..) => t!("новая процедура"), Tweak::Remove(_) => t!("убрать шаг"), Tweak::Move(..) => t!("переставить шаг"), Tweak::Wrap(..) => t!("обернуть шаг"), _ => t!("шаг процедур") };
        self.txn(format!("{}: {what}", self.describe(pack)), None, |s| {
            s.ensure_active(pack)?;
            let r = s.active.records[&pack].clone();
            let mut b = Body::read(&r.subs()?)?;
            let into = |b: &mut Body, to: Option<usize>, i: usize, n: Node| -> Result<()> {
                let v = match to {
                    Some(p) => { let p = b.node(p)?; ensure!(p.branch(), t!("внутрь процедуры ничего не вложить: выберите ветвь")); &mut p.kids }
                    None => &mut b.roots,
                };
                let i = i.min(v.len());
                v.insert(i, n);
                Ok(())
            };
            // Номер шага, который стоит на этом месте.
            let number = |b: &mut Body, to: Option<usize>, i: usize| -> Result<usize> {
                Ok(match to { Some(p) => p + 1 + b.node(p)?.kids[..i].iter().map(Node::size).sum::<usize>(), None => b.roots[..i].iter().map(Node::size).sum() })
            };
            let last = |b: &mut Body, to: Option<usize>| -> Result<usize> { Ok(match to { Some(p) => b.node(p)?.kids.len(), None => b.roots.len() }) };
            let pick = match t {
                Tweak::Branch(to, kind) => {
                    ensure!(BRANCHES.contains(&kind.as_str()), tf!("неизвестный вид ветви «{kind}»"));
                    let i = last(&mut b, *to)?;
                    into(&mut b, *to, i, Node::new(kind))?;
                    number(&mut b, *to, i)?
                }
                Tweak::Proc(to, name) => {
                    let (_, from, step) = known.iter().find(|k| k.0 == *name).with_context(|| tf!("образца процедуры «{name}» в открытых плагинах нет"))?.clone();
                    // Образец — в нумерации активного плагина.
                    let src = *s.versions(from).last().unwrap();
                    let sample = Body::read(&s.import(from, src)?.subs()?)?;
                    // Импорт мог добавить мастера и сменить номера в самом пакете.
                    b = Body::read(&s.active.records[&pack].subs()?)?;
                    let mut n = { let mut x = sample.clone(); x.node(step)?.clone() };
                    n.subs.retain(|x| !matches!(&x.sig, b"CTDA" | b"CIS1" | b"CIS2"));
                    if let Some(c) = n.subs.iter_mut().find(|x| x.sig == *b"CITC") { c.data = vec![0; 4] }
                    let mut next = b.next.first().copied().unwrap_or(0).max(b.values.iter().map(|v| v.1 + 1).max().unwrap_or(0));
                    for x in n.subs.iter_mut().filter(|x| x.sig == *b"PKC2" && !x.data.is_empty()) {
                        let old = x.data[0];
                        let Some(v) = sample.values.iter().find(|v| v.1 == old) else { continue };
                        ensure!(next < 255, t!("у пакета слишком много входных значений"));
                        b.values.push((v.0.clone(), next));
                        let mut d = sample.names.iter().find(|d| d.0 == old).map_or_else(|| vec![Sub::new(b"UNAM", vec![0])], |d| d.1.clone());
                        d[0].data = vec![next];
                        b.names.push((next, d));
                        x.data = vec![next];
                        next += 1;
                    }
                    b.next = vec![next];
                    let i = last(&mut b, *to)?;
                    into(&mut b, *to, i, n)?;
                    number(&mut b, *to, i)?
                }
                Tweak::Remove(at) => {
                    let (v, i) = b.slot(*at).context(t!("такого шага нет"))?;
                    v.remove(i);
                    // Входные значения, которые больше никому не нужны, остаются: на них могут опираться готовые пакеты.
                    at.saturating_sub(1)
                }
                Tweak::Move(at, to, i) => {
                    let size = b.node(*at)?.size();
                    ensure!(to.is_none_or(|t| t < *at || t >= at + size), t!("шаг нельзя вложить в самого себя"));
                    let (v, from) = b.slot(*at).context(t!("такого шага нет"))?;
                    let n = v.remove(from);
                    // Номера шагов после вынутого сдвинулись.
                    let to = to.map(|t| if t > *at { t - size } else { t });
                    let same = last(&mut b, to)?;
                    let i = (*i).min(same);
                    into(&mut b, to, i, n)?;
                    number(&mut b, to, i)?
                }
                Tweak::Wrap(at, kind) => {
                    ensure!(BRANCHES.contains(&kind.as_str()), tf!("неизвестный вид ветви «{kind}»"));
                    let n = b.node(*at)?;
                    let inner = std::mem::replace(n, Node::new(kind));
                    n.kids.push(inner);
                    *at
                }
                Tweak::Kind(at, kind) => {
                    ensure!(BRANCHES.contains(&kind.as_str()), tf!("неизвестный вид ветви «{kind}»"));
                    let n = b.node(*at)?;
                    ensure!(n.branch(), t!("у процедуры нет вида ветви"));
                    n.subs.iter_mut().find(|x| x.sig == *b"ANAM").unwrap().data = zput(kind);
                    *at
                }
                Tweak::Repeat(at, on) | Tweak::WaitAll(at, on) => {
                    let bit = if matches!(t, Tweak::Repeat(..)) { 1 } else { 2 };
                    let x = b.node(*at)?.subs.iter_mut().find(|x| x.sig == *b"PRCB" && x.data.len() >= 8).context(t!("это не ветвь"))?;
                    x.data[4] = if *on { x.data[4] | bit } else { x.data[4] & !bit };
                    *at
                }
                Tweak::Ends(at, on) => {
                    let n = b.node(*at)?;
                    ensure!(!n.branch(), t!("завершить пакет может только процедура"));
                    let v = vec![*on as u8, 0, 0, 0];
                    match n.subs.iter_mut().find(|x| x.sig == *b"FNAM") {
                        Some(x) => x.data = v,
                        None => { let i = n.subs.iter().position(|x| x.sig == *b"PNAM").map_or(n.subs.len(), |i| i + 1); n.subs.insert(i, Sub::new(b"FNAM", v)) }
                    }
                    *at
                }
                Tweak::Use(at, i, v) => {
                    ensure!(b.values.iter().any(|x| x.1 == *v), t!("такого входного значения нет"));
                    b.node(*at)?.subs.iter_mut().filter(|x| x.sig == *b"PKC2").nth(*i).context(t!("у процедуры нет такого места"))?.data = vec![*v];
                    *at
                }
            };
            if let Some(c) = b.head.last_mut().filter(|x| x.data.len() >= 4) { c.data[..4].copy_from_slice(&(b.values.len() as u32).to_le_bytes()) }
            let r = s.active.records[&pack].clone();
            s.put(pack, Some(r.with_subs(&b.write())));
            Ok(pick)
        })
    }
    /// Разбирается ли пакет на части и собирается ли обратно без изменений.
    pub fn pack_round_trip(&self, pack: Key) -> Result<bool> {
        let p = *self.versions(pack).last().context(t!("запись не найдена"))?;
        let v = self.rec(pack, p).context(t!("запись не найдена"))?.subs()?;
        Ok(Body::read(&v)?.write() == v)
    }
}

/// Действие, которое перк добавляет при активации: надпись и код.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// Номер эффекта в перке.
    pub effect: usize,
    pub label: String,
    /// Выполнить сразу, без выбора; заменить обычное действие.
    pub now: bool,
    pub replace: bool,
    pub fragment: u16,
}
/// Сколько вкладок условий у точки входа перка: так у всех перков игры, где она встречается.
pub fn tabs(entry: i64) -> Option<u8> {
    Some(match entry {
        0 | 1 | 2 | 18 | 28 | 29 | 30 | 35 | 36 | 37 | 51 | 53 | 56 | 61 | 67 | 77 | 78 | 83 | 84 => 3,
        8 | 14 | 20 | 26 | 27 | 32 | 33 | 34 | 38 | 41 | 43 | 47 | 48 | 49 | 50 | 52 | 55 | 57 | 59 | 60 | 68 | 70 | 71 | 72 | 74 | 75 | 76 | 81 | 85..=91 => 2,
        5 | 21 | 22 | 39 | 40 | 54 | 58 | 63 | 65 | 66 | 69 | 73 | 80 | 82 => 1,
        _ => return None,
    })
}
/// Функция «Добавить действие активации» и точка входа «Activate».
const ADD_CHOICE: i64 = 9;
const ACTIVATE: i64 = 14;
impl Session {
    pub fn choices(&self, perk: Key) -> Vec<Choice> {
        let Ok((_, d)) = self.decode_winner(perk) else { return vec![] };
        let list = tree::find(&d.nodes, "Effects").map(|n| n.children.len()).unwrap_or(0);
        let int = |p: &str| match tree::find(&d.nodes, p).and_then(|n| n.val()) { Some(Val::Int(i)) => Some(*i), _ => None };
        (0..list).filter(|i| int(&format!("Effects[{i}].Effect.Function")) == Some(ADD_CHOICE)).map(|i| {
            let f = int(&format!("Effects[{i}].ScriptFlags.Flags")).unwrap_or(0);
            let label = match tree::find(&d.nodes, &format!("Effects[{i}].Button")).and_then(|n| n.val()) { Some(Val::Str(s)) => s.clone(), Some(Val::LStr(_, t)) => t.clone().unwrap_or_default(), _ => String::new() };
            Choice { effect: i, label, now: f & 1 != 0, replace: f & 2 != 0, fragment: int(&format!("Effects[{i}].ScriptFlags.FragmentIndex")).unwrap_or(0) as u16 }
        }).collect()
    }
    /// Номер, под которым у перка ещё нет кода.
    fn free_choice(&self, perk: Key) -> u16 {
        let code = self.fragments(perk).unwrap_or_default().into_iter().filter_map(|e| if let crate::fragments::Slot::Perk(n) = e.slot { Some(n) } else { None });
        code.chain(self.choices(perk).iter().map(|c| c.fragment)).max().map_or(0, |n| n + 1)
    }
    /// Новое действие при активации: эффект с надписью и свободным номером кода. Возвращает этот номер.
    pub fn add_choice(&mut self, perk: Key, label: &str) -> Result<u16> {
        ensure!(self.sig_of(perk) == Some(*b"PERK"), tf!("{}: это не перк", self.describe(perk)));
        let n = self.free_choice(perk);
        self.txn(tf!("{}: новое действие при активации", self.describe(perk)), None, |s| {
            s.ensure_active(perk)?;
            let i = tree::find(&s.decode_winner(perk)?.1.nodes, "Effects").map_or(0, |n| n.children.len());
            let p = |k: &str| format!("Effects[{i}].{k}");
            let int = |k: &str, v: i64| EOp::Set(p(k), EVal::Val(Val::Int(v)));
            s.apply_ops(perk, &[EOp::Add("Effects".into()), int("Header.Type", 2)])?;
            s.apply_ops(perk, &[int("Effect.EntryPoint", ACTIVATE), int("Effect.Function", ADD_CHOICE)])?;
            s.apply_ops(perk, &[EOp::Set(p("Button"), EVal::Val(Val::Str(label.into()))), int("ScriptFlags.FragmentIndex", n as i64)])
        })?;
        Ok(n)
    }
    /// Дать действию свой номер кода, если он совпал с чужим.
    pub fn split_choice(&mut self, perk: Key, effect: usize) -> Result<u16> {
        let n = self.free_choice(perk);
        self.edit(perk, &[EOp::Set(format!("Effects[{effect}].ScriptFlags.FragmentIndex"), EVal::Val(Val::Int(n as i64)))])?;
        Ok(n)
    }
}
