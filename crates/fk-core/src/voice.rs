//! Озвучка: как называется файл реплики и какие голоса её произносят.
//!
//! Оба правила выведены из файлов игры: имена — по 43 743 ответам, голоса — по 35 447 (`fk-audit voicecheck`).
use crate::plugin::*;
use crate::session::*;
use crate::Sig;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{Arc, Mutex};

/// Имя файла без расширения. Квест и тема входят целиком, если вместе не длиннее 25 знаков; иначе от квеста остаётся
/// 10 знаков, а от темы — сколько поместится.
pub fn stem(quest: &str, topic: &str, id: u32, number: i64) -> String {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let (mut q, mut t) = (quest.to_string(), topic.to_string());
    if q.chars().count() + t.chars().count() > 25 {
        q = cut(&q, 10);
        t = cut(&t, 25 - q.chars().count());
    }
    format!("{q}_{t}_{:08X}_{number}", id & 0xFF_FFFF)
}

/// Кто из людей (или какие голоса) подходит. Сначала все говорящие, затем по одному месту на каждый голос:
/// голос может быть назван в условии, а человека с ним ещё нет.
type Bits = Vec<u64>;
fn and(a: &mut Bits, b: &Bits) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a &= b);
}
fn or(a: &mut Bits, b: &Bits) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a |= b);
}
fn any(a: &Bits) -> bool {
    a.iter().any(|x| *x != 0)
}

#[derive(Clone, Copy)]
struct Cond {
    op: u8,
    value: f32,
    func: u16,
    p1: u32,
    p2: u32,
    run: u32,
    plugin: u16,
}
impl Cond {
    fn read(plugin: u16, d: &[u8]) -> Option<Cond> {
        (d.len() >= 28).then(|| Cond { op: d[0], value: f32::from_le_bytes(d[4..8].try_into().unwrap()), func: u16at(d, 8), p1: u32at(d, 12), p2: u32at(d, 16), run: u32at(d, 20), plugin })
    }
    /// Что даст сравнение, если функция вернёт `x`.
    fn holds(&self, x: f32) -> bool {
        match self.op >> 5 {
            0 => x == self.value,
            1 => x != self.value,
            2 => x > self.value,
            3 => x >= self.value,
            4 => x < self.value,
            5 => x <= self.value,
            _ => false,
        }
    }
    /// Проверяется сам говорящий, а значение — обычное число.
    fn plain(&self) -> bool {
        self.run == 0 && self.op & 0x14 == 0
    }
}
const GET_STAGE: u16 = 58;
const STAGE_DONE: u16 = 59;
const IS_CLASS: u16 = 68;
const IS_RACE: u16 = 69;
const IS_SEX: u16 = 70;
const IN_FACTION: u16 = 71;
const IS_ID: u16 = 72;
const FACTION_RANK: u16 = 73;
const IS_VOICE: u16 = 426;
const IS_ALIAS: u16 = 566;

#[derive(Default, Clone)]
struct Alias {
    id: i64,
    name: String,
    actor: Option<Key>,
    reference: Option<Key>,
    object: Option<Key>,
    voices: Option<Key>,
    outer: (Option<Key>, i64),
    conds: Vec<Cond>,
}
#[derive(Default)]
struct Quest {
    conds: Vec<Cond>,
    aliases: Vec<Alias>,
}
#[derive(Default, Clone)]
struct Person {
    flags: u32,
    /// Какие части берутся у шаблона.
    borrows: u16,
    template: Option<Key>,
    voice: Option<Key>,
    race: Option<Key>,
    class: Option<Key>,
    factions: Vec<(Key, i8)>,
}

/// Кто озвучивает реплику.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voices {
    /// Типы голосов по порядку имён.
    pub list: Vec<Key>,
    /// Люди, которые могут это сказать.
    pub people: Vec<Key>,
    /// Условия указывают на говорящего. Если нет, список пуст: сказать может кто угодно.
    pub known: bool,
}

