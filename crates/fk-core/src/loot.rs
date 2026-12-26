//! Что выпадет: списки уровней, сундуки, комплекты одежды, вещи и заклинания NPC. В CK это «Preview Calculated Result».
//!
//! CK показывает один случайный бросок. Здесь вероятности считаются точно, а бросок — рядом, для примера.
//! Правила — из описания CK и форума (в самой игре не проверены):
//! - без флагов выбирается одна запись из тех, чей уровень самый высокий, но не выше заданного;
//! - «со всех уровней» — одна из всех, что не выше заданного;
//! - «использовать все» отменяет оба выбора и выдаёт список целиком;
//! - «для каждого предмета в количестве» относится к самому списку: взятый N раз, он бросается N раз, иначе один бросок умножается на N;
//! - шанс пустоты действует на весь список; глобальная переменная важнее числа.
use crate::actor::{source, Got, TRAITS};
use crate::session::{Key, Session};
use crate::tree::{find, Val};
use crate::Sig;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::rc::Rc;

const INVENTORY: i64 = 1 << 8;
const SPELLS: i64 = 1 << 3;

/// Предмет: какова вероятность получить хотя бы один и сколько их в среднем.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    pub key: Key,
    pub chance: f64,
    pub mean: f64,
}
/// Часть ответа: у NPC их несколько — вещи, одежда, добыча, заклинания.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loot {
    pub title: &'static str,
    /// От частых к редким.
    pub shares: Vec<Share>,
    /// Вероятность не получить ничего.
    pub nothing: f64,
    /// Один случайный бросок.
    pub sample: Vec<(Key, u64)>,
}

struct List {
    none: f64,
    all: bool,
    each: bool,
    /// Подходящие записи и их количество.
    entries: Vec<(Key, u32)>,
}
/// Исход одного броска: вероятность, что предмета нет, и среднее число.
#[derive(Default)]
struct Odds {
    items: FxHashMap<Key, (f64, f64)>,
    nothing: f64,
}

