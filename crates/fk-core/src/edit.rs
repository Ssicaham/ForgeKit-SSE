//! Правка подзаписей записи: меняются только затронутые байты.
use crate::plugin::{u32at, Sub};
use crate::schema::{Int, Item, RecordDef, Ty};
use crate::tree::{decide, decode_rec, find, match_level, pick, Cx, Kind, Level, Node, Val, Vm};
use anyhow::{bail, ensure, Context, Result};

/// Одна правка записи; пути — как в `tree::leaves`.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Set(String, Val),
    /// Добавить необязательное поле, элемент массива или списка.
    Add(String),
    /// Удалить необязательное поле или элемент (`Keywords[2]`).
    Remove(String),
    /// Добавить скрипт в блок скриптов (`Scripts`) — имя.
    AddScript(String, String),
    /// Добавить свойство скрипту: путь скрипта, имя, тип (1–5, 11–15).
    AddProp(String, String, u8),
}

pub fn put_int(i: Int, v: i64) -> Result<Vec<u8>> {
    let (lo, hi) = i.range();
    ensure!((lo..=hi).contains(&v), tf!("значение {v} вне диапазона {lo}…{hi}"));
    Ok(v.to_le_bytes()[..i.size()].to_vec())
}

fn encode(ty: &Ty, v: &Val) -> Result<Vec<u8>> {
    Ok(match (ty, v) {
        (Ty::Int(i) | Ty::Enum(i, _) | Ty::Flags(i, _), Val::Int(v)) => put_int(*i, *v)?,
        (Ty::CondOp, Val::Int(v)) => put_int(Int::U8, *v)?,
        (Ty::CondFn, Val::Int(v)) => put_int(Int::U16, *v)?,
        (Ty::Div(i, k), Val::Div(v)) => put_int(*i, (v * k).round() as i64)?,
        (Ty::F32, Val::F32(v)) => {
            ensure!(v.is_finite(), t!("значение должно быть конечным числом"));
            v.to_le_bytes().to_vec()
        }
        (Ty::Form(_), Val::Form(v)) => v.to_le_bytes().to_vec(),
        (Ty::LStr, Val::LStr(id, _)) => id.to_le_bytes().to_vec(),
        (Ty::ZStr | Ty::LStr, Val::Str(s)) => {
            ensure!(!s.contains('\0'), t!("строка содержит нулевой символ"));
            [s.as_bytes(), b"\0"].concat()
        }
        (Ty::LenStr4, Val::Str(s)) => [&(s.len() as u32).to_le_bytes(), s.as_bytes()].concat(),
        (Ty::LenStr2, Val::Str(s)) => {
            ensure!(s.len() <= 0xFFFF, t!("строка слишком длинная"));
            [&(s.len() as u16).to_le_bytes(), s.as_bytes()].concat()
        }
        (Ty::Rgba, Val::Bytes(b)) if b.len() == 4 => b.clone(),
        (Ty::Bytes(n), Val::Bytes(b)) => {
            ensure!(n.is_none_or(|n| n == b.len()), t!("неверное число байт"));
            b.clone()
        }
        _ => bail!(t!("тип значения не подходит полю")),
    })
}

/// Значение по умолчанию. `subs` — уже созданные подзаписи, нужны для выбора union.
fn default_bytes(ty: &'static Ty, def: f64, subs: &mut Vec<Sub>, si: usize, base: usize, cx: &Cx) -> Result<()> {
    let bytes = match ty {
        Ty::Int(i) | Ty::Enum(i, _) | Ty::Flags(i, _) => put_int(*i, def as i64)?,
        Ty::Div(i, k) => put_int(*i, (def * k).round() as i64)?,
        Ty::F32 => (def as f32).to_le_bytes().to_vec(),
        Ty::Form(_) | Ty::Rgba | Ty::CondParam(_) | Ty::LenStr4 => vec![0; 4],
        Ty::LStr if cx.localized => vec![0; 4],
        Ty::CondOp | Ty::ZStr | Ty::LStr => vec![0],
        Ty::CondFn | Ty::LenStr2 | Ty::CArray2(_) => vec![0; 2],
        Ty::Bytes(n) => vec![0; n.unwrap_or(0)],
        Ty::Marker | Ty::Nothing | Ty::Array(_) => vec![],
        Ty::NArray(n, t) => {
            for _ in 0..*n {
                default_bytes(t, 0.0, subs, si, base, cx)?;
            }
            return Ok(());
        }
        Ty::VUnion(v, t) => return default_bytes(&t[(cx.version >= *v) as usize], def, subs, si, base, cx),
        Ty::CArray(_) => vec![0; 4],
        Ty::Vmad => vec![5, 0, 2, 0, 0, 0],
        Ty::Struct(fs) => {
            let at = subs[si].data.len();
            for f in fs.iter().filter(|f| (f.since..f.until).contains(&cx.version)) {
                default_bytes(&f.ty, f.default, subs, si, at, cx)?;
            }
            return Ok(());
        }
        Ty::Union(d, v) => {
            // Архетип эффекта лежит дальше самого поля, поэтому выбор может быть ещё неизвестен.
            let t = pick(v, decide(*d, subs, si, base, cx)).unwrap_or(&v[0].1);
            return default_bytes(t, def, subs, si, base, cx);
        }
    };
    subs[si].data.extend(bytes);
    Ok(())
}