/// Люди и голоса сборки. Строится один раз и годится, пока записи не менялись.
pub struct Cast {
    people: Vec<Key>,
    voices: Vec<Key>,
    at: FxHashMap<Key, usize>,
    /// Место голоса после людей.
    voice_at: FxHashMap<Key, usize>,
    by_voice: Vec<Bits>,
    data: FxHashMap<Key, Person>,
    lists: FxHashMap<Key, Vec<Key>>,
    levelled: FxHashMap<Key, Vec<Key>>,
    quests: FxHashMap<Key, Quest>,
    /// Тема → сцены, где она звучит, и алиасы говорящих.
    scenes: FxHashMap<Key, Vec<(Key, i64)>>,
    /// Голоса, которым разрешены реплики без указания говорящего.
    default: Bits,
    cache: Mutex<FxHashMap<(u16, u8, u32, u64), Option<Arc<Bits>>>>,
    pub revision: u64,
}

fn zstr(d: &[u8]) -> String {
    crate::strings::decode(cut(d))
}
fn i32at(d: &[u8]) -> i64 {
    if d.len() >= 4 { u32at(d, 0) as i32 as i64 } else { -1 }
}

impl Cast {
    pub fn new(s: &Session) -> Cast {
        use rayon::prelude::*;
        let of = |sigs: &[&Sig]| -> Vec<Key> { s.rows.iter().filter(|r| r.alive && sigs.contains(&&r.sig)).map(|r| r.key).collect() };
        let form = |p: u16, d: &[u8]| (d.len() >= 4).then(|| s.global(p, u32at(d, 0))).flatten();
        // Голос расы: мужской и женский, на случай если у NPC своего нет.
        let races: FxHashMap<Key, [Option<Key>; 2]> = of(&[b"RACE"]).into_iter().map(|k| (k, [None; 2])).map(|(k, mut v)| {
            let mut raw = vec![];
            if let Some((p, _)) = s.peek(k, &mut |t, d| { if t == *b"VTCK" { raw = d.to_vec() } t != *b"VTCK" }) {
                (0..2).for_each(|i| v[i] = raw.get(i * 4..i * 4 + 4).and_then(|d| form(p, d)));
            }
            (k, v)
        }).collect();
        let people = of(&[b"NPC_", b"TACT"]);
        let data: FxHashMap<Key, Person> = people.par_iter().map(|&k| {
            let mut x = Person::default();
            let mut raw: Vec<(Sig, Vec<u8>)> = vec![];
            let p = s.peek(k, &mut |t, d| { if matches!(&t, b"ACBS" | b"VTCK" | b"TPLT" | b"RNAM" | b"CNAM" | b"SNAM" | b"VNAM") { raw.push((t, d.to_vec())) } true }).map_or(0, |x| x.0);
            let talks = s.sig_of(k) == Some(*b"TACT");
            for (t, d) in &raw {
                match t {
                    b"ACBS" if d.len() >= 20 => (x.flags, x.borrows) = (u32at(d, 0), u16at(d, 18)),
                    b"VNAM" if talks => x.voice = form(p, d),
                    _ if talks => {}
                    b"VTCK" => x.voice = form(p, d),
                    b"TPLT" => x.template = form(p, d),
                    b"RNAM" => x.race = form(p, d),
                    b"CNAM" => x.class = form(p, d),
                    b"SNAM" if d.len() >= 5 => x.factions.extend(form(p, d).map(|f| (f, d[4] as i8))),
                    _ => {}
                }
            }
            if x.voice.is_none() {
                x.voice = x.race.and_then(|r| races.get(&r)).and_then(|v| v[(x.flags & 1) as usize]);
            }
            (k, x)
        }).collect();
        let entries = |sig: &Sig, sub: &Sig, at: usize| -> FxHashMap<Key, Vec<Key>> {
            of(&[sig]).into_par_iter().map(|k| {
                let mut v = vec![];
                let p = s.peek(k, &mut |t, d| { if t == *sub && d.len() >= at + 4 { v.push(u32at(d, at)) } true }).map_or(0, |x| x.0);
                (k, v.into_iter().filter_map(|f| s.global(p, f)).collect())
            }).collect()
        };
        let mut voices = of(&[b"VTYP"]);
        voices.sort_by_cached_key(|k| (s.row(*k).map(|r| r.edid.to_lowercase()), *k));
        let n = people.len();
        let len = (n + voices.len()).div_ceil(64);
        let mut c = Cast {
            at: people.iter().enumerate().map(|(i, k)| (*k, i)).collect(),
            voice_at: voices.iter().enumerate().map(|(i, k)| (*k, n + i)).collect(),
            by_voice: vec![], data, lists: entries(b"FLST", b"LNAM", 0), levelled: entries(b"LVLN", b"LVLO", 4),
            quests: of(&[b"QUST"]).into_par_iter().map(|k| (k, quest(s, k))).collect(),
            scenes: Default::default(), default: vec![0; len], cache: Default::default(), revision: s.revision, people, voices,
        };
        // Один NPC может получать голос из списка уровней: тогда голосов у него несколько.
        c.by_voice = c.voices.iter().map(|_| vec![0; len]).collect();
        for (i, k) in c.people.iter().enumerate() {
            for v in c.look(*k, 1, &|p| p.voice, 0) {
                if let Some(x) = v.and_then(|v| c.voice_at.get(&v)) { set(&mut c.by_voice[x - n], i) }
            }
        }
        for i in 0..c.voices.len() {
            set(&mut c.by_voice[i], n + i);
            let mut free = false;
            s.peek(c.voices[i], &mut |t, d| { free |= t == *b"DNAM" && d.first().is_some_and(|x| x & 1 != 0); true });
            if free { let b = c.by_voice[i].clone(); or(&mut c.default, &b) }
        }
        for (q, acts) in of(&[b"SCEN"]).into_par_iter().filter_map(|k| scene(s, k)).collect::<Vec<_>>() {
            for (topic, alias) in acts { c.scenes.entry(topic).or_default().push((q, alias)) }
        }
        c
    }