pub struct Loots<'a> {
    s: &'a Session,
    level: i64,
    lists: FxHashMap<Key, Option<Rc<List>>>,
    odds: FxHashMap<Key, Rc<Odds>>,
    path: Vec<Key>,
    seed: u64,
    pub notes: Vec<String>,
}
fn number(v: Option<&Val>) -> i64 {
    if let Some(Val::Int(i)) = v { *i } else { 0 }
}
/// Содержимое списка: ссылка и число.
fn pairs(s: &Session, g: &Got, list: &str, item: &str, count: &str) -> Vec<(Key, i64, i64)> {
    let Some(n) = find(&g.d.nodes, list) else { return vec![] };
    n.children.iter().filter_map(|c| {
        let Some(Val::Form(f)) = find(&c.children, item)?.val() else { return None };
        Some((s.global(g.plugin, *f)?, number(find(&c.children, count).and_then(|n| n.val())), number(find(&c.children, "Entry.Level").and_then(|n| n.val()))))
    }).collect()
}
impl<'a> Loots<'a> {
    pub fn new(s: &'a Session, level: i64, seed: u64) -> Loots<'a> {
        Loots { s, level, lists: Default::default(), odds: Default::default(), path: vec![], seed: seed | 1, notes: vec![] }
    }
    fn list(&mut self, k: Key) -> Option<Rc<List>> {
        if let Some(l) = self.lists.get(&k) { return l.clone() }
        let l = self.read(k).map(Rc::new);
        self.lists.insert(k, l.clone());
        l
    }
    fn read(&mut self, k: Key) -> Option<List> {
        let item = match &self.s.sig_of(k)? { b"LVLI" => "Entry.Item", b"LVLN" => "Entry.Npc", b"LVSP" => "Entry.Spell", _ => return None };
        let g = Got::new(self.s, k)?;
        let flags = g.int("Flags");
        let mut v = pairs(self.s, &g, "Entries", item, "Entry.Count");
        let all = flags & 4 != 0;
        if !all {
            v.retain(|e| e.2 <= self.level);
            if flags & 1 == 0 {
                let top = v.iter().map(|e| e.2).max().unwrap_or(0);
                v.retain(|e| e.2 == top);
            }
        }
        let none = match g.form(self.s, "Global").and_then(|k| Got::new(self.s, k)) {
            Some(g) => match g.val("Value") { Some(Val::F32(x)) => *x as f64, _ => 0.0 },
            None => g.int("ChanceNone") as f64,
        };
        Some(List { none: (none / 100.0).clamp(0.0, 1.0), all, each: flags & 2 != 0, entries: v.into_iter().map(|e| (e.0, e.1.max(0) as u32)).collect() })
    }
    /// Один бросок списка. Предмет — список из самого себя.
    fn once(&mut self, k: Key) -> Rc<Odds> {
        if let Some(o) = self.odds.get(&k) { return o.clone() }
        let Some(l) = self.list(k) else {
            return Rc::new(Odds { items: [(k, (0.0, 1.0))].into_iter().collect(), nothing: 0.0 });
        };
        if self.path.contains(&k) {
            let t = tf!("{}: список содержит сам себя", self.s.describe(k));
            if !self.notes.contains(&t) { self.notes.push(t) }
            return Rc::new(Odds { items: Default::default(), nothing: 1.0 });
        }
        self.path.push(k);
        let mut o = Odds::default();
        let some = 1.0 - l.none;
        if l.all {
            let mut nothing = 1.0;
            for (e, n) in &l.entries {
                let (x, absent, mean) = self.many(*e, *n);
                nothing *= absent(x.nothing);
                for (i, (a, m)) in &x.items { let r = o.items.entry(*i).or_insert((1.0, 0.0)); r.0 *= absent(*a); r.1 += mean * m; }
            }
            o.items.values_mut().for_each(|r| *r = (l.none + some * r.0, some * r.1));
            o.nothing = l.none + some * nothing;
        } else {
            let p = some / l.entries.len().max(1) as f64;
            o.nothing = if l.entries.is_empty() { 1.0 } else { l.none };
            for (e, n) in &l.entries {
                let (x, absent, mean) = self.many(*e, *n);
                o.nothing += p * absent(x.nothing);
                for (i, (a, m)) in &x.items { let r = o.items.entry(*i).or_insert((1.0, 0.0)); r.0 -= p * (1.0 - absent(*a)); r.1 += p * mean * m; }
            }
        }
        self.path.pop();
        let o = Rc::new(o);
        // Внутри круга ответ зависит от места входа, поэтому запоминается только полный.
        if self.path.is_empty() || self.notes.is_empty() { self.odds.insert(k, o.clone()); }
        o
    }
    /// Список, взятый `n` раз: исход одного броска, как меняется вероятность «нет» и на что умножить среднее.
    fn many(&mut self, k: Key, n: u32) -> (Rc<Odds>, impl Fn(f64) -> f64, f64) {
        let each = self.list(k).is_some_and(|l| l.each);
        (self.once(k), move |a: f64| if n == 0 { 1.0 } else if each { a.powi(n as i32) } else { a }, n as f64)
    }
    fn dice(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }
    fn throw(&mut self, k: Key, n: u32, times: u64, out: &mut Vec<(Key, u64)>) {
        let Some(l) = self.list(k) else {
            if n > 0 { match out.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 += n as u64 * times, None => out.push((k, n as u64 * times)) } }
            return;
        };
        if self.path.contains(&k) || n == 0 { return }
        self.path.push(k);
        let (rolls, times) = if l.each { (n, times) } else { (1, times * n as u64) };
        for _ in 0..rolls {
            if self.dice() < l.none { continue }
            if l.all { for (e, m) in &l.entries { self.throw(*e, *m, times, out) } } else if !l.entries.is_empty() {
                let (e, m) = l.entries[((self.dice() * l.entries.len() as f64) as usize).min(l.entries.len() - 1)];
                self.throw(e, m, times, out);
            }
        }
        self.path.pop();
    }
    /// Несколько вещей сразу: каждая бросается сама по себе.
    pub fn of(&mut self, title: &'static str, from: &[(Key, u32)]) -> Loot {
        let mut all: FxHashMap<Key, (f64, f64)> = Default::default();
        let mut l = Loot { title, nothing: 1.0, ..Default::default() };
        for (k, n) in from {
            let (x, absent, mean) = self.many(*k, *n);
            l.nothing *= absent(x.nothing);
            for (i, (a, m)) in &x.items { let r = all.entry(*i).or_insert((1.0, 0.0)); r.0 *= absent(*a); r.1 += mean * m; }
            self.throw(*k, *n, 1, &mut l.sample);
        }
        l.shares = all.into_iter().map(|(key, (a, mean))| Share { key, chance: (1.0 - a).clamp(0.0, 1.0), mean }).filter(|x| x.mean > 0.0).collect();
        l.shares.sort_by(|a, b| b.chance.total_cmp(&a.chance).then(b.mean.total_cmp(&a.mean)).then(a.key.cmp(&b.key)));
        l
    }
}

