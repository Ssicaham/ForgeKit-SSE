//! Одно действие сразу над многими размещёнными объектами. В CK это окно «Reference Batch Action».
use crate::schema::schema;
use crate::session::{EOp, EVal, Key, Session};
use crate::tree::{find, Val};
use crate::world::Spot;
use crate::Sig;
use anyhow::{ensure, Result};

/// Поле, в котором лежит одна ссылка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Owner,
    Zone,
    Persist,
    RefType,
    MultiBound,
    Emittance,
    Attach,
    Leveled,
    Light,
}
impl Slot {
    fn path(self) -> &'static str {
        match self {
            Slot::Owner => "Owner",
            Slot::Zone => "EncounterZone",
            Slot::Persist => "PersistLocation",
            Slot::RefType => "LocationRefType",
            Slot::MultiBound => "MultiBoundReference",
            Slot::Emittance => "Emittance",
            Slot::Attach => "AttachRef",
            Slot::Leveled => "LeveledItemBaseObject",
            Slot::Light => "BoundData.LightingTemplate",
        }
    }
    /// Какие записи сюда подходят; пусто — размещённый объект.
    pub fn sigs(self) -> Vec<Sig> {
        match self {
            Slot::Owner => vec![*b"NPC_", *b"FACT"],
            Slot::Zone => vec![*b"ECZN"],
            Slot::Persist => vec![*b"LCTN"],
            Slot::RefType => vec![*b"LCRT"],
            Slot::Emittance => vec![*b"LIGH", *b"REGN"],
            Slot::Leveled => vec![*b"LVLI"],
            Slot::Light => vec![*b"LGTM"],
            Slot::MultiBound | Slot::Attach => vec![],
        }
    }
}
/// Признак размещённого объекта. Номер бита зависит от вида базового объекта.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Отражается в обычной воде сам.
    AutoWater,
    /// Изначально отключён.
    Off,
    /// Не укладывать физикой при загрузке.
    Still,
    /// Не возрождать.
    Once,
    /// Скрыт с местной карты.
    OffMap,
}
impl Mark {
    /// `None` — у таких объектов этого признака нет, а бит может значить другое: у ламп девятый — «отбрасывает тени».
    pub fn bit(self, sig: Sig, base: Option<Sig>) -> Option<u8> {
        let (person, b) = (sig == *b"ACHR", base.unwrap_or(sig));
        // Навмеш у этих строится по объекту, и тридцатый бит занят им.
        let solid = matches!(&b, b"ACTI" | b"CONT" | b"MSTT" | b"SCOL" | b"STAT");
        match self {
            Mark::Off => Some(11),
            Mark::Still => Some(29),
            Mark::AutoWater => (!person).then_some(28),
            Mark::Once => (!person && !solid).then_some(30),
            Mark::OffMap if sig != *b"REFR" => None,
            Mark::OffMap => match &b { b"DOOR" => Some(6), b"ACTI" | b"STAT" | b"TREE" => Some(9), _ => None },
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Batch {
    /// Записать ссылку; `None` — убрать поле.
    Field(Slot, Option<Key>),
    Flag(Mark, bool),
    /// Отражается в этой воде; второе — ещё и преломляется.
    Reflect(Key, bool),
    /// Включается вместе с объектом или, наоборот, когда он выключен.
    Enable(Option<Key>, bool),
    /// Связь (Linked Ref) с этим объектом под ключевым словом; `None` — убрать связь с этим словом.
    Link(Option<Key>, Option<Key>),
    /// Активируется вместе с объектом, с задержкой из промежутка; `only` — только им.
    Activate { by: Key, delay: [f32; 2], only: bool },
    Script(String),
    /// Взять у другого объекта координаты и углы по отмеченным осям.
    Align { to: Key, pos: [bool; 3], turn: [bool; 3] },
    /// Новые EditorID: слово и номер по порядку.
    Names(String),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub changed: usize,
    /// Кого действие не касается: у этого вида объектов нет такого поля.
    pub skipped: usize,
}

impl Session {
    /// Выполнить действие над всеми объектами одной отменой. Ошибка хотя бы в одном отменяет всё.
    pub fn batch(&mut self, keys: &[Key], what: &Batch) -> Result<Outcome> {
        let target = match what {
            Batch::Reflect(k, _) | Batch::Enable(Some(k), _) | Batch::Link(Some(k), _) | Batch::Activate { by: k, .. } | Batch::Align { to: k, .. } => Some(*k),
            Batch::Field(s, Some(k)) if s.sigs().is_empty() => Some(*k),
            _ => None,
        };
        if let Some(t) = target {
            ensure!(self.placed(t).is_some(), t!("это не размещённый объект"));
        }
        // Сам на себя объект не ссылается: цель среди выбранных пропускается.
        let mine: Vec<Key> = keys.iter().copied().filter(|k| Some(*k) != target && self.fits(*k, what)).collect();
        let mut out = Outcome { changed: 0, skipped: keys.len() - mine.len() };
        if mine.is_empty() { return Ok(out) }
        if let Batch::Align { to, pos, turn } = what {
            let moves = self.aligned(&mine, *to, *pos, *turn);
            self.move_to(&moves)?;
            out.changed = moves.len();
            return Ok(out);
        }
        if let Batch::Names(w) = what { self.free_names(w, mine.len())?; }
        out.changed = self.txn(tf!("Действие над объектами ({})", mine.len()), None, |s| {
            for (i, k) in mine.iter().enumerate() { s.batch_one(*k, what, i)?; }
            Ok(mine.len())
        })?;
        Ok(out)
    }
    /// Есть ли у объекта то, что меняет действие. Проверяется до правки, чтобы не заводить лишних копий записей.
    fn fits(&self, k: Key, what: &Batch) -> bool {
        let (Some(sig), true) = (self.sig_of(k), self.placed(k).is_some()) else { return false };
        let has = |p: &str| schema().get(sig).is_some_and(|r| r.items.iter().any(|i| i.key() == p));
        match what {
            // Шаблон света бывает только у комнат, где этот раздел уже есть.
            Batch::Field(Slot::Light, _) => self.decode_winner(k).is_ok_and(|d| find(&d.1.nodes, "BoundData").is_some_and(|n| !n.children.is_empty())),
            Batch::Field(s, None) => self.has_field(k, s.path()),
            Batch::Field(s, _) => has(s.path()),
            Batch::Flag(m, on) => self.mark_bit(k, *m).is_some_and(|b| self.placed(k).is_some_and(|p| (p.flags >> b & 1 != 0) != *on)),
            Batch::Reflect(..) => has("ReflectedRefractedBy"),
            Batch::Enable(None, _) => self.placed(k).is_some_and(|p| p.enable.is_some()),
            Batch::Enable(..) => has("EnableParent"),
            Batch::Link(None, w) => self.placed(k).is_some_and(|p| p.links.iter().any(|l| l.0 == *w)),
            Batch::Link(..) => has("LinkedReferences"),
            Batch::Activate { .. } => has("ActivateParentRefs"),
            Batch::Script(n) => has("Scripts") && !self.scripts_of(k).iter().any(|s| s.eq_ignore_ascii_case(n)),
            Batch::Align { .. } => true,
            Batch::Names(_) => has("EditorID"),
        }
    }
    fn mark_bit(&self, k: Key, m: Mark) -> Option<u8> {
        m.bit(self.sig_of(k)?, self.placed(k)?.base.and_then(|b| self.sig_of(b)))
    }
    fn has_field(&self, k: Key, p: &str) -> bool {
        self.decode_winner(k).is_ok_and(|d| find(&d.1.nodes, p).is_some_and(|n| n.val().is_some()))
    }
    fn scripts_of(&self, k: Key) -> Vec<String> {
        let Ok((_, d)) = self.decode_winner(k) else { return vec![] };
        find(&d.nodes, "Scripts").map_or(vec![], |n| n.children.iter().filter(|c| c.key == "Script").map(|c| c.label.to_string()).collect())
    }
    fn aligned(&self, keys: &[Key], to: Key, pos: [bool; 3], turn: [bool; 3]) -> Vec<(Key, Spot)> {
        let Some(t) = self.placed(to).map(|p| p.spot) else { return vec![] };
        keys.iter().filter_map(|k| {
            let mut s = self.placed(*k)?.spot;
            for i in 0..3 {
                if pos[i] { s.pos[i] = t.pos[i] }
                if turn[i] { s.rot[i] = t.rot[i] }
            }
            Some((*k, s))
        }).collect()
    }
    /// Имена должны быть свободны: и среди записей, и среди размещённых объектов.
    fn free_names(&self, word: &str, n: usize) -> Result<()> {
        let taken: std::collections::HashSet<String> = self.named_refs().into_iter().map(|x| x.0.to_lowercase()).collect();
        for i in 0..n {
            let edid = batch_name(word, i);
            self.check_edid(&edid)?;
            ensure!(!taken.contains(&edid.to_lowercase()), tf!("EditorID «{edid}» уже занят"));
        }
        Ok(())
    }
    fn batch_one(&mut self, k: Key, what: &Batch, i: usize) -> Result<()> {
        let form = |p: String, k: Key| EOp::Set(p, EVal::Form(Some(k)));
        let int = |p: String, v: i64| EOp::Set(p, EVal::Val(Val::Int(v)));
        let ops = match what {
            Batch::Field(s, None) => vec![EOp::Remove(s.path().into())],
            Batch::Field(s, Some(f)) => {
                let set = form(s.path().into(), *f);
                if self.has_field(k, s.path()) { vec![set] } else { vec![EOp::Add(s.path().into()), set] }
            }
            Batch::Flag(m, on) => {
                let Some(bit) = self.mark_bit(k, *m) else { return Ok(()) };
                let mut r = (*self.ensure_active(k)?).clone();
                r.h.flags = if *on { r.h.flags | 1 << bit } else { r.h.flags & !(1 << bit) };
                self.put(k, Some(r));
                return Ok(());
            }
            Batch::Reflect(by, bend) => {
                let n = self.count(k, "ReflectedRefractedBy");
                vec![EOp::Add("ReflectedRefractedBy".into()), form(format!("ReflectedRefractedBy[{n}].Reference"), *by), int(format!("ReflectedRefractedBy[{n}].Type"), if *bend { 3 } else { 1 })]
            }
            Batch::Enable(None, _) => vec![EOp::Remove("EnableParent".into())],
            Batch::Enable(Some(p), not) => {
                let mut v = if self.placed(k).is_some_and(|p| p.enable.is_some()) { vec![] } else { vec![EOp::Add("EnableParent".into())] };
                v.extend([form("EnableParent.Reference".into(), *p), int("EnableParent.Flags".into(), *not as i64)]);
                v
            }
            Batch::Link(to, word) => {
                let have = self.placed(k).map_or(vec![], |p| p.links);
                let at = have.iter().position(|l| l.0 == *word);
                match (to, at) {
                    (None, Some(n)) => vec![EOp::Remove(format!("LinkedReferences[{n}]"))],
                    (None, None) => vec![],
                    (Some(t), at) => {
                        let n = at.unwrap_or(have.len());
                        let mut v = if at.is_none() { vec![EOp::Add("LinkedReferences".into())] } else { vec![] };
                        if let Some(w) = word { v.push(form(format!("LinkedReferences[{n}].KeywordRef"), *w)) }
                        v.push(form(format!("LinkedReferences[{n}].Ref"), *t));
                        v
                    }
                }
            }
            Batch::Activate { by, delay, only } => {
                let n = self.count(k, "ActivateParentRefs");
                // Задержка у каждого своя, но при повторе та же: по номеру записи.
                let t = (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32;
                let wait = delay[0] + (delay[1].max(delay[0]) - delay[0]) * t;
                let mut v = vec![EOp::Add("ActivateParentRefs".into()), form(format!("ActivateParentRefs[{n}].Reference"), *by), EOp::Set(format!("ActivateParentRefs[{n}].Delay"), EVal::Val(Val::F32(wait)))];
                if *only {
                    if !self.has_field(k, "ParentActivateOnly") { v.push(EOp::Add("ParentActivateOnly".into())) }
                    v.push(int("ParentActivateOnly".into(), 1));
                }
                v
            }
            Batch::Script(n) => vec![EOp::AddScript("Scripts".into(), n.clone())],
            Batch::Names(w) => {
                let mut v = if self.has_field(k, "EditorID") { vec![] } else { vec![EOp::Add("EditorID".into())] };
                v.push(EOp::Set("EditorID".into(), EVal::Val(Val::Str(batch_name(w, i)))));
                v
            }
            Batch::Align { .. } => return Ok(()),
        };
        self.apply_ops(k, &ops)
    }
    fn count(&self, k: Key, list: &str) -> usize {
        self.decode_winner(k).ok().and_then(|d| find(&d.1.nodes, list).map(|n| n.children.len())).unwrap_or(0)
    }
}
/// Имя объекта с этим порядковым номером.
pub fn batch_name(word: &str, i: usize) -> String {
    format!("{word}{:02}", i + 1)
}