    /// Значение у NPC с учётом шаблонов: для списка уровней их несколько.
    fn look<T: Clone>(&self, k: Key, part: u16, f: &dyn Fn(&Person) -> T, deep: usize) -> Vec<T> {
        if deep > 6 { return vec![] }
        if let Some(l) = self.levelled.get(&k) { return l.iter().flat_map(|x| self.look(*x, part, f, deep + 1)).collect() }
        let Some(p) = self.data.get(&k) else { return vec![] };
        match p.template { Some(t) if p.borrows & part != 0 => self.look(t, part, f, deep + 1), _ => vec![f(p)] }
    }
    fn empty(&self) -> Bits {
        vec![0; self.default.len()]
    }
    fn every(&self) -> Bits {
        let mut v = vec![u64::MAX; self.default.len()];
        let n = self.people.len() + self.voices.len();
        if let (Some(l), true) = (v.last_mut(), n % 64 != 0) { *l = (1 << (n % 64)) - 1 }
        v
    }
    fn who(&self, mut f: impl FnMut(Key) -> bool) -> Bits {
        let mut b = self.empty();
        self.people.iter().enumerate().filter(|(_, k)| f(**k)).for_each(|(i, _)| set(&mut b, i));
        b
    }
    /// Люди и голоса, на которые указывает запись: NPC, список уровней, тип голоса, список форм.
    fn named(&self, k: Key, out: &mut Bits, deep: usize) -> bool {
        if deep > 6 { return false }
        if let Some(i) = self.at.get(&k) { set(out, *i); return true }
        if let Some(i) = self.voice_at.get(&k) { or(out, &self.by_voice[i - self.people.len()]); return true }
        let Some(l) = self.lists.get(&k).or_else(|| self.levelled.get(&k)) else { return false };
        l.iter().fold(false, |a, x| self.named(*x, out, deep + 1) | a)
    }
    /// Кто может оказаться в алиасе. `None` — неизвестно. `soft` — не верить принадлежности к фракциям: её раздают квесты.
    fn alias(&self, s: &Session, q: Key, id: i64, soft: bool, deep: usize) -> Option<Bits> {
        let a = self.quests.get(&q)?.aliases.iter().find(|a| a.id == id)?;
        let (mut b, mut known) = (self.empty(), false);
        for k in [a.actor, a.object, a.voices].into_iter().flatten() { known |= self.named(k, &mut b, 0) }
        if let Some(r) = a.reference {
            let mut base = None;
            let p = s.peek(r, &mut |t, d| { if t == *b"NAME" && d.len() >= 4 { base = Some(u32at(d, 0)) } base.is_none() }).map_or(0, |x| x.0);
            if let Some(k) = base.and_then(|f| s.global(p, f)) { known |= self.named(k, &mut b, 0) }
        }
        if let (Some(o), i, true) = (a.outer.0, a.outer.1, deep < 4) {
            if let Some(x) = self.alias(s, o, i, soft, deep + 1) { or(&mut b, &x); known = true }
        }
        if !known && !a.conds.is_empty() {
            let mut m = self.every();
            if self.narrow(s, &a.conds, q, soft, &mut m) && any(&m) && self.points(s, &a.conds, q, soft) { (b, known) = (m, true) }
        }
        known.then_some(b)
    }
    /// Кто проходит условие; `None` — от говорящего оно не зависит или ответ известен только в игре.
    fn one(&self, s: &Session, c: &Cond, q: Key) -> Option<Arc<Bits>> {
        if !c.plain() || !matches!(c.func, IS_CLASS | IS_RACE | IS_SEX | IN_FACTION | IS_ID | FACTION_RANK | IS_VOICE | IS_ALIAS) { return None }
        let target = s.global(c.plugin, c.p1);
        let id = match c.func { IS_SEX => c.p1 as u64, IS_ALIAS => c.p1 as u64 | q.rotate_left(24), _ => target? };
        let key = (c.func, c.op >> 5, c.value.to_bits(), id);
        if let Some(x) = self.cache.lock().unwrap().get(&key) { return x.clone() }
        let r = self.solve(s, c, q, target).map(Arc::new);
        self.cache.lock().unwrap().insert(key, r.clone());
        r
    }
    fn solve(&self, s: &Session, c: &Cond, q: Key, target: Option<Key>) -> Option<Bits> {
        if c.func == FACTION_RANK {
            let t = target?;
            let mut b = self.who(|k| self.look(k, 4, &|p| p.factions.iter().find(|x| x.0 == t).map_or(-2, |x| x.1), 0).into_iter().any(|r| c.holds(r as f32)));
            if c.holds(-2.0) { (0..self.voices.len()).for_each(|i| set(&mut b, self.people.len() + i)) }
            return Some(b);
        }
        let yes = match c.func {
            IS_ID => { let mut b = self.empty(); if !self.at.contains_key(&target?) { return None } set(&mut b, self.at[&target?]); b }
            IS_VOICE => { let mut b = self.empty(); self.named(target?, &mut b, 0); b }
            IS_RACE => self.who(|k| self.look(k, 1, &|p| p.race, 0).contains(&target)),
            IS_SEX => self.who(|k| self.look(k, 1, &|p| p.flags & 1, 0).contains(&c.p1)),
            IS_CLASS => self.who(|k| self.look(k, 2, &|p| p.class, 0).contains(&target)),
            IN_FACTION => self.who(|k| self.look(k, 4, &|p| p.factions.iter().any(|x| Some(x.0) == target && x.1 >= 0), 0).contains(&true)),
            _ => self.alias(s, q, c.p1 as i64, false, 0).or_else(|| self.alias(s, q, c.p1 as i64, true, 0))?,
        };
        Some(match (c.holds(1.0), c.holds(0.0)) {
            (true, true) => self.every(),
            (true, false) => yes,
            (false, true) => { let mut e = self.every(); e.iter_mut().zip(&yes).for_each(|(a, b)| *a &= !b); e }
            _ => self.empty(),
        })
    }
    /// Оставить тех, кто проходит все условия списка. Возвращает, сузился ли выбор.
    fn narrow(&self, s: &Session, list: &[Cond], q: Key, soft: bool, m: &mut Bits) -> bool {
        let mut known = false;
        for g in groups(list) {
            let mut b = self.empty();
            // Одно неизвестное условие в группе «или» — и подходит любой.
            let all = g.iter().all(|c| match if soft && loose(c) { None } else { self.one(s, c, q) } { Some(x) => { or(&mut b, &x); true } None => false });
            if all { and(m, &b); known |= b != self.every() }
        }
        known
    }
    /// Есть группа, которая прямо называет говорящего, а не исключает кого-то.
    fn points(&self, s: &Session, list: &[Cond], q: Key, soft: bool) -> bool {
        groups(list).any(|g| g.iter().all(|c| c.func != IS_SEX && c.holds(1.0) && !c.holds(0.0) && !(soft && loose(c)) && self.one(s, c, q).is_some()))
    }