/// Создать подзаписи по схеме и дописать их в `out` (он же — контекст для union).
/// `group` — это новый элемент или секция: первая подзапись обязательна, иначе группа не распознается.
fn default_items(items: &'static [Item], out: &mut Vec<Sub>, group: bool, cx: &Cx) -> Result<()> {
    for (i, it) in items.iter().enumerate() {
        match it {
            Item::Sub { sig, required, field, .. } if *required || (group && i == 0) => {
                out.push(Sub { sig: *sig, data: vec![] });
                let si = out.len() - 1;
                default_bytes(&field.ty, field.default, out, si, 0, cx)?;
            }
            Item::Section { items, .. } | Item::Repeat { items, .. } if group && i == 0 => default_items(items, out, true, cx)?,
            _ => {}
        }
    }
    Ok(())
}

pub fn new_record(def: &'static RecordDef, edid: &str, cx: &Cx) -> Result<Vec<Sub>> {
    let mut v = vec![];
    // Тип значения GMST зависит от первой буквы EditorID, поэтому имя нужно до остальных полей.
    if def.items.first().is_some_and(|i| i.first_sig() == *b"EDID") && !edid.is_empty() {
        v.push(Sub::new(b"EDID", [edid.as_bytes(), b"\0"].concat()));
        default_items(&def.items[1..], &mut v, false, cx)?;
    } else {
        default_items(&def.items, &mut v, false, cx)?;
    }
    if def.sig == *b"CELL" {
        // Новая ячейка — внутренняя: внешние принадлежат мирам и создаются вместе с ними.
        v.iter_mut().filter(|s| s.sig == *b"DATA").for_each(|s| s.data = vec![1, 0]);
    }
    match &def.sig {
        b"DIAL" => {
            // Обычная тема: категория Topic, подтип Custom — так её создаёт Creation Kit.
            if !v.iter().any(|s| s.sig == *b"DATA") {
                let i = v.iter().position(|s| s.sig == *b"SNAM").unwrap_or(v.len());
                v.insert(i, Sub::new(b"DATA", vec![0; 4]));
            }
            v.iter_mut().filter(|s| s.sig == *b"SNAM").for_each(|s| s.data = b"CUST".to_vec());
            v.push(Sub::new(b"TIFC", vec![0; 4]));
        }
        // Рост и вес: ноль сделал бы тело невидимым.
        b"RACE" => v.iter_mut().filter(|s| s.sig == *b"DATA" && s.data.len() >= 32).for_each(|s| (0..4).for_each(|i| s.data[16 + i * 4..20 + i * 4].copy_from_slice(&1f32.to_le_bytes()))),
        b"PACK" => {
            for m in [b"POBA", b"POEA", b"POCA"] {
                v.extend([Sub::new(m, vec![]), Sub::new(b"INAM", vec![0; 4]), Sub::new(b"PDTO", vec![0; 8])]);
            }
        }
        b"QUST" => v.iter_mut().filter(|s| s.sig == *b"DNAM").for_each(|s| s.data[3] = 0xFF),
        _ => {}
    }
    Ok(v)
}