impl Session {
    /// Что даст запись на этом уровне. Пусто — запись не из тех, что можно бросить.
    pub fn loot(&self, k: Key, level: i64, seed: u64) -> (Vec<Loot>, Vec<String>) {
        let mut l = Loots::new(self, level, seed);
        let mut notes = vec![];
        let stock = |g: &Got| -> Vec<(Key, u32)> { pairs(self, g, "Items", "Item.Item", "Item.Count").into_iter().map(|x| (x.0, x.1.max(0) as u32)).collect() };
        let v = match &self.sig_of(k).unwrap_or_default() {
            b"LVLI" | b"LVLN" | b"LVSP" => vec![l.of("", &[(k, 1)])],
            b"CONT" => Got::new(self, k).map_or(vec![], |g| vec![l.of("", &stock(&g))]),
            b"OTFT" => Got::new(self, k).map_or(vec![], |g| vec![l.of("", &g.forms(self, "Items", "").into_iter().map(|k| (k, 1)).collect::<Vec<_>>())]),
            b"NPC_" => {
                let mut v = vec![];
                if let Some(g) = source(self, k, INVENTORY, &mut notes) {
                    v.push(l.of(t!("Вещи"), &stock(&g)));
                    let wear = g.form(self, "DefaultOutfit").and_then(|o| Got::new(self, o)).map_or(vec![], |o| o.forms(self, "Items", ""));
                    v.push(l.of(t!("Одежда"), &wear.into_iter().map(|k| (k, 1)).collect::<Vec<_>>()));
                }
                // **[П]** Добыча при смерти берётся вместе с чертами: в CK она на той же вкладке.
                if let Some(d) = source(self, k, TRAITS, &mut notes).and_then(|g| g.form(self, "DeathItem")) { v.push(l.of(t!("Добыча при смерти"), &[(d, 1)])) }
                if let Some(g) = source(self, k, SPELLS, &mut notes) { v.push(l.of(t!("Заклинания"), &g.forms(self, "Spells", "").into_iter().map(|k| (k, 1)).collect::<Vec<_>>())) }
                v.retain(|l| !l.shares.is_empty());
                v
            }
            _ => vec![],
        };
        notes.extend(l.notes);
        notes.sort();
        notes.dedup();
        (v, notes)
    }
}

