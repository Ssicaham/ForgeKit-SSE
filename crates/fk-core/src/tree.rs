//! Разбор записи по схеме в дерево полей. Каждый узел знает своё место в байтах.
use crate::plugin::{cut, u16at, u32at, Sub};
use crate::schema::{schema, Decider, Field, Int, Item, RecordDef, Ty};
use crate::strings::decode;
use crate::Sig;
use std::borrow::Cow;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    None,
    Int(i64),
    F32(f32),
    /// Значение с делителем (например, защита брони ×100).
    Div(f64),
    Str(String),
    /// Строка локализованного плагина: номер и найденный текст.
    LStr(u32, Option<String>),
    /// FormID в нумерации своего плагина.
    Form(u32),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loc {
    /// Подзапись; для списков и отсутствующих полей — точка вставки.
    pub sub: usize,
    /// Конец диапазона подзаписей (не включая).
    pub sub_end: usize,
    pub off: usize,
    pub len: usize,
}

/// Признак массива постоянной длины в `Kind::Array`: добавлять и удалять нельзя.
pub const FIXED: u8 = 255;

#[derive(Debug, Clone)]
pub enum Kind {
    Leaf(&'static Ty, Val),
    Struct,
    /// Массив внутри подзаписи; число — размер счётчика впереди (0, 2 или 4 байта).
    Array(&'static Ty, u8),
    /// Список повторяющихся подзаписей.
    List(&'static Item),
    /// Элемент списка из нескольких подзаписей.
    Elem,
    Missing(&'static Item),
    /// Часть блока скриптов, в которую можно добавлять; смещение её счётчика в подзаписи.
    Vm(Vm, usize),
    /// Не описано схемой: сохраняется как есть.
    Opaque(Sig),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Vm {
    /// Список скриптов (счётчик u16).
    Scripts,
    /// Скрипт: список свойств (счётчик u16).
    Script,
    /// Свойство-массив (счётчик u32) и тип его элемента.
    Array(u8),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub key: &'static str,
    pub label: Cow<'static, str>,
    pub kind: Kind,
    pub loc: Loc,
    pub children: Vec<Node>,
    /// Необязательная подзапись, которую можно удалить целиком.
    pub optional: bool,
    /// Полный отрезок элемента блока скриптов вместе с именем и типом.
    pub extent: Option<(usize, usize)>,
}
impl Node {
    pub fn val(&self) -> Option<&Val> {
        match &self.kind {
            Kind::Leaf(_, v) => Some(v),
            _ => None,
        }
    }
}

pub struct Cx<'a> {
    pub localized: bool,
    pub text: &'a (dyn Fn(u32) -> Option<String> + Sync),
    /// Версия формы записи.
    pub version: u16,
    pub sig_of: &'a (dyn Fn(u32) -> Option<Sig> + Sync),
}
impl Cx<'_> {
    pub fn plain() -> Cx<'static> {
        Cx { localized: false, text: &|_| None, version: 44, sig_of: &|_| None }
    }
}

/// Результат сопоставления подзаписей одному уровню схемы.
#[derive(Debug, Default)]
pub struct Level {
    pub items: Vec<ItemMatch>,
    pub opaque: Vec<usize>,
}
#[derive(Debug, Default)]
pub struct ItemMatch {
    pub count_sub: Option<usize>,
    pub inst: Vec<(Range<usize>, Level)>,
}
impl Level {
    /// Куда вставлять подзапись элемента `i`, если его сейчас нет.
    pub fn insert_at(&self, i: usize, start: usize) -> usize {
        self.items[..i]
            .iter()
            .flat_map(|m| m.inst.iter().map(|x| x.0.end).chain(m.count_sub.map(|c| c + 1)))
            .max()
            .unwrap_or(start)
            .max(start)
    }
}

/// Жадное сопоставление. Верхний уровень терпит любой порядок; внутри групп порядок важен:
/// одна и та же сигнатура может открывать и закрывать группу (HNAM, ANAM, NEXT).
/// `any` — группа без порядка (модель, иконка).
pub fn match_level(items: &'static [Item], subs: &[Sub], mut pos: usize, top: bool, any: bool) -> (Level, usize) {
    let mut lv = Level { items: items.iter().map(|_| ItemMatch::default()).collect(), opaque: vec![] };
    let mut cur = 0;
    while pos < subs.len() {
        let sig = subs[pos].sig;
        let fits = |i: usize, lv: &Level| {
            let it = &items[i];
            if it.count().is_some_and(|c| c.0 == sig) && lv.items[i].count_sub.is_none() {
                return true;
            }
            it.starts(sig) && (matches!(it, Item::Repeat { .. }) || lv.items[i].inst.is_empty())
        };
        let back = if top || any { 0..cur.min(items.len()) } else { 0..0 };
        let hit = (cur..items.len()).chain(back).find(|&i| fits(i, &lv));
        let Some(i) = hit else {
            if !top {
                return (lv, pos);
            }
            lv.opaque.push(pos);
            pos += 1;
            continue;
        };
        cur = i;
        if !items[i].starts(sig) {
            lv.items[i].count_sub = Some(pos);
            pos += 1;
            continue;
        }
        match &items[i] {
            Item::Sub { .. } => {
                lv.items[i].inst.push((pos..pos + 1, Level::default()));
                pos += 1;
            }
            Item::Repeat { items: inner, any, .. } | Item::Section { items: inner, any, .. } => {
                let (sub, end) = match_level(inner, subs, pos, false, *any);
                debug_assert!(end > pos);
                let end = end.max(pos + 1);
                lv.items[i].inst.push((pos..end, sub));
                pos = end;
            }
        }
    }
    (lv, pos)
}

pub struct Decoded {
    pub nodes: Vec<Node>,
    /// Есть данные, смысл которых редактору неизвестен.
    pub opaque: bool,
}

struct D<'a> {
    subs: &'a [Sub],
    cx: &'a Cx<'a>,
    sig: Sig,
    opaque: bool,
}

pub fn decode_rec(def: &'static RecordDef, subs: &[Sub], cx: &Cx) -> Decoded {
    let mut d = D { subs, cx, sig: def.sig, opaque: false };
    let (lv, _) = match_level(&def.items, subs, 0, true, true);
    let mut nodes = d.level(&def.items, &lv, 0);
    for &o in &lv.opaque {
        d.opaque = true;
        nodes.push(opaque_node(o, 0, &subs[o]));
    }
    Decoded { nodes, opaque: d.opaque }
}

fn opaque_node(i: usize, off: usize, s: &Sub) -> Node {
    Node {
        key: "",
        label: Cow::Owned(tf!("{} · {} байт", crate::sig_str(s.sig), s.data.len() - off)),
        kind: Kind::Opaque(s.sig),
        loc: Loc { sub: i, sub_end: i + 1, off, len: s.data.len() - off },
        children: vec![],
        optional: false, extent: None,
    }
}

static T_FORM: Ty = Ty::Form(vec![]);
static T_I32: Ty = Ty::Int(Int::I32);
static T_I16: Ty = Ty::Int(Int::I16);
static T_U16: Ty = Ty::Int(Int::U16);
static T_U8: Ty = Ty::Int(Int::U8);
static T_BOOL: Ty = Ty::Int(Int::U8);
static T_F32: Ty = Ty::F32;
static T_BYTES: Ty = Ty::Bytes(None);
static T_BYTES4: Ty = Ty::Bytes(Some(4));
static T_MARKER: Ty = Ty::Marker;
static T_LS2: Ty = Ty::LenStr2;

/// Какой вариант union действует. `base` — начало структуры внутри подзаписи `si`.
pub fn decide(d: Decider, subs: &[Sub], si: usize, base: usize, cx: &Cx) -> Option<i64> {
    let b = subs.get(si).map(|s| s.data.as_slice()).unwrap_or(&[]);
    let u32o = |o: usize| (b.len() >= base + o + 4).then(|| u32at(b, base + o));
    let u8o = |o: usize| b.get(base + o).copied();
    let back = |sig: &Sig| subs[..si.min(subs.len())].iter().rev().find(|s| s.sig == *sig);
    Some(match d {
        Decider::CondValue => (u8o(0)? & 4 != 0) as i64,
        Decider::CondRef => (u32o(20)? == 2) as i64,
        Decider::CoedOwner => match u32o(0).filter(|&f| f != 0).and_then(|f| (cx.sig_of)(f)) {
            Some(s) if s == *b"NPC_" => 1,
            Some(s) if s == *b"FACT" => 2,
            _ => 0,
        },
        Decider::BookTeaches => match u8o(0)? {
            f if f & 1 != 0 => 1,
            f if f & 4 != 0 => 2,
            _ => 0,
        },
        Decider::NpcLevel => (u32o(0)? & 0x80 != 0) as i64,
        Decider::MgefAssoc => match u32o(64)? {
            12 => 1,
            17 => 2,
            18 => 3,
            25 | 40 => 4,
            35 => 5,
            36 | 46 => 6,
            39 => 7,
            34 => 8,
            _ => -1,
        },
        Decider::PerkData => *back(b"PRKE")?.data.first()? as i64,
        Decider::Epfd => {
            let t = *back(b"EPFT")?.data.first()? as i64;
            let f = back(b"DATA").and_then(|s| s.data.get(1)).copied().unwrap_or(0);
            if t == 2 && matches!(f, 5 | 12 | 13 | 14) { 8 } else { t }
        }
        Decider::Gmst => match subs.iter().find(|s| s.sig == *b"EDID").and_then(|s| s.data.first()) {
            Some(b's') => 0,
            Some(b'f') => 2,
            Some(b'b') => 3,
            _ => 1,
        },
        Decider::LocValue => u32o(0)? as i32 as i64,
        // Мир не указан — значит, внутренняя ячейка.
        Decider::NavParent => (u32o(4)? == 0) as i64,
        Decider::Byte0 => u8o(0)? as i64,
        Decider::Size => b.len().saturating_sub(base) as i64,
        Decider::PackValue => match cut(&back(b"ANAM")?.data) {
            b"Bool" => 1,
            b"Int" => 2,
            b"Float" | b"ObjectList" => 3,
            _ => 0,
        },
    })
}

pub fn pick(v: &'static [(Option<i64>, Ty)], k: Option<i64>) -> Option<&'static Ty> {
    v.iter().find(|x| x.0.is_some() && x.0 == k).or_else(|| v.iter().find(|x| x.0.is_none())).map(|x| &x.1)
}

/// Тип параметра условия с учётом функции и флагов. `None` — функция неизвестна.
pub fn cond_param_ty(n: u8, b: &[u8]) -> Option<&'static Ty> {
    if b.len() < 16 {
        return None;
    }
    let f = schema().func(u16at(b, 8))?;
    let i = (n - 1) as usize;
    if f.aliasable[i] && b[0] & 0x0A != 0 {
        return Some(&T_I32);
    }
    if b[0] & 0x08 != 0 && matches!(f.tys[i], Ty::F32) {
        // «Use packdata»: вместо числа — номер входного значения пакета. Так во всех 27 таких условиях
        // GetWithinDistance в файлах игры; в определениях xEdit этого нет.
        return Some(&T_I32);
    }
    if f.params[i] == crate::schema::ParamKind::Unknown {
        // GetVATSValue: второй параметр — ссылка только у части функций.
        return Some(if matches!(u32at(b, 12), 0 | 1 | 2 | 3 | 9 | 10) { &T_FORM } else { &T_I32 });
    }
    Some(&f.tys[i])
}

impl<'a> D<'a> {
    fn level(&mut self, items: &'static [Item], lv: &Level, start: usize) -> Vec<Node> {
        let mut out = Vec::with_capacity(items.len());
        for (i, it) in items.iter().enumerate() {
            let m = &lv.items[i];
            match it {
                Item::Sub { field, required, .. } => match m.inst.first() {
                    Some((r, _)) => {
                        let mut n = self.sub(field, r.start);
                        n.optional = !required;
                        out.push(n);
                    }
                    None => {
                        let at = m.count_sub.map(|c| c + 1).unwrap_or_else(|| lv.insert_at(i, start));
                        out.push(Node {
                            key: field.key,
                            label: Cow::Borrowed(field.label),
                            kind: Kind::Missing(it),
                            loc: Loc { sub: at, sub_end: at, ..Default::default() },
                            children: vec![],
                            optional: true, extent: None,
                        });
                    }
                },
                Item::Section { key, label, items: inner, any } => match m.inst.first() {
                    Some((r, sub)) => out.push(Node {
                        key,
                        label: Cow::Borrowed(label),
                        kind: Kind::Struct,
                        loc: Loc { sub: r.start, sub_end: r.end, ..Default::default() },
                        children: self.level(inner, sub, r.start + !any as usize),
                        optional: true, extent: None,
                    }),
                    None => {
                        let at = lv.insert_at(i, start);
                        out.push(Node {
                            key,
                            label: Cow::Borrowed(label),
                            kind: Kind::Missing(it),
                            loc: Loc { sub: at, sub_end: at, ..Default::default() },
                            children: vec![],
                            optional: true, extent: None,
                        });
                    }
                },
                Item::Repeat { key, label, items: inner, single, any, .. } => {
                    let mut ch = Vec::with_capacity(m.inst.len());
                    for (r, sub) in &m.inst {
                        if *single {
                            let Item::Sub { field, .. } = &inner[0] else { unreachable!() };
                            let mut n = self.sub(field, r.start);
                            n.key = "";
                            ch.push(n);
                        } else {
                            ch.push(Node {
                                key: "",
                                label: Cow::Borrowed(""),
                                kind: Kind::Elem,
                                loc: Loc { sub: r.start, sub_end: r.end, ..Default::default() },
                                children: self.level(inner, sub, r.start + !any as usize),
                                optional: false, extent: None,
                            });
                        }
                    }
                    let end = m.inst.last().map(|x| x.0.end).or(m.count_sub.map(|c| c + 1));
                    let end = end.unwrap_or_else(|| lv.insert_at(i, start));
                    out.push(Node {
                        key,
                        label: Cow::Borrowed(label),
                        kind: Kind::List(it),
                        loc: Loc { sub: m.inst.first().map_or(end, |x| x.0.start), sub_end: end, ..Default::default() },
                        children: ch,
                        optional: false, extent: None,
                    });
                }
            }
        }
        out
    }