/// Номер нового алиаса берётся из счётчика квеста: он не должен повторяться даже после удалений.
pub(crate) fn number_alias(subs: &mut [Sub], from: usize) {
    let used = subs.iter().enumerate().filter(|(i, s)| *i != from && matches!(&s.sig, b"ALST" | b"ALLS") && s.data.len() == 4).map(|(_, s)| u32at(&s.data, 0) + 1).max().unwrap_or(0);
    // Счётчик ANAM стоит перед первым алиасом; ANAM внутри стадий не бывает.
    let next = subs.iter().position(|s| s.sig == *b"ANAM" && s.data.len() == 4);
    let id = next.map_or(0, |i| u32at(&subs[i].data, 0)).max(used);
    subs[from].data = id.to_le_bytes().to_vec();
    if let Some(i) = next {
        subs[i].data = (id + 1).to_le_bytes().to_vec();
    }
}

fn splice(s: &mut Sub, off: usize, len: usize, new: &[u8]) {
    s.data.splice(off..off + len, new.iter().copied());
}

fn split_parent(path: &str) -> Option<(&str, usize)> {
    let (p, i) = path.strip_suffix(']')?.rsplit_once('[')?;
    Some((p, i.parse().ok()?))
}

/// Изменить счётчик шириной `w` байт (0 — счётчика нет).
fn bump(s: &mut Sub, off: usize, w: u8, d: i64) -> Result<()> {
    let ty = match w {
        0 => return Ok(()),
        crate::tree::FIXED => bail!(t!("длина этого списка постоянна")),
        2 => Int::U16,
        _ => Int::U32,
    };
    let v = put_int(ty, ty.read(&s.data[off..]) + d)?;
    splice(s, off, v.len(), &v);
    Ok(())
}

fn lenstr(s: &str) -> Result<Vec<u8>> {
    encode(&Ty::LenStr2, &Val::Str(s.into()))
}
fn valid_name(s: &str, extra: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || extra.contains(c))
}
/// Значение нового свойства скрипта; у объекта алиас −1 означает «нет».
fn prop_default(t: u8) -> Vec<u8> {
    match t {
        1 => vec![0, 0, 0xFF, 0xFF, 0, 0, 0, 0],
        2 => vec![0; 2],
        5 => vec![0],
        _ => vec![0; 4],
    }
}