/// Что можно собрать в зоне: сундуки, жители и предметы, лежащие на виду. В CK это «Analyze Loot».
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Haul {
    pub cells: usize,
    /// Уровень с учётом границ зоны.
    pub level: i64,
    /// Откуда, сколько там мест и средняя цена всего.
    pub from: Vec<(&'static str, usize, f64)>,
    /// Предмет, сколько его в среднем и цена всех штук; от дорогих к дешёвым.
    pub items: Vec<(Key, f64, f64)>,
    pub value: f64,
    pub weight: f64,
}
const GOODS: [Sig; 12] = [*b"WEAP", *b"ARMO", *b"AMMO", *b"ALCH", *b"INGR", *b"BOOK", *b"MISC", *b"KEYM", *b"SLGM", *b"SCRL", *b"APPA", *b"LVLI"];

impl Session {
    /// Ячейки, отнесённые к этой зоне столкновений.
    pub fn zone_cells(&self, zone: Key) -> Vec<Key> {
        self.rows.par_iter().filter(|r| r.alive && r.sig == *b"CELL").filter(|r| {
            let mut own = None;
            let Some((p, _)) = self.peek(r.key, &mut |t, d| { if t == *b"XEZN" && d.len() >= 4 { own = Some(u32::from_le_bytes([d[0], d[1], d[2], d[3]])) } own.is_none() }) else { return false };
            own.and_then(|f| self.global(p, f)) == Some(zone)
        }).map(|r| r.key).collect()
    }
    /// Добыча зоны для игрока этого уровня. Считается то, что включено в начале игры.
    pub fn zone_loot(&self, zone: Key, level: i64) -> Haul {
        let cells = self.zone_cells(zone);
        let limit = |p: &str| Got::new(self, zone).map_or(0, |g| g.int(&format!("DATA.{p}")));
        let (low, high) = (limit("MinLevel"), limit("MaxLevel"));
        let level = level.max(low).min(if high > 0 { high.max(low) } else { i64::MAX });
        let map = self.map();
        let mut placed: Vec<crate::world::Placed> = cells.par_iter().flat_map_iter(|c| self.placed_in(*c)).collect();
        // Постоянные объекты внешнего мира лежат в общей ячейке: берём те, что стоят в клетках зоны.
        for w in &map.worlds {
            let mine: Vec<(i32, i32)> = w.grid.iter().filter(|(_, c)| cells.contains(c)).map(|x| *x.0).collect();
            if let (false, Some(h)) = (mine.is_empty(), w.home) { placed.extend(self.placed_in(h).into_iter().filter(|p| mine.contains(&p.spot.grid()))) }
        }
        let mut bases: FxHashMap<Key, u32> = Default::default();
        for p in placed.iter().filter(|p| !p.deleted() && self.starts_on(p)) {
            if let Some(b) = p.base { *bases.entry(b).or_default() += 1 }
        }
        // Каждая основа считается один раз и умножается на число мест.
        let all: Vec<(&'static str, u32, Vec<Share>)> = bases.into_par_iter().filter_map(|(b, n)| {
            let sig = self.sig_of(b)?;
            let (from, v) = match &sig {
                b"CONT" => (t!("Сундуки и ящики"), self.loot(b, level, 1).0),
                // Заклинания с собой не унести.
                b"NPC_" => (t!("Жители"), self.loot(b, level, 1).0.into_iter().filter(|l| l.title != t!("Заклинания")).collect()),
                s if GOODS.contains(s) => (t!("Лежит на виду"), vec![Loots::new(self, level, 1).of("", &[(b, 1)])]),
                _ => return None,
            };
            Some((from, n, v.into_iter().flat_map(|l| l.shares).collect()))
        }).collect();
        let mut h = Haul { cells: cells.len(), level, ..Default::default() };
        let mut items: FxHashMap<Key, f64> = Default::default();
        let mut worth: FxHashMap<Key, (f64, f64)> = Default::default();
        for from in [t!("Сундуки и ящики"), t!("Жители"), t!("Лежит на виду")] {
            let (mut n, mut sum) = (0, 0.0);
            for (_, k, v) in all.iter().filter(|x| x.0 == from) {
                n += *k as usize;
                for x in v {
                    let w = *worth.entry(x.key).or_insert_with(|| self.worth(x.key));
                    let count = x.mean * *k as f64;
                    *items.entry(x.key).or_default() += count;
                    sum += count * w.0;
                    h.weight += count * w.1;
                }
            }
            h.value += sum;
            h.from.push((from, n, sum));
        }
        h.items = items.into_iter().map(|(k, n)| (k, n, n * worth[&k].0)).collect();
        h.items.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.1.total_cmp(&a.1)).then(a.0.cmp(&b.0)));
        h
    }
}