    /// Кто произносит реплику. Условия, которых без игры не проверить, считаются выполненными.
    pub fn voices(&self, s: &Session, info: Key) -> Voices {
        let mut own = vec![];
        let mut speaker = None;
        let Some((p, _)) = s.peek(info, &mut |t, d| {
            match &t { b"CTDA" => own.push(d.to_vec()), b"ANAM" if d.len() >= 4 => speaker = Some(u32at(d, 0)), _ => {} }
            true
        }) else { return Voices::default() };
        let own: Vec<Cond> = own.iter().filter_map(|d| Cond::read(p, d)).collect();
        let speaker = speaker.and_then(|f| s.global(p, f));
        let topic = s.parent(info).map(|x| x.0);
        let q = topic.and_then(|t| quest_of_topic(s, t)).unwrap_or_default();
        let empty = vec![];
        let lists = [&own, self.quests.get(&q).map_or(&empty, |x| &x.conds)];
        let scenes = topic.and_then(|t| self.scenes.get(&t));
        // Фракции раздают и квесты во время игры, поэтому сначала верим им, а если никто не подошёл — нет.
        for (alias, soft) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut m = self.every();
            let mut known = false;
            if let Some(v) = scenes {
                let mut b = self.empty();
                v.iter().filter_map(|(q, a)| self.alias(s, *q, *a, alias, 0)).for_each(|x| or(&mut b, &x));
                if any(&b) { and(&mut m, &b); known = true }
            }
            if let Some(i) = speaker.and_then(|k| self.at.get(&k)) { let mut b = self.empty(); set(&mut b, *i); and(&mut m, &b); known = true }
            let given = known;
            for l in lists { known |= self.narrow(s, l, q, soft, &mut m) }
            if !known || !any(&m) { continue }
            if !given && !lists.iter().any(|l| self.points(s, l, q, soft)) { and(&mut m, &self.default) }
            let list: Vec<Key> = self.voices.iter().zip(&self.by_voice).filter(|(_, b)| b.iter().zip(&m).any(|(a, b)| a & b != 0)).map(|x| *x.0).collect();
            let people = self.people.iter().enumerate().filter(|(i, _)| m[i / 64] >> (i % 64) & 1 != 0).map(|x| *x.1).collect();
            return Voices { list, people, known: true };
        }
        Voices::default()
    }
    /// Голоса NPC: несколько, если внешность берётся из списка уровней.
    pub fn of(&self, npc: Key) -> Vec<Key> {
        let mut v: Vec<Key> = self.look(npc, 1, &|p| p.voice, 0).into_iter().flatten().collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    pub fn all(&self) -> &[Key] {
        &self.voices
    }
    /// Имя алиаса, который произносит тему в сцене.
    pub fn scene_speakers(&self, topic: Key) -> Vec<(Key, i64, String)> {
        self.scenes.get(&topic).into_iter().flatten().map(|(q, a)| (*q, *a, self.quests.get(q).and_then(|x| x.aliases.iter().find(|x| x.id == *a)).map(|x| x.name.clone()).unwrap_or_default())).collect()
    }
}
fn set(b: &mut Bits, i: usize) {
    b[i / 64] |= 1 << (i % 64);
}
fn loose(c: &Cond) -> bool {
    matches!(c.func, IN_FACTION | FACTION_RANK)
}
/// Условия, связанные «или», идут вместе.
fn groups(list: &[Cond]) -> impl Iterator<Item = &[Cond]> {
    list.split_inclusive(|c| c.op & 1 == 0)
}
impl Session {
    /// Мешает ли стадия квеста прозвучать реплике: условие, которое на этой стадии точно не выполнено.
    /// Остальные условия без игры не проверить, они считаются выполненными. **[П]** Стадии идут по возрастанию:
    /// те, что больше нынешней, ещё не пройдены, а про меньшие ничего не утверждается — их могли пропустить.
    pub fn blocked_at(&self, info: Key, quest: Key, stage: i64) -> Option<String> {
        let mut own = vec![];
        let (p, _) = self.peek(info, &mut |t, d| { if t == *b"CTDA" { own.push(d.to_vec()) } true })?;
        let list: Vec<Cond> = own.iter().filter_map(|d| Cond::read(p, d)).collect();
        let know = |c: &Cond| {
            // Значение из глобальной переменной неизвестно.
            if c.op & 4 != 0 || self.global(p, c.p1) != Some(quest) { return None }
            match c.func {
                GET_STAGE => Some(c.holds(stage as f32)),
                STAGE_DONE if c.p2 as i64 == stage => Some(c.holds(1.0)),
                STAGE_DONE if c.p2 as i64 > stage => Some(c.holds(0.0)),
                _ => None,
            }
        };
        let show = |c: &Cond| format!("{} {} {}", if c.func == GET_STAGE { "GetStage".to_string() } else { format!("GetStageDone {}", c.p2) }, ["=", "≠", ">", "≥", "<", "≤"].get((c.op >> 5) as usize).unwrap_or(&"?"), c.value);
        let bad = groups(&list).find(|g| g.iter().all(|c| know(c) == Some(false)))?;
        Some(bad.iter().map(show).collect::<Vec<_>>().join(" / "))
    }
}
pub fn quest_of_topic(s: &Session, topic: Key) -> Option<Key> {
    let mut q = None;
    let (p, _) = s.peek(topic, &mut |t, d| { if t == *b"QNAM" && d.len() >= 4 { q = Some(u32at(d, 0)) } q.is_none() })?;
    s.global(p, q?)
}
fn quest(s: &Session, k: Key) -> Quest {
    let mut subs: Vec<(Sig, Vec<u8>)> = vec![];
    let Some((p, _)) = s.peek(k, &mut |t, d| {
        if matches!(&t, b"NEXT" | b"CTDA" | b"ALST" | b"ALLS" | b"ALED" | b"ALID" | b"ALUA" | b"ALFR" | b"ALCO" | b"VTCK" | b"ALEQ" | b"ALEA") { subs.push((t, d.to_vec())) }
        true
    }) else { return Quest::default() };
    let form = |d: &[u8]| (d.len() >= 4).then(|| s.global(p, u32at(d, 0))).flatten();
    let mut q = Quest::default();
    let (mut start, mut cur) = (true, None::<Alias>);
    for (t, d) in &subs {
        match (t, &mut cur) {
            (b"NEXT", _) => start = false,
            (b"ALST" | b"ALLS", c) => { start = false; q.aliases.extend(c.take()); *c = Some(Alias { id: i32at(d), outer: (None, -1), ..Default::default() }) }
            (b"ALED", c) => q.aliases.extend(c.take()),
            (b"CTDA", Some(a)) => a.conds.extend(Cond::read(p, d)),
            (b"CTDA", None) if start => q.conds.extend(Cond::read(p, d)),
            (b"ALID", Some(a)) => a.name = zstr(d),
            (b"ALUA", Some(a)) => a.actor = form(d),
            (b"ALFR", Some(a)) => a.reference = form(d),
            (b"ALCO", Some(a)) => a.object = form(d),
            (b"VTCK", Some(a)) => a.voices = form(d),
            (b"ALEQ", Some(a)) => a.outer.0 = form(d),
            (b"ALEA", Some(a)) => a.outer.1 = i32at(d),
            _ => {}
        }
    }
    q.aliases.extend(cur);
    q
}
/// Квест сцены, её темы и алиасы, которые их произносят.
fn scene(s: &Session, k: Key) -> Option<(Key, Vec<(Key, i64)>)> {
    let (mut quest, mut acts) = (None, vec![]);
    let mut cur: Option<(bool, i64)> = None;
    let (p, _) = s.peek(k, &mut |t, d| {
        match &t {
            // Действие: вид занимает два байта; такая же пустая подзапись его закрывает.
            b"ANAM" => cur = (d.len() == 2).then(|| (u16at(d, 0) == 0, -1)),
            b"ALID" => if let Some(c) = &mut cur { c.1 = i32at(d) },
            b"DATA" if d.len() == 4 => if let Some((true, a)) = cur { acts.push((u32at(d, 0), a)) },
            // Последняя: у пакетов внутри действий подзапись с тем же именем.
            b"PNAM" if d.len() >= 4 => quest = Some(u32at(d, 0)),
            _ => {}
        }
        true
    })?;
    Some((s.global(p, quest?)?, acts.into_iter().filter_map(|(t, a)| Some((s.global(p, t)?, a))).collect()))
}