/// Применить правку и привести счётчики в порядок.
pub fn apply(def: &'static RecordDef, mut subs: Vec<Sub>, op: &Op, cx: &Cx) -> Result<Vec<Sub>> {
    let dec = decode_rec(def, &subs, cx);
    let node = |p: &str| find(&dec.nodes, p).with_context(|| tf!("поле «{p}» отсутствует в этой записи"));
    match op {
        Op::Set(path, v) => {
            let n = node(path)?;
            match &n.kind {
                Kind::Leaf(ty, old) => {
                    if old == v {
                        return Ok(subs);
                    }
                    ensure!(!matches!((old, v), (Val::LStr(..), Val::Str(_))), t!("строки локализованного плагина здесь не редактируются"));
                    ensure!(!matches!((old, v), (Val::Str(_), Val::LStr(..))), t!("номер строки нельзя записать в плагин без файлов строк"));
                    let b = encode(ty, v)?;
                    splice(&mut subs[n.loc.sub], n.loc.off, n.loc.len, &b);
                    after_set(def, &mut subs, n, v)?;
                }
                Kind::Missing(_) => {
                    let subs = apply(def, subs, &Op::Add(path.clone()), cx)?;
                    return apply(def, subs, op, cx);
                }
                _ => bail!(tf!("поле «{path}» нельзя задать одним значением")),
            }
        }
        Op::Add(path) => {
            let n = node(path)?;
            match &n.kind {
                Kind::Missing(Item::Section { items, .. }) => {
                    let mut new = vec![];
                    default_items(items, &mut new, true, cx)?;
                    subs.splice(n.loc.sub..n.loc.sub, new);
                }
                Kind::Vm(Vm::Array(t), cnt) => {
                    let s = &mut subs[n.loc.sub];
                    splice(s, n.loc.off + n.loc.len, 0, &prop_default(*t));
                    let c = u32at(&s.data, *cnt) + 1;
                    splice(s, *cnt, 4, &c.to_le_bytes());
                }
                Kind::Missing(Item::Sub { sig, field, .. }) => {
                    // Контекст union — подзаписи перед точкой вставки.
                    let mut ctx: Vec<Sub> = subs[..n.loc.sub].to_vec();
                    ctx.push(Sub { sig: *sig, data: vec![] });
                    let si = ctx.len() - 1;
                    default_bytes(&field.ty, field.default, &mut ctx, si, 0, cx)?;
                    if let Ty::Array(t) | Ty::CArray(t) | Ty::CArray2(t) = &field.ty {
                        if !ctx[si].data.is_empty() {
                            ctx[si].data[0] = 1;
                        }
                        let at = ctx[si].data.len();
                        default_bytes(t, 0.0, &mut ctx, si, at, cx)?;
                    }
                    subs.insert(n.loc.sub, ctx.pop().unwrap());
                }
                Kind::List(Item::Repeat { items, .. }) => {
                    let mut ctx = vec![];
                    default_items(items, &mut ctx, true, cx)?;
                    subs.splice(n.loc.sub_end..n.loc.sub_end, ctx);
                    if def.sig == *b"QUST" && matches!(&subs[n.loc.sub_end].sig, b"ALST" | b"ALLS") {
                        number_alias(&mut subs, n.loc.sub_end);
                    }
                }
                Kind::Array(t, counted) => {
                    let mut tmp = vec![Sub { sig: *b"____", data: vec![] }];
                    default_bytes(t, 0.0, &mut tmp, 0, 0, cx)?;
                    let s = &mut subs[n.loc.sub];
                    splice(s, n.loc.off + n.loc.len, 0, &tmp[0].data);
                    bump(s, n.loc.off, *counted, 1)?;
                }
                _ => bail!(t!("сюда нельзя добавить элемент")),
            }
        }
        Op::Remove(path) => {
            let n = node(path)?;
            // Необязательного поля может не быть у части участников группы: удаление для них — не ошибка.
            if n.optional && matches!(n.kind, Kind::Missing(_)) {
                return Ok(subs);
            }
            if let Some((a, b)) = n.extent.or_else(|| (n.key == "Element").then_some((n.loc.off, n.loc.off + n.loc.len))) {
                // Элемент блока скриптов: вырезаем вместе с именем и уменьшаем счётчик владельца.
                let up = path.rsplit_once('.').map_or("", |x| x.0);
                let Some(Kind::Vm(k, cnt)) = find(&dec.nodes, up).map(|p| &p.kind) else { bail!(tf!("не найден владелец «{path}»")) };
                let s = &mut subs[n.loc.sub];
                splice(s, a, b - a, &[]);
                bump(s, *cnt, if matches!(k, Vm::Array(_)) { 4 } else { 2 }, -1)?;
                if s.sig == *b"VMAD" && s.data.len() == 6 {
                    subs.remove(n.loc.sub);
                }
                return Ok(subs);
            }
            let parent = split_parent(path).and_then(|(p, _)| find(&dec.nodes, p));
            match parent.map(|p| (&p.kind, p)) {
                Some((Kind::List(_), _)) => {
                    subs.drain(n.loc.sub..n.loc.sub_end);
                }
                Some((Kind::Array(_, counted), p)) => {
                    let s = &mut subs[n.loc.sub];
                    splice(s, n.loc.off, n.loc.len, &[]);
                    bump(s, p.loc.off, *counted, -1)?;
                }
                _ if n.optional && !matches!(n.kind, Kind::Missing(_)) => {
                    subs.drain(n.loc.sub..n.loc.sub_end);
                }
                _ => bail!(t!("это поле обязательно, удалить его нельзя")),
            }
        }
        Op::AddScript(path, name) => {
            ensure!(valid_name(name, ":"), tf!("недопустимое имя скрипта «{name}»"));
            let n = node(path)?;
            match &n.kind {
                Kind::Missing(Item::Sub { sig, field, .. }) if matches!(field.ty, Ty::Vmad) => {
                    subs.insert(n.loc.sub, Sub::new(sig, vec![5, 0, 2, 0, 0, 0]));
                    return apply(def, subs, op, cx);
                }
                Kind::Vm(Vm::Scripts, cnt) => {
                    let has = n.children.iter().any(|c| c.key == "Script" && c.label.eq_ignore_ascii_case(name));
                    ensure!(!has, tf!("скрипт {name} уже есть на этой записи"));
                    // Скрипты идут первыми, за ними могут стоять фрагменты.
                    let last = n.children.iter().filter(|c| c.key == "Script").last().and_then(|c| c.extent);
                    let at = last.map_or(cnt + 2, |e| e.1);
                    let s = &mut subs[n.loc.sub];
                    let mut b = lenstr(name)?;
                    if s.data[0] >= 4 {
                        b.push(0);
                    }
                    b.extend([0, 0]);
                    splice(s, at, 0, &b);
                    bump(s, *cnt, 2, 1)?;
                }
                _ => bail!(t!("сюда нельзя добавить скрипт")),
            }
        }
        Op::AddProp(path, name, t) => {
            ensure!(matches!(t, 1..=5 | 11..=15), tf!("неизвестный тип свойства {t}"));
            ensure!(valid_name(name, ""), tf!("недопустимое имя свойства «{name}»"));
            let n = node(path)?;
            let Kind::Vm(Vm::Script, cnt) = &n.kind else { bail!(t!("свойство можно добавить только скрипту")) };
            ensure!(!n.children.iter().any(|c| c.label.eq_ignore_ascii_case(name)), tf!("свойство {name} уже задано"));
            let s = &mut subs[n.loc.sub];
            let mut b = lenstr(name)?;
            b.push(*t);
            if s.data[0] >= 4 {
                b.push(1);
            }
            b.extend(if *t > 10 { vec![0; 4] } else { prop_default(*t) });
            splice(s, n.loc.off + n.loc.len, 0, &b);
            bump(s, *cnt, 2, 1)?;
        }
    }
    fix_counts(def, &mut subs)?;
    Ok(subs)
}


