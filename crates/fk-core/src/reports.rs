//! Отчёты по записям: замки, кто где появится, ошибки ячеек. Те, что смотрят в файлы, — в `fk_model::census`.
use crate::plugin::cut;
use crate::session::*;
use crate::sig_str;
use crate::tree::{find, Val};
use crate::world::Placed;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// Чьи записи смотреть.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    /// Созданное и изменённое активным плагином.
    #[default]
    Mine,
    All,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: Option<Key>,
    pub cells: Vec<String>,
}
/// Таблица: заголовки и строки. Числа выравнивает и сортирует окно.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub head: Vec<&'static str>,
    pub lines: Vec<Line>,
}
impl Report {
    pub fn new(head: &[&'static str]) -> Report {
        Report { head: head.to_vec(), lines: vec![] }
    }
    /// Таблица с табуляцией — для Excel и поиска.
    pub fn text(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        std::iter::once(self.head.iter().map(|h| h.to_string()).collect::<Vec<_>>()).chain(self.lines.iter().map(|l| l.cells.clone())).map(|r| r.iter().map(|c| clean(c)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\r\n")
    }
}

impl Session {
    pub fn in_scope(&self, k: Key, scope: Scope) -> bool {
        scope == Scope::All || self.active.records.contains_key(&k)
    }
    /// Все размещённые объекты.
    pub fn all_placed(&self, scope: Scope) -> Vec<Placed> {
        let ours = |s: &crate::Sig| matches!(s, b"REFR" | b"ACHR");
        let mut keys: Vec<Key> = self.active.records.iter().filter(|x| ours(&x.1.h.sig)).map(|x| *x.0).collect();
        if scope == Scope::All { keys.extend(self.base.entries.iter().filter(|e| ours(&e.sig)).map(|e| e.key)) }
        keys.par_sort_unstable();
        keys.dedup();
        keys.into_par_iter().filter_map(|k| self.placed(k)).filter(|p| !p.deleted()).collect()
    }
    pub(crate) fn place_name(&self, p: &Placed) -> String {
        let cell = self.describe_nested(p.cell);
        match self.world_of(p.cell) { Some(w) => { let (x, y) = p.spot.grid(); format!("{} {x},{y}", self.row(w).map_or(String::new(), |r| r.edid.to_string())) } None => cell }
    }
    pub(crate) fn thing_name(&self, p: &Placed) -> String {
        let b = p.base.and_then(|b| self.row(b)).map_or(String::new(), |r| r.edid.to_string());
        if p.edid.is_empty() { b } else { format!("{} ({b})", p.edid) }
    }
    /// Все замки: где, у чего, какой и каким ключом открывается.
    pub fn locks(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Объект"), t!("Тип"), t!("Замок"), t!("Ключ")]);
        r.lines = self.all_placed(scope).into_par_iter().filter_map(|p| {
            let mut lock = None;
            let from = self.peek(p.key, &mut |s, d| { if s == *b"XLOC" && d.len() >= 9 { lock = Some((d[0], u32::from_le_bytes([d[4], d[5], d[6], d[7]]), d[8])) } lock.is_none() })?.0;
            let (level, key, flags) = lock?;
            let name = match level { 0..=1 => t!("новичок"), 2..=25 => t!("ученик"), 26..=50 => t!("адепт"), 51..=75 => t!("эксперт"), 76..=100 => t!("мастер"), 255 => t!("только ключом"), _ => "" };
            let level = if flags & 4 != 0 { tf!("{level} {name}, по уровню игрока") } else { format!("{level} {name}") };
            let sig = p.base.and_then(|b| self.sig_of(b)).map_or(String::new(), sig_str);
            Some(Line { key: Some(p.key), cells: vec![self.place_name(&p), self.thing_name(&p), sig, level, self.global(from, key).map_or(String::new(), |k| self.describe(k))] })
        }).collect();
        r.lines.sort_by(|a, b| (&a.cells[..2], a.key).cmp(&(&b.cells[..2], b.key)));
        r
    }
    /// Кто появится в каждой зоне столкновений для игрока этого уровня.
    pub fn spawns(&self, level: i64) -> Report {
        let mut r = Report::new(&[t!("Зона"), t!("Уровни зоны"), t!("Уровень зоны сейчас"), t!("Кого ставят"), t!("Мест"), t!("Уровни существ")]);
        let zones: Vec<Key> = self.rows.iter().filter(|r| r.alive && r.sig == *b"ECZN").map(|r| r.key).collect();
        // Зона объекта: своя или зона ячейки.
        let mut home: FxHashMap<Key, Key> = FxHashMap::default();
        for (c, z) in self.rows.par_iter().filter(|r| r.alive && r.sig == *b"CELL").filter_map(|r| Some((r.key, self.form_in(r.key, b"XEZN")?))).collect::<Vec<_>>() { home.insert(c, z); }
        let mut who: FxHashMap<(Key, Key), u32> = FxHashMap::default();
        let all: Vec<(Key, Key)> = self.all_placed(Scope::All).into_par_iter().filter(|p| self.sig_of(p.key) == Some(*b"ACHR") && !p.disabled()).filter_map(|p| {
            let cell = match self.world_of(p.cell) { Some(w) => self.grid_cell(w, p.spot.grid()).unwrap_or(p.cell), None => p.cell };
            Some((self.form_in(p.key, b"XEZN").or_else(|| home.get(&cell).copied())?, p.base?))
        }).collect();
        all.into_iter().for_each(|x| *who.entry(x).or_default() += 1);
        let mut v: Vec<((Key, Key), u32)> = who.into_iter().collect();
        v.sort_unstable();
        r.lines = v.into_par_iter().map(|((z, b), n)| {
            let (low, high) = self.zone_limits(z);
            let now = level.max(low).min(if high > 0 { high.max(low) } else { i64::MAX });
            let (a, c) = self.levels_of(b, now, 0);
            Line { key: Some(z), cells: vec![self.describe(z), format!("{low}–{}", if high > 0 { high.to_string() } else { "∞".into() }), now.to_string(), self.describe(b), n.to_string(), if a == c { a.to_string() } else { format!("{a}–{c}") }] }
        }).collect();
        let busy: rustc_hash::FxHashSet<Key> = r.lines.iter().filter_map(|l| l.key).collect();
        for z in zones.iter().filter(|z| !busy.contains(z)) {
            let (low, high) = self.zone_limits(*z);
            r.lines.push(Line { key: Some(*z), cells: vec![self.describe(*z), format!("{low}–{}", if high > 0 { high.to_string() } else { "∞".into() }), String::new(), t!("никого").into(), "0".into(), String::new()] });
        }
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    fn form_in(&self, k: Key, sig: &crate::Sig) -> Option<Key> {
        let mut f = None;
        let from = self.peek(k, &mut |s, d| { if s == *sig && d.len() >= 4 { f = Some(u32::from_le_bytes([d[0], d[1], d[2], d[3]])) } f.is_none() })?.0;
        self.global(from, f?)
    }
    fn zone_limits(&self, z: Key) -> (i64, i64) {
        let int = |p: &str| self.decode_winner(z).ok().and_then(|d| match find(&d.1.nodes, p)?.val()? { Val::Int(i) => Some(*i), _ => None }).unwrap_or(0);
        (int("DATA.MinLevel"), int("DATA.MaxLevel"))
    }
    /// От какого до какого уровня бывает этот NPC или тот, кого выберет список.
    fn levels_of(&self, k: Key, level: i64, deep: u8) -> (i64, i64) {
        let Ok((from, d)) = self.decode_winner(k) else { return (0, 0) };
        let int = |p: &str| match find(&d.nodes, p).and_then(|n| n.val()) { Some(Val::Int(i)) => *i, Some(Val::F32(f)) => *f as i64, _ => 0 };
        if self.sig_of(k) == Some(*b"LVLN") {
            let all = int("Flags") & 1 != 0;
            let mut v: Vec<(i64, Key)> = find(&d.nodes, "Entries").map_or(vec![], |n| n.children.iter().filter_map(|e| {
                let l = match find(&e.children, "Entry.Level").or_else(|| find(&e.children, "Data.Level")).and_then(|n| n.val()) { Some(Val::Int(i)) => *i, _ => 1 };
                let mut f = None;
                crate::tree::leaves(&e.children, &mut |_, n| if let (Some(Val::Form(x)), None) = (n.val(), f) { f = Some(*x) });
                Some((l, self.global(from, f?)?))
            }).filter(|e| e.0 <= level).collect());
            // Без пометки «со всех уровней» берутся только строки самого высокого подходящего.
            if let (false, Some(top)) = (all, v.iter().map(|e| e.0).max()) { v.retain(|e| e.0 == top) }
            return if deep > 12 { (0, 0) } else { v.iter().map(|e| self.levels_of(e.1, level, deep + 1)).filter(|x| x.1 > 0).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((0, 0)) };
        }
        // Уровень может брать шаблон.
        if int("Config.TemplateFlags") & 2 != 0 && deep <= 12 {
            if let Some(t) = self.form_in(k, b"TPLT") { return self.levels_of(t, level, deep + 1) }
        }
        if int("Config.Flags") & 128 == 0 { let l = int("Config.Level"); return (l, l) }
        // Не уровень, а доля уровня игрока.
        let part = match find(&d.nodes, "Config.Level").and_then(|n| n.val()) { Some(Val::Div(f)) => *f, _ => 1.0 };
        let (low, high) = (int("Config.MinLevel"), int("Config.MaxLevel"));
        let own = ((level as f64 * part) as i64).max(low).max(1);
        let own = if high > 0 { own.min(high.max(low)) } else { own };
        (own, own)
    }
    /// У каких вещей в сундуках, списках и у NPC записано состояние. Сто процентов — обычная вещь, больше — улучшенная.
    pub fn conditions(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Запись"), t!("Вещь"), t!("Состояние, %"), t!("Владелец")]);
        r.lines = self.rows.par_iter().filter(|x| x.alive && self.in_scope(x.key, scope)).flat_map_iter(|x| {
            let (mut v, mut item) = (vec![], None);
            let from = self.peek(x.key, &mut |s, d| {
                let form = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
                match &s {
                    b"CNTO" if d.len() >= 8 => item = Some(form(0)),
                    b"LVLO" if d.len() >= 12 => item = Some(form(4)),
                    b"COED" if d.len() >= 12 => if let Some(i) = item.take() { v.push((i, form(0), f32::from_bits(form(8)))) },
                    _ => {}
                }
                true
            }).map_or(0, |p| p.0);
            let name = |f: u32| self.global(from, f).map_or(String::new(), |k| self.describe(k));
            v.into_iter().map(|(i, owner, c)| Line { key: Some(x.key), cells: vec![self.describe(x.key), name(i), format!("{:.0}", c * 100.0), if owner == 0 { String::new() } else { name(owner) }] }).collect::<Vec<_>>()
        }).collect();
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    /// Что не так в ячейках: пропавшие основы, двойники, двери в никуда, объекты не в своей клетке.
    pub fn cell_faults(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Объект"), t!("Что не так")]);
        // Двойника видно только рядом с оригиналом, а он мог остаться в другом плагине.
        let near: Vec<Placed> = match scope {
            Scope::All => self.all_placed(Scope::All),
            Scope::Mine => { let mut c: Vec<Key> = self.all_placed(Scope::Mine).iter().map(|p| p.cell).collect(); c.sort_unstable(); c.dedup(); c.par_iter().flat_map_iter(|c| self.placed_in(*c)).filter(|p| !p.deleted()).collect() }
        };
        let mut twins: FxHashMap<(Key, Key, [i32; 7]), Vec<Key>> = FxHashMap::default();
        for p in near.iter().filter(|p| !p.disabled() && p.enable.is_none()) {
            let at: [i32; 7] = std::array::from_fn(|i| match i { 0..=2 => (p.spot.pos[i] * 2.0).round() as i32, 3..=5 => (p.spot.rot[i - 3] * 100.0).round() as i32, _ => (p.spot.scale * 100.0).round() as i32 });
            if let Some(b) = p.base { twins.entry((p.cell, b, at)).or_default().push(p.key) }
        }
        let twin: FxHashMap<Key, Key> = twins.into_values().filter(|v| v.len() > 1).flat_map(|mut v| { v.sort_unstable(); let f = v[0]; v.into_iter().skip(1).map(move |k| (k, f)).collect::<Vec<_>>() }).collect();
        r.lines = near.par_iter().filter(|p| self.in_scope(p.key, scope)).flat_map_iter(|p| {
            let mut v: Vec<String> = vec![];
            match p.base { None => v.push(t!("нет базового объекта").into()), Some(b) if self.sig_of(b).is_none() && !(key_plugin(b) == 0 && key_id(b) < 0x800) => v.push(tf!("базового объекта {} нет среди загруженных", self.form_id(b))), _ => {} }
            if let Some(o) = twin.get(&p.key) { v.push(tf!("двойник объекта {} на том же месте", self.form_id(*o))) }
            if p.spot.scale <= 0.0 { v.push(t!("размер ноль").into()) }
            if let Some((d, _)) = &p.door {
                match self.placed(*d) {
                    None => v.push(t!("дверь ведёт к объекту, которого нет").into()),
                    Some(o) if o.deleted() => v.push(t!("дверь ведёт к удалённой двери").into()),
                    Some(o) if o.door.as_ref().map(|x| x.0) != Some(p.key) => v.push(tf!("дверь {} не ведёт обратно", self.form_id(*d))),
                    _ => {}
                }
            }
            if let (Some(w), Some((Some(g), _))) = (self.world_of(p.cell), self.cell_at(p.cell)) {
                if !p.persistent() && p.spot.grid() != g { let (x, y) = p.spot.grid(); v.push(tf!("стоит в клетке {x},{y}, а записан в {},{} мира {}", g.0, g.1, self.describe(w))) }
            }
            v.into_iter().map(|t| Line { key: Some(p.key), cells: vec![self.place_name(p), self.thing_name(p), t] }).collect::<Vec<_>>()
        }).collect();
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    /// Проверка каждого загруженного плагина, а не только активного.
    pub fn faults_of_all(&self) -> Report {
        let mut r = Report::new(&[t!("Плагин"), t!("Важность"), t!("Запись"), t!("Что не так")]);
        let mut v: Vec<(u16, Issue)> = self.base.entries.par_iter().flat_map_iter(|e| self.faults(e.key, e.plugin).into_iter().map(|i| (e.plugin, i))).collect();
        v.extend(self.validate().into_iter().map(|i| (self.active.idx, i)));
        v.retain(|x| x.1.sev != Severity::Info);
        v.par_sort_by(|a, b| (a.0, a.1.sev, a.1.key).cmp(&(b.0, b.1.sev, b.1.key)));
        r.lines = v.into_par_iter().map(|(p, i)| Line { key: i.key, cells: vec![self.plugin(p).name.clone(), if i.sev == Severity::Error { t!("ошибка") } else { t!("внимание") }.into(), i.key.map_or(String::new(), |k| self.describe_nested(k)), i.text] }).collect();
        r
    }
    /// Пути к файлам, которые называет запись: (поле, путь). Модели, значки, текстуры.
    pub fn paths_in(&self, k: Key) -> Vec<(crate::Sig, String)> {
        let mut v = vec![];
        let sig = self.sig_of(k).unwrap_or_default();
        self.peek(k, &mut |s, d| {
            let ours = matches!(&s, b"MODL" | b"MOD2" | b"MOD3" | b"MOD4" | b"MOD5" | b"ICON" | b"MICO" | b"MIC2" | b"ICO2" | b"DMDL") || sig == *b"TXST" && s[..3] == *b"TX0";
            // У рецептов, квестов и прочих под теми же именами лежит другое: путь виден по расширению.
            if ours && d.len() > 4 { let t = crate::strings::decode(cut(d)); let l = t.to_lowercase(); if l.ends_with(".nif") || l.ends_with(".dds") { v.push((s, t)) } }
            true
        });
        v
    }
}