    fn sub(&mut self, f: &'static Field, si: usize) -> Node {
        let s = &self.subs[si];
        let mut off = 0;
        let node = self.ty(&f.ty, si, 0, &mut off);
        let mut n = match node {
            Some(n) => n,
            None => {
                self.opaque = true;
                opaque_node(si, 0, s)
            }
        };
        if off < s.data.len() && !matches!(n.kind, Kind::Opaque(_)) {
            self.opaque = true;
            let tail = opaque_node(si, off, s);
            if matches!(n.kind, Kind::Struct) {
                n.children.push(tail);
            } else {
                n = tail;
            }
        }
        n.key = f.key;
        if !matches!(n.kind, Kind::Opaque(_)) {
            n.label = Cow::Borrowed(f.label);
        }
        n
    }

    fn ty(&mut self, ty: &'static Ty, si: usize, base: usize, off: &mut usize) -> Option<Node> {
        let b = &self.subs[si].data;
        let start = *off;
        let rest = b.get(start..)?;
        let mk = |kind: Kind, len: usize, children: Vec<Node>| Node {
            key: "",
            label: Cow::Borrowed(""),
            kind,
            loc: Loc { sub: si, sub_end: si + 1, off: start, len },
            children,
            optional: false, extent: None,
        };
        let need = |n: usize| (rest.len() >= n).then_some(());
        let (v, len) = match ty {
            Ty::Int(i) | Ty::Enum(i, _) | Ty::Flags(i, _) => {
                need(i.size())?;
                (Val::Int(i.read(rest)), i.size())
            }
            Ty::Div(i, k) => {
                need(i.size())?;
                (Val::Div(i.read(rest) as f64 / k), i.size())
            }
            Ty::CondOp => {
                need(1)?;
                (Val::Int(rest[0] as i64), 1)
            }
            Ty::CondFn => {
                need(2)?;
                (Val::Int(u16at(rest, 0) as i64), 2)
            }
            Ty::F32 => {
                need(4)?;
                (Val::F32(f32::from_bits(u32at(rest, 0))), 4)
            }
            Ty::Form(_) => {
                need(4)?;
                (Val::Form(u32at(rest, 0)), 4)
            }
            Ty::Rgba => {
                need(4)?;
                (Val::Bytes(rest[..4].to_vec()), 4)
            }
            Ty::ZStr => (Val::Str(decode(cut(rest))), (cut(rest).len() + 1).min(rest.len())),
            Ty::LStr if self.cx.localized => {
                need(4)?;
                let id = u32at(rest, 0);
                let t = if id == 0 { Some(String::new()) } else { (self.cx.text)(id) };
                (Val::LStr(id, t), 4)
            }
            Ty::LStr => (Val::Str(decode(cut(rest))), (cut(rest).len() + 1).min(rest.len())),
            Ty::LenStr4 | Ty::LenStr2 => {
                let p = if matches!(ty, Ty::LenStr4) { 4 } else { 2 };
                need(p)?;
                let n = if p == 4 { u32at(rest, 0) as usize } else { u16at(rest, 0) as usize };
                let s = rest.get(p..)?.get(..n)?;
                (Val::Str(decode(s)), p + n)
            }
            Ty::Bytes(n) => {
                let n = n.unwrap_or(rest.len());
                need(n)?;
                (Val::Bytes(rest[..n].to_vec()), n)
            }
            Ty::Marker => (Val::None, rest.len()),
            Ty::CondParam(n) => {
                need(4)?;
                return match cond_param_ty(*n, &b[base..]) {
                    Some(t) => self.ty(t, si, base, off),
                    None => {
                        self.opaque = true;
                        *off += 4;
                        Some(mk(Kind::Leaf(&T_BYTES4, Val::Bytes(rest[..4].to_vec())), 4, vec![]))
                    }
                };
            }
            Ty::Union(d, v) => {
                let t = pick(v, decide(*d, self.subs, si, base, self.cx))?;
                return self.ty(t, si, base, off);
            }
            Ty::Struct(fs) => {
                let mut ch = Vec::with_capacity(fs.len());
                for f in fs {
                    if !(f.since..f.until).contains(&self.cx.version) {
                        continue;
                    }
                    // Структуры старых версий формы короче: недостающий хвост просто отсутствует.
                    if *off == b.len() && !ch.is_empty() {
                        break;
                    }
                    let mut n = self.ty(&f.ty, si, start, off)?;
                    if f.key.is_empty() {
                        continue;
                    }
                    n.key = f.key;
                    n.label = Cow::Borrowed(f.label);
                    ch.push(n);
                }
                return Some(mk(Kind::Struct, *off - start, ch));
            }
            Ty::Array(t) => {
                let mut ch = vec![];
                while *off < b.len() {
                    let at = *off;
                    match self.ty(t, si, at, off) {
                        Some(n) if *off > at => ch.push(n),
                        _ => {
                            *off = at;
                            break;
                        }
                    }
                }
                return Some(mk(Kind::Array(t, 0), *off - start, ch));
            }
            Ty::Nothing => (Val::None, 0),
            Ty::VUnion(v, t) => return self.ty(&t[(self.cx.version >= *v) as usize], si, base, off),
            Ty::NArray(n, t) => {
                let mut ch = vec![];
                for _ in 0..*n {
                    let at = *off;
                    ch.push(self.ty(t, si, at, off)?);
                }
                return Some(mk(Kind::Array(t, FIXED), *off - start, ch));
            }
            Ty::CArray(t) | Ty::CArray2(t) => {
                let w = if matches!(ty, Ty::CArray(_)) { 4 } else { 2 };
                need(w)?;
                *off += w;
                let mut ch = vec![];
                let n = if w == 4 { u32at(rest, 0) } else { u16at(rest, 0) as u32 };
                if let Ty::Bytes(Some(k)) = **t {
                    // Геометрия навмеша: тысячи точек незачем разбирать по одной.
                    let len = (n as usize).checked_mul(k)?;
                    let v = rest.get(w..w + len)?.to_vec();
                    *off = start + w + len;
                    return Some(mk(Kind::Leaf(&T_BYTES, Val::Bytes(v)), w + len, vec![]));
                }
                for _ in 0..n {
                    let at = *off;
                    ch.push(self.ty(t, si, at, off)?);
                }
                return Some(mk(Kind::Array(t, w as u8), *off - start, ch));
            }
            Ty::Vmad => return self.vmad(si, off).or_else(|| {
                *off = start;
                None
            }),
        };
        *off = start + len;
        Some(mk(Kind::Leaf(ty, v), len, vec![]))
    }