/// Пересоздать параметры функции (EPFT…EPFD) эффекта перка, содержащего подзапись `at`.
fn perk_param(subs: &mut Vec<Sub>, at: usize, ty: Option<u8>) {
    let start = (0..=at).rev().find(|&k| subs[k].sig == *b"PRKE").unwrap_or(0);
    let end = |s: &[Sub]| (start..s.len()).find(|&k| s[k].sig == *b"PRKF").unwrap_or(s.len());
    let mut e = end(subs);
    for k in (start..e).rev() {
        if matches!(&subs[k].sig, b"EPFT" | b"EPFD" | b"EPF2" | b"EPF3") {
            subs.remove(k);
        }
    }
    e = end(subs);
    let Some(t) = ty else { return };
    let mut add = vec![Sub::new(b"EPFT", vec![t])];
    if t == 4 {
        add.push(Sub::new(b"EPF2", vec![0]));
        add.push(Sub::new(b"EPF3", vec![0; 4]));
    }
    let n = [0, 4, 8, 4, 4, 4, 1, 1].get(t as usize).copied().unwrap_or(4);
    if n > 0 {
        add.push(Sub::new(b"EPFD", vec![0; n]));
    }
    subs.splice(e..e, add);
}

/// Поля, от которых зависит раскладка соседних подзаписей (эффекты перков).
fn after_set(def: &'static RecordDef, subs: &mut Vec<Sub>, n: &Node, v: &Val) -> Result<()> {
    let Val::Int(v) = *v else { return Ok(()) };
    let i = n.loc.sub;
    let in_effect = subs[..=i].iter().any(|s| s.sig == *b"PRKE");
    if def.sig != *b"PERK" || !in_effect {
        return Ok(());
    }
    match (&subs[i].sig, n.key) {
        (b"PRKE", "Type") => {
            if let Some(d) = subs.get_mut(i + 1).filter(|s| s.sig == *b"DATA") {
                d.data = match v {
                    0 => vec![0; 8],
                    1 => vec![0; 4],
                    _ => vec![0, 3, 0],
                };
            }
            if v != 2 {
                // Условия вкладок имеют смысл только у точки входа.
                let e = (i..subs.len()).find(|&k| subs[k].sig == *b"PRKF").unwrap_or(subs.len());
                subs.drain((i + 2).min(e)..e);
            }
            perk_param(subs, i, (v == 2).then_some(1));
        }
        // Число вкладок условий у каждой точки входа своё: с чужим условия цели не работали бы.
        (b"DATA", "EntryPoint") if subs[i].data.len() == 3 => {
            if let Some(n) = crate::procs::tabs(v) { subs[i].data[2] = n }
        }
        (b"DATA", "Function") => {
            let want = match v {
                1..=3 => 1,
                4 | 5 | 12..=14 => 2,
                8 => 3,
                9 => 4,
                10 => 5,
                11 => 6,
                15 => 7,
                _ => 0,
            };
            let cur = subs[i..].iter().take_while(|s| s.sig != *b"PRKF").find(|s| s.sig == *b"EPFT");
            if cur.and_then(|s| s.data.first()) != Some(&want) {
                perk_param(subs, i, Some(want));
            }
        }
        (b"EPFT", _) => perk_param(subs, i, Some(v as u8)),
        _ => {}
    }
    Ok(())
}