/// Один ответ реплики: единица озвучки.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub info: Key,
    pub topic: Key,
    pub quest: Option<Key>,
    /// Место в списке `Responses` и номер в имени файла.
    pub at: usize,
    pub number: i64,
    pub emotion: i64,
    pub force: i64,
    pub text: String,
    pub notes: String,
    /// Фраза игрока: своя у реплики или имя темы.
    pub prompt: String,
    pub stem: String,
}
/// Сколько бывает эмоций и как их называет CK.
pub const EMOTIONS: [&str; 8] = ["Neutral", "Anger", "Disgust", "Fear", "Sad", "Happy", "Surprise", "Puzzled"];

impl Session {
    /// Ответы реплики. У реплики с общей (`Share Response Data`) своих нет: они у той, на которую она ссылается.
    pub fn lines(&self, info: Key) -> Vec<Line> {
        use crate::tree::{find, Val};
        let Some((topic, _)) = self.parent(info) else { return vec![] };
        let Ok((_, d)) = self.decode_winner(info) else { return vec![] };
        let list = find(&d.nodes, "Responses").map(|n| n.children.as_slice()).unwrap_or_default();
        if list.is_empty() { return vec![] }
        let quest = quest_of_topic(self, topic);
        let edid = |k: Option<Key>| k.and_then(|k| self.row(k)).map(|r| r.edid.to_string()).unwrap_or_default();
        let (qe, te) = (edid(quest), edid(Some(topic)));
        let text = |n: &[crate::tree::Node], p: &str| find(n, p).and_then(|n| n.val()).and_then(crate::quest::text).unwrap_or_default();
        let int = |n: &[crate::tree::Node], p: &str| if let Some(Val::Int(i)) = find(n, p).and_then(|n| n.val()) { *i } else { 0 };
        let own = text(&d.nodes, "Prompt");
        let prompt = if own.is_empty() { self.text_at(topic, "Name") } else { own };
        list.iter().enumerate().map(|(at, r)| {
            let c = &r.children;
            let number = int(c, "ResponseData.ResponseNumber");
            Line { info, topic, quest, at, number, emotion: int(c, "ResponseData.EmotionType"), force: int(c, "ResponseData.EmotionValue"), text: text(c, "ResponseText"), notes: text(c, "ScriptNotes"), prompt: prompt.clone(), stem: stem(&qe, &te, key_id(info), number) }
        }).collect()
    }
    /// Папка озвучки этой реплики для одного голоса, от `Data`.
    pub fn voice_dir(&self, info: Key, voice: Key) -> String {
        format!("Sound\\Voice\\{}\\{}", self.plugin(key_plugin(info)).name, self.row(voice).map_or("", |r| &*r.edid))
    }
    /// Все реплики сборки; `only` — одного квеста.
    pub fn infos(&self, only: Option<&FxHashSet<Key>>) -> Vec<Key> {
        let mut v: Vec<Key> = self.rows.iter().filter(|r| r.alive && r.sig == *b"DIAL" && only.is_none_or(|q| quest_of_topic(self, r.key).is_some_and(|k| q.contains(&k)))).flat_map(|r| self.ordered_infos(r.key)).collect();
        let mut seen = FxHashSet::default();
        v.retain(|k| seen.insert(*k));
        v
    }
}