    /// Скрипты с одного места: `n` штук, счётчик стоит по смещению `cnt`.
    fn scripts(&mut self, si: usize, off: &mut usize, ver: u8, fmt: u16, cnt: usize) -> Option<Node> {
        let b = &self.subs[si].data;
        let start = *off;
        let n = u16at(b.get(cnt..cnt + 2)?, 0);
        let mut scripts = vec![];
        for _ in 0..n {
            let s0 = *off;
            let name = self.ty(&T_LS2, si, 0, off)?;
            if ver >= 4 {
                self.ty(&T_U8, si, 0, off)?;
            }
            let pc = *off;
            let Some(Val::Int(np)) = self.ty(&T_U16, si, 0, off)?.val().cloned() else { return None };
            let mut props = vec![];
            for _ in 0..np {
                let p0 = *off;
                let pn = self.ty(&T_LS2, si, 0, off)?;
                let t = *b.get(*off)?;
                *off += if ver >= 4 { 2 } else { 1 };
                let mut val = match t {
                    0 => vm_node(si, Kind::Leaf(&T_MARKER, Val::None), *off, *off, vec![]),
                    1..=5 => self.prop(si, off, fmt, t)?,
                    11..=15 => {
                        let a0 = *off;
                        let c = u32at(b.get(a0..a0 + 4)?, 0);
                        *off += 4;
                        let mut ch = vec![];
                        for i in 0..c {
                            ch.push(named(self.prop(si, off, fmt, t - 10)?, "Element", format!("[{i}]")));
                        }
                        vm_node(si, Kind::Vm(Vm::Array(t - 10), a0), a0, *off, ch)
                    }
                    _ => return None,
                };
                let Some(Val::Str(pn)) = pn.val().cloned() else { return None };
                // Удаление свойства должно захватить имя и тип, поэтому запоминаем его начало.
                val.loc.sub_end = si + 1;
                let mut w = named(val, "Property", pn);
                w.extent = Some((p0, *off));
                props.push(w);
            }
            let Some(Val::Str(nm)) = name.val().cloned() else { return None };
            let mut s = named(vm_node(si, Kind::Vm(Vm::Script, pc), s0, *off, props), "Script", nm);
            s.extent = Some((s0, *off));
            scripts.push(s);
        }
        Some(vm_node(si, Kind::Vm(Vm::Scripts, cnt), start, *off, scripts))
    }