fn elem_size(t: &Ty) -> usize {
    match t {
        Ty::Struct(f) => f.iter().map(|f| elem_size(&f.ty)).sum(),
        Ty::Int(i) | Ty::Enum(i, _) => i.size(),
        _ => 4,
    }
}

/// Счётчики одного уровня. Правки собираются списком и применяются с конца, чтобы не сбить номера.
fn level_counts(items: &'static [Item], lv: &Level, subs: &[Sub], out: &mut Vec<(usize, Option<Sub>, bool)>) -> Result<()> {
    for (it, m) in items.iter().zip(&lv.items) {
        if let Item::Repeat { items, single: false, .. } | Item::Section { items, .. } = it {
            for (_, l) in &m.inst {
                level_counts(items, l, subs, out)?;
            }
        }
        let Some((csig, w)) = it.count() else { continue };
        let n = match it {
            Item::Sub { field, .. } => match (&field.ty, m.inst.first()) {
                (Ty::Array(t), Some((r, _))) => {
                    let n = subs[r.start].data.len() / elem_size(t);
                    if n == 0 {
                        out.push((r.start, None, true));
                    }
                    n
                }
                _ => 0,
            },
            _ => m.inst.len(),
        };
        ensure!(n as i64 <= w.range().1, tf!("слишком много элементов: {n}, предел {}", w.range().1));
        match (m.count_sub, n) {
            (Some(c), 0) => out.push((c, None, true)),
            (Some(c), n) => out.push((c, Some(Sub { sig: csig, data: put_int(w, n as i64)? }), true)),
            (None, 0) => {}
            (None, n) => out.push((m.inst[0].0.start, Some(Sub { sig: csig, data: put_int(w, n as i64)? }), false)),
        }
    }
    Ok(())
}

/// Привести в соответствие счётчики (KSIZ, LLCT, COCT, SPCT, PRKZ, CITC, DEST, контрэффекты…).
fn fix_counts(def: &'static RecordDef, subs: &mut Vec<Sub>) -> Result<()> {
    let (lv, _) = match_level(&def.items, subs, 0, true, true);
    let mut out = vec![];
    level_counts(&def.items, &lv, subs, &mut out)?;
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    for (i, s, replace) in out {
        match (s, replace) {
            (None, _) => {
                subs.remove(i);
            }
            (Some(s), true) => subs[i] = s,
            (Some(s), false) => subs.insert(i, s),
        }
    }
    let count = |s: &[Sub], sig: &[u8; 4]| s.iter().filter(|x| x.sig == *sig).count();
    let has = |k: &str| def.items.iter().any(|i| i.key() == k);
    if has("DestStages") {
        let n = count(subs, b"DSTD") as u8;
        if let Some(d) = subs.iter_mut().find(|s| s.sig == *b"DEST" && s.data.len() >= 5) {
            d.data[4] = n;
        }
    }
    if has("CounterEffects") {
        let n = count(subs, b"ESCE") as u16;
        if let Some(d) = subs.iter_mut().find(|s| s.sig == *b"DATA" && s.data.len() >= 22) {
            d.data[20..22].copy_from_slice(&n.to_le_bytes());
        }
    }
    // Число анимаций и число входных данных пакета: во всех оригинальных файлах равны длине списков.
    if matches!(&def.sig, b"PACK" | b"IDLM") {
        let n = subs.iter().find(|s| s.sig == *b"IDLA").map_or(0, |s| s.data.len() / 4);
        if let Some(c) = subs.iter_mut().find(|s| s.sig == *b"IDLC" && s.data.len() == 1) {
            c.data[0] = u8::try_from(n).ok().context(t!("анимаций не может быть больше 255"))?;
        }
    }
    if def.sig == *b"PACK" {
        let end = subs.iter().position(|s| s.sig == *b"XNAM").unwrap_or(subs.len());
        let n = count(&subs[..end], b"ANAM") as u32;
        if let Some(c) = subs[..end].iter_mut().find(|s| s.sig == *b"PKCU" && s.data.len() >= 4) {
            c.data[..4].copy_from_slice(&n.to_le_bytes());
        }
    }
    // CITC стоит прямо перед своими условиями — и в корне записи, и в ветвях дерева процедур.
    for i in 0..subs.len() {
        if subs[i].sig == *b"CITC" {
            let n = subs[i + 1..].iter().take_while(|s| matches!(&s.sig, b"CTDA" | b"CIS1" | b"CIS2")).filter(|s| s.sig == *b"CTDA").count();
            subs[i].data = (n as u32).to_le_bytes().to_vec();
        }
    }
    if def.sig == *b"FACT" && count(subs, b"CITC") == 0 {
        if let Some(i) = subs.iter().position(|s| s.sig == *b"CTDA") {
            subs.insert(i, Sub::new(b"CITC", (count(subs, b"CTDA") as u32).to_le_bytes()));
        }
    }
    Ok(())
}