    fn prop(&mut self, si: usize, off: &mut usize, fmt: u16, t: u8) -> Option<Node> {
        match t {
            1 => {
                let o = *off;
                self.subs[si].data.get(o..o + 8)?;
                let (fo, ao) = if fmt == 2 { (4, 2) } else { (0, 4) };
                let f = self.ty(&T_FORM, si, 0, &mut (o + fo))?;
                let a = self.ty(&T_I16, si, 0, &mut (o + ao))?;
                *off = o + 8;
                Some(vm_node(si, Kind::Struct, o, o + 8, vec![named(f, "Form", t!("Форма").into()), named(a, "Alias", t!("Алиас").into())]))
            }
            2 => self.ty(&T_LS2, si, 0, off),
            3 => self.ty(&T_I32, si, 0, off),
            4 => self.ty(&T_F32, si, 0, off),
            5 => self.ty(&T_BOOL, si, 0, off),
            _ => None,
        }
    }

    fn fragment(&mut self, si: usize, off: &mut usize, head: usize, label: String) -> Option<Node> {
        let o = *off;
        *off += head + 1;
        let s = named(self.ty(&T_LS2, si, 0, off)?, "ScriptName", t!("Скрипт").into());
        let f = named(self.ty(&T_LS2, si, 0, off)?, "FragmentName", t!("Функция").into());
        Some(named(vm_node(si, Kind::Struct, o, *off, vec![s, f]), "Fragment", label))
    }

    fn vmad(&mut self, si: usize, off: &mut usize) -> Option<Node> {
        let b = &self.subs[si].data;
        let start = *off;
        let (ver, fmt) = (*b.get(1).map(|_| &b[0])?, u16at(b.get(2..4)?, 0));
        if !(2..=5).contains(&ver) || !(1..=2).contains(&fmt) {
            return None;
        }
        *off = 6;
        let mut root = self.scripts(si, off, ver, fmt, 4)?;
        root.loc = Loc { sub: si, sub_end: si + 1, off: start, len: *off - start };
        if *off == b.len() {
            return Some(root);
        }
        let tail = *off;
        match self.fragments(si, off, ver) {
            Some(mut v) if *off == b.len() => root.children.append(&mut v),
            // Непонятный хвост покажет и защитит вызывающий.
            _ => *off = tail,
        }
        root.loc.len = *off - start;
        Some(root)
    }

    /// Фрагменты скриптов после обычных скриптов: у каждого типа записи своя раскладка.
    fn fragments(&mut self, si: usize, off: &mut usize, ver: u8) -> Option<Vec<Node>> {
        let b = &self.subs[si].data;
        let u16o = |o: usize| Some(u16at(b.get(o..o + 2)?, 0) as usize);
        let mut out = vec![];
        match &self.sig {
            b"QUST" => {
                let n = u16o(*off + 1)?;
                *off += 3;
                out.push(named(self.ty(&T_LS2, si, 0, off)?, "FragmentFile", t!("Файл фрагментов").into()));
                for _ in 0..n {
                    let (st, log) = (u32at(b.get(*off..*off + 8)?, 0), u32at(b, *off + 4));
                    out.push(self.fragment(si, off, 8, tf!("Стадия {}, запись {log}", st & 0xFFFF))?);
                }
                let n = u16o(*off)?;
                *off += 2;
                for _ in 0..n {
                    let o = *off;
                    let (v2, f2) = (u16o(o + 8)?, u16o(o + 10)? as u16);
                    if v2 != ver as usize || !(1..=2).contains(&f2) {
                        return None;
                    }
                    // Ссылка на сам квест и номер алиаса — та же раскладка, что у свойства-объекта.
                    let mut obj = self.prop(si, off, f2, 1)?;
                    let alias = match obj.children[1].val() {
                        Some(Val::Int(a)) => *a,
                        _ => return None,
                    };
                    *off = o + 14;
                    let mut s = self.scripts(si, off, ver, f2, o + 12)?;
                    s.key = "Scripts";
                    s.label = t!("Скрипты").into();
                    let mut ch = std::mem::take(&mut obj.children);
                    ch.push(s);
                    out.push(named(vm_node(si, Kind::Struct, o, *off, ch), "AliasScripts", tf!("Алиас {alias}")));
                }
            }
            b"PERK" => {
                *off += 1;
                out.push(named(self.ty(&T_LS2, si, 0, off)?, "FragmentFile", t!("Файл фрагментов").into()));
                let n = u16o(*off)?;
                *off += 2;
                for _ in 0..n {
                    let i = u32at(b.get(*off..*off + 4)?, 0);
                    out.push(self.fragment(si, off, 4, tf!("Фрагмент {}", i & 0xFFFF))?);
                }
            }
            b"INFO" | b"PACK" | b"SCEN" => {
                let f = *b.get(*off + 1)?;
                *off += 2;
                out.push(named(self.ty(&T_LS2, si, 0, off)?, "FragmentFile", t!("Файл фрагментов").into()));
                for (i, n) in ["OnBegin", "OnEnd", "OnChange"].iter().enumerate() {
                    if f >> i & 1 != 0 {
                        out.push(self.fragment(si, off, 0, n.to_string())?);
                    }
                }
                // Так записал один из инструментов: фрагмент на месте, а флаг о нём молчит. Игра такой не запустит.
                while self.sig == *b"INFO" && *off < b.len() {
                    let mut lost = self.fragment(si, off, 0, t!("Фрагмент без флага").into())?;
                    lost.key = LOST;
                    out.push(lost);
                }
                if self.sig == *b"SCEN" {
                    let n = u16o(*off)?;
                    *off += 2;
                    for _ in 0..n {
                        let (k, i) = (*b.get(*off)?, *b.get(*off + 1)?);
                        out.push(self.fragment(si, off, 5, tf!("Фаза {i}: {}", if k == 1 { t!("начало") } else { t!("завершение") }))?);
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }
}

/// Фрагмент скрипта, который записан, но не включён.
pub const LOST: &str = "LostFragment";
fn named(mut n: Node, key: &'static str, label: String) -> Node {
    n.key = key;
    n.label = Cow::Owned(label);
    n
}
fn vm_node(si: usize, kind: Kind, off: usize, end: usize, children: Vec<Node>) -> Node {
    Node { key: "", label: Cow::Borrowed(""), kind, loc: Loc { sub: si, sub_end: si + 1, off, len: end - off }, children, optional: false, extent: None }
}

/// Узлы, имена которых повторяются: в путях они адресуются номером среди соседей.
fn numbered(key: &str) -> bool {
    matches!(key, "Script" | "Property" | "Element" | "Fragment" | "AliasScripts")
}

/// Обойти все листья с путями вида `Effects[0].Data.Magnitude`.
pub fn leaves<'n>(nodes: &'n [Node], f: &mut dyn FnMut(&str, &'n Node)) {
    fn go<'n>(n: &'n Node, path: &str, f: &mut dyn FnMut(&str, &'n Node)) {
        if n.children.is_empty() {
            f(path, n);
        }
        for (i, c) in n.children.iter().enumerate() {
            go(c, &child_path(path, n, i, c), f);
        }
    }
    for n in nodes {
        go(n, n.key, f);
    }
}

pub fn child_path(path: &str, parent: &Node, i: usize, c: &Node) -> String {
    match parent.kind {
        Kind::List(_) | Kind::Array(..) => format!("{path}[{i}]"),
        // Имена скриптов и свойств повторяются, поэтому адресуются номером.
        _ if numbered(c.key) => format!("{path}.{}[{i}]", c.key),
        _ => format!("{path}.{}", c.key),
    }
}

pub fn find<'n>(nodes: &'n [Node], path: &str) -> Option<&'n Node> {
    let mut cur: Option<&'n Node> = None;
    for seg in path.split('.') {
        let (key, idx) = match seg.split_once('[') {
            Some((k, r)) => (k, r.split('[').map(|x| x.trim_end_matches(']').parse::<usize>()).collect::<Result<Vec<_>, _>>().ok()?),
            None => (seg, vec![]),
        };
        let list = cur.map_or(nodes, |n| n.children.as_slice());
        if numbered(key) {
            cur = Some(list.get(*idx.first()?)?);
            continue;
        }
        cur = list.iter().find(|n| n.key == key && !n.key.is_empty());
        cur?;
        for i in idx {
            cur = cur?.children.get(i);
        }
    }
    cur
}

/// Все ссылки записи: (подзапись, смещение, значение, допустимые типы).
pub fn forms(nodes: &[Node], f: &mut dyn FnMut(usize, usize, u32, &'static [Sig])) {
    for n in nodes {
        if let Kind::Leaf(Ty::Form(s), Val::Form(v)) = &n.kind {
            f(n.loc.sub, n.loc.off, *v, s);
        }
        forms(&n.children, f);
    }
}