/// Операция массовой правки.
#[derive(Clone, Debug, PartialEq)]
pub enum Bulk {
    /// Задать значение (текст разбирается по типу поля).
    Assign(String),
    Add(f64),
    Mul(f64),
    Prefix(String),
    Suffix(String),
    Replace(String, String),
}

/// Вычислить новое значение листа для массовой правки. `Ok(None)` — менять нечего.
pub fn bulk_value(ty: &Ty, old: &Val, b: &Bulk) -> Result<Option<Val>> {
    let num = |v: f64| -> Result<Val> {
        Ok(match (ty, old) {
            (Ty::Int(i), _) => {
                let (lo, hi) = i.range();
                Val::Int((v.round() as i64).clamp(lo, hi))
            }
            (Ty::Div(..), _) => Val::Div(v),
            (Ty::F32, _) => Val::F32(v as f32),
            _ => bail!(t!("арифметика доступна только для числовых полей")),
        })
    };
    let cur = match old {
        Val::Int(v) => *v as f64,
        Val::Div(v) => *v,
        // Через текст, чтобы 0.1f32 не превращалось в 0.10000000149.
        Val::F32(v) => v.to_string().parse().unwrap_or(*v as f64),
        _ => 0.0,
    };
    let text = |f: &dyn Fn(&str) -> String| match old {
        Val::Str(s) => Ok(Val::Str(f(s))),
        _ => bail!(t!("операция доступна только для текстовых полей")),
    };
    let new = match b {
        Bulk::Add(x) => num(cur + x)?,
        Bulk::Mul(x) => num(cur * x)?,
        Bulk::Prefix(p) => text(&|s| format!("{p}{s}"))?,
        Bulk::Suffix(p) => text(&|s| format!("{s}{p}"))?,
        Bulk::Replace(a, r) => {
            ensure!(!a.is_empty(), t!("не задано, что заменять"));
            text(&|s| s.replace(a.as_str(), r))?
        }
        Bulk::Assign(t) => parse_val(ty, t)?,
    };
    Ok((new != *old).then_some(new))
}

pub fn parse_num(t: &str) -> Result<f64> {
    t.trim().replace(',', ".").parse().with_context(|| tf!("«{t}» — не число"))
}

/// Разобрать текст пользователя в значение поля (кроме ссылок: их разрешает сессия).
pub fn parse_val(ty: &Ty, t: &str) -> Result<Val> {
    Ok(match ty {
        Ty::Int(_) | Ty::Flags(..) => match t.trim().strip_prefix("0x") {
            Some(h) => Val::Int(i64::from_str_radix(h, 16).context(t!("неверное шестнадцатеричное число"))?),
            None => {
                let n = parse_num(t)?;
                ensure!(n.fract() == 0.0, t!("нужно целое число"));
                Val::Int(n as i64)
            }
        },
        Ty::Enum(_, e) => {
            let q = t.trim().to_lowercase();
            match e.items.iter().find(|(k, n)| n.to_lowercase() == q || k.to_string() == q) {
                Some((k, _)) => Val::Int(*k),
                None => bail!(tf!("нет варианта «{t}»")),
            }
        }
        Ty::Div(..) => Val::Div(parse_num(t)?),
        Ty::F32 => Val::F32(parse_num(t)? as f32),
        Ty::ZStr | Ty::LStr | Ty::LenStr2 | Ty::LenStr4 => Val::Str(t.to_string()),
        _ => bail!(t!("это поле нельзя задать текстом")),
    })
}
