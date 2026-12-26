//! Отчёты, для которых нужны файлы: чего не хватает, сколько весит, что лежит зря, что устарело в записях.
use crate::assets::Assets;
use crate::modt::{self, Info};
use crate::needs::{archives, gather};
use crate::nif::Nif;
use crate::scene::Scene;
use anyhow::Result;
use fk_core::bsa::Bsa;
use fk_core::plugin::cut;
use fk_core::reports::{Line, Report, Scope};
use fk_core::session::{EOp, EVal, Key, Session};
use fk_core::stage::Class;
use fk_core::tree::Val;
use fk_core::{sig_str, Sig};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;

/// Сколько весит модель.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weight {
    pub bytes: u64,
    pub tris: usize,
    /// Каждая форма — отдельный вызов рисования.
    pub shapes: usize,
    pub textures: Vec<String>,
}
fn normal(p: &str) -> String {
    Assets::normal(p, if p.to_lowercase().ends_with(".dds") { "textures" } else { "meshes" })
}
/// `Err` — почему не читается.
pub fn weigh(a: &Assets, path: &str) -> Result<Weight, String> {
    let b = a.read(path).map_err(|e| format!("{e:#}"))?.ok_or_else(|| t!("файла нет").to_string())?;
    let n = Nif::read(&b).map_err(|e| tf!("не читается: {e:#}"))?;
    if let Some((i, e)) = n.broken.first() { return Err(tf!("повреждён блок {i}: {e}")) }
    let s = Scene::new(&n);
    let real: Vec<_> = s.meshes.iter().filter(|m| !m.at.wire && !m.at.sign).collect();
    Ok(Weight { bytes: b.len() as u64, tris: real.iter().map(|m| m.tris.len()).sum(), shapes: real.len(), textures: modt::textures(&n) })
}
/// Файлы записей: путь → кто его называет, одной записи достаточно.
fn wanted(s: &Session, scope: Scope) -> Vec<(String, Vec<(Key, Sig)>)> {
    let all: Vec<(String, Key, Sig)> = s.rows.par_iter().filter(|r| r.alive && s.in_scope(r.key, scope)).flat_map_iter(|r| s.paths_in(r.key).into_iter().map(|(f, p)| (normal(&p), r.key, f)).collect::<Vec<_>>()).collect();
    let mut m: FxHashMap<String, Vec<(Key, Sig)>> = Default::default();
    all.into_iter().for_each(|(p, k, f)| m.entry(p).or_default().push((k, f)));
    let mut v: Vec<_> = m.into_iter().collect();
    v.par_sort();
    v
}
/// Чего не хватает: моделей, значков, текстур записей и текстур внутри моделей. Повреждённые модели тоже здесь.
pub fn missing(s: &Session, a: &Assets, scope: Scope) -> Report {
    let mut r = Report::new(&[t!("Файл"), t!("Что не так"), t!("Кому нужен"), t!("Поле")]);
    let list = wanted(s, scope);
    // Текстура нужна многим моделям, а искать её на диске долго: каждая проверяется один раз.
    let read: Vec<Result<Weight, String>> = list.par_iter().map(|(p, _)| if p.ends_with(".nif") { weigh(a, p) } else { a.find(p).map(|_| Weight::default()).ok_or_else(|| t!("файла нет").to_string()) }).collect();
    let mut inside: Vec<&String> = read.iter().filter_map(|w| w.as_ref().ok()).flat_map(|w| &w.textures).collect();
    inside.par_sort();
    inside.dedup();
    let lost: FxHashSet<&String> = inside.into_par_iter().filter(|t| t.ends_with(".dds") && a.find(t).is_none()).collect();
    r.lines = list.par_iter().zip(&read).flat_map_iter(|((p, who), w)| {
        let name = |x: &(Key, Sig)| s.describe(x.0);
        let more = if who.len() > 1 { tf!(" и ещё {}", who.len() - 1) } else { String::new() };
        match w {
            Err(e) => vec![Line { key: Some(who[0].0), cells: vec![p.clone(), e.clone(), name(&who[0]) + &more, sig_str(who[0].1)] }],
            Ok(w) => w.textures.iter().filter(|t| lost.contains(t)).map(|t| Line { key: Some(who[0].0), cells: vec![t.clone(), t!("текстуры нет").into(), format!("{}{more}: {p}", name(&who[0])), sig_str(who[0].1)] }).collect(),
        }
    }).collect();
    r
}
/// Загрузить каждую ячейку целиком, как «Test All Cells»: собрать её объекты, прочитать их модели, проверить навмеш и записи.
/// `inside` — только помещения, как «Test Interior Cells».
pub fn cells(s: &Session, a: &Assets, scope: Scope, inside: bool, c: &crate::making::Course) -> Report {
    use std::sync::atomic::Ordering::Relaxed;
    let mut r = s.cell_faults(scope);
    let home: FxHashSet<Key> = s.map().worlds.iter().flat_map(|w| w.grid.values().copied().chain(w.home)).collect();
    let mut list: Vec<Key> = match scope {
        Scope::All => s.rows.iter().filter(|r| r.alive && r.sig == *b"CELL").map(|r| r.key).chain(home.iter().copied()).collect(),
        // Своя ячейка — та, где плагин хоть что-то менял.
        Scope::Mine => s.active.records.keys().filter_map(|k| if s.sig_of(*k) == Some(*b"CELL") { Some(*k) } else { s.parent(*k).map(|p| p.0) }).filter(|k| s.sig_of(*k) == Some(*b"CELL")).collect(),
    };
    list.retain(|k| !inside || !home.contains(k));
    list.sort_unstable();
    list.dedup();
    if inside { r.lines.retain(|l| l.key.and_then(|k| s.placed(k)).is_some_and(|p| !home.contains(&p.cell))) }
    c.all.store(list.len(), Relaxed);
    // Каждая модель читается один раз, сколько бы ячеек её ни просило.
    let bases: Vec<Vec<(Key, usize)>> = list.par_iter().map(|k| {
        let mut m: FxHashMap<Key, usize> = Default::default();
        s.placed_in(*k).iter().filter(|p| !p.deleted()).filter_map(|p| p.base).for_each(|b| *m.entry(b).or_default() += 1);
        m.into_iter().collect()
    }).collect();
    let mut all: Vec<Key> = bases.iter().flatten().map(|b| b.0).collect();
    all.par_sort_unstable();
    all.dedup();
    let bad: FxHashMap<Key, String> = all.into_par_iter().filter_map(|b| {
        let l = s.look(b);
        if l.path.is_empty() || l.sign || l.actor.is_some() { return None }
        let p = normal(&l.path);
        weigh(a, &p).err().map(|e| (b, format!("{p}: {e}")))
    }).collect();
    let more: Vec<Line> = list.par_iter().zip(&bases).filter(|_| !c.stop.load(Relaxed)).flat_map_iter(|(k, v)| {
        let place = s.describe_nested(*k);
        let mut out: Vec<Line> = v.iter().filter_map(|(b, n)| Some(Line { key: Some(*k), cells: vec![place.clone(), s.describe(*b), tf!("{} (объектов: {n})", bad.get(b)?)] })).collect();
        for n in s.navs_in(*k) {
            for f in s.nav_flaws(n).into_iter().filter(|f| f.kind != fk_core::navcheck::Kind::Parts) { out.push(Line { key: Some(*k), cells: vec![place.clone(), s.describe_nested(n), f.line()] }) }
        }
        c.done.fetch_add(1, Relaxed);
        out
    }).collect();
    r.lines.extend(more);
    r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
    r
}
/// Размеры моделей и сколько раз они стоят в мире.
pub fn sizes(s: &Session, a: &Assets, scope: Scope) -> Report {
    let mut r = Report::new(&[t!("Модель"), t!("КБ"), t!("Треугольников"), t!("Форм"), t!("Текстур"), t!("КБ текстур"), t!("Записей"), t!("Стоит в мире")]);
    let mut uses: FxHashMap<Key, usize> = Default::default();
    s.all_placed(Scope::All).iter().filter_map(|p| p.base).for_each(|b| *uses.entry(b).or_default() += 1);
    r.lines = wanted(s, scope).into_par_iter().filter(|x| x.0.ends_with(".nif")).filter_map(|(p, who)| {
        let w = weigh(a, &p).ok()?;
        let near: u64 = w.textures.iter().filter_map(|t| a.size(t)).sum();
        let mut keys: Vec<Key> = who.iter().map(|x| x.0).collect();
        keys.dedup();
        let n: usize = keys.iter().filter_map(|k| uses.get(k)).sum();
        Some(Line { key: Some(keys[0]), cells: vec![p, (w.bytes / 1024).to_string(), w.tris.to_string(), w.shapes.to_string(), w.textures.len().to_string(), (near / 1024).to_string(), keys.len().to_string(), n.to_string()] })
    }).collect();
    r.lines.par_sort_by_key(|l| std::cmp::Reverse(l.cells[2].parse::<usize>().unwrap_or(0)));
    r
}
/// Что лежит в архиве мода, но не нужно ни его записям, ни моделям, ни скриптам.
pub fn spare(s: &Session, data: &Path, plugins: &[String]) -> Result<Report> {
    let me = s.active_name().to_string();
    let mut r = Report::new(&[t!("Файл"), t!("КБ"), t!("Архив")]);
    // Остальное содержимое архива сборщик тоже перечисляет, чтобы не потерять, но с такой пометкой.
    let need: FxHashSet<String> = gather(s, data, plugins, &me, true)?.list.into_iter().filter(|n| n.why != t!("уже было в архиве мода")).map(|n| n.path).collect();
    for n in archives(&me).iter().filter(|n| data.join(n).is_file()) {
        let b = Bsa::open(&data.join(n))?;
        r.lines.extend(b.names().enumerate().filter(|f| !need.contains(f.1)).map(|(i, f)| Line { key: None, cells: vec![f.into(), (b.size_at(i) / 1024).to_string(), n.clone()] }));
    }
    r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
    Ok(r)
}
/// Поля, в которых рядом с моделью лежит список её текстур.
const PAIRS: [(&Sig, &Sig, &str); 5] = [(b"MODL", b"MODT", "ModelInfo"), (b"MOD2", b"MO2T", ""), (b"MOD3", b"MO3T", ""), (b"MOD4", b"MO4T", ""), (b"MOD5", b"MO5T", "")];
/// Что в записи расходится с её моделью.
#[derive(Clone, Debug, PartialEq)]
pub struct Stale {
    pub key: Key,
    pub model: String,
    pub bounds: Option<[[i16; 3]; 2]>,
    pub info: Option<Vec<u8>>,
}
/// Записи, у которых габариты меньше модели или список текстур не от неё.
pub fn stale(s: &Session, a: &Assets, keys: &[Key]) -> Vec<Stale> {
    let rows: Vec<(Key, String, Option<[[i16; 3]; 2]>, Option<Vec<u8>>)> = keys.par_iter().filter_map(|k| {
        let (mut path, mut b, mut info) = (None, None, None);
        s.peek(*k, &mut |t, d| {
            match &t {
                b"OBND" if d.len() >= 12 => b = Some([0, 6].map(|a| std::array::from_fn(|i| i16::from_le_bytes([d[a + i * 2], d[a + i * 2 + 1]])))),
                t if *t == *PAIRS[0].0 && path.is_none() => path = Some(fk_core::strings::decode(cut(d))),
                t if *t == *PAIRS[0].1 && info.is_none() => info = Some(d.to_vec()),
                _ => {}
            }
            true
        });
        Some((*k, normal(&path.filter(|p| p.to_lowercase().ends_with(".nif"))?), b, info))
    }).collect();
    let mut names: Vec<&String> = rows.iter().map(|r| &r.1).collect();
    names.sort();
    names.dedup();
    let ours: FxHashMap<&String, (Option<[[i16; 3]; 2]>, Info)> = names.into_par_iter().filter_map(|n| { let b = a.read(n).ok()??; Some((n, (modt::bounds(&b).ok()?, modt::info(&b).ok()?))) }).collect();
    rows.iter().filter_map(|(k, p, b, had)| {
        let (box_, info) = ours.get(p)?;
        // CK меряет не всё, что видно в модели: у оружия, например, без следов крови. Поэтому мелкое расхождение — не ошибка.
        let far = |b: &[[i16; 3]; 2], x: &[[i16; 3]; 2]| (0..3).any(|i| { let size = (x[1][i] as i32 - x[0][i] as i32).max(1); let out = (b[0][i] as i32 - x[0][i] as i32).max(x[1][i] as i32 - b[1][i] as i32); out > 4 && out * 5 > size });
        let bounds = match (b, box_) { (Some(b), Some(x)) if s.look(*k).class != Class::Marker && far(b, x) => Some(*x), _ => None };
        let same = |h: &Info| { let set = |i: &Info| { let mut t = i.textures.clone(); t.sort(); t.dedup(); t }; set(h) == set(info) };
        // Пустой список разрешён: игра прочитает текстуры позже. У записей старых версий список другого вида, его не трогаем.
        let info = had.as_ref().and_then(|h| Info::read(h)).filter(|h| !h.textures.is_empty() && !same(h)).map(|_| info.write());
        (bounds.is_some() || info.is_some()).then(|| Stale { key: *k, model: p.clone(), bounds, info })
    }).collect()
}
pub fn stale_report(s: &Session, v: &[Stale]) -> Report {
    let mut r = Report::new(&[t!("Запись"), t!("Модель"), t!("Что устарело")]);
    r.lines = v.iter().map(|x| Line { key: Some(x.key), cells: vec![s.describe(x.key), x.model.clone(), match (&x.bounds, &x.info) { (Some(_), Some(_)) => t!("габариты и список текстур"), (Some(_), None) => t!("габариты меньше модели"), _ => t!("список текстур") }.into()] }).collect();
    r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
    r
}
/// Записать в активный плагин верные габариты и списки текстур одной отменой.
pub fn refresh(s: &mut Session, v: &[Stale]) -> Result<usize> {
    let ops: Vec<(Key, Vec<EOp>)> = v.iter().map(|x| {
        let mut o = vec![];
        if let Some(b) = x.bounds {
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() { for (n, side) in b.iter().enumerate() { o.push(EOp::Set(format!("Bounds.{axis}{}", n + 1), EVal::Val(Val::Int(side[i] as i64)))) } }
        }
        if let Some(i) = &x.info { o.push(EOp::Set(PAIRS[0].2.into(), EVal::Val(Val::Bytes(i.clone())))) }
        (x.key, o)
    }).collect();
    s.edit_many(t!("Обновить габариты и списки текстур"), &ops)?;
    Ok(ops.len())
}
/// Нагрузка ячейки: что и сколько раз в ней стоит и сколько это весит. Последняя строка — всё вместе.
pub fn load(s: &Session, a: &Assets, cells: &[Key]) -> Report {
    let mut r = Report::new(&[t!("Базовый объект"), t!("Тип"), t!("Штук"), t!("Треугольников"), t!("Форм"), t!("КБ модели"), t!("КБ текстур")]);
    let mut count: FxHashMap<Key, usize> = Default::default();
    cells.iter().flat_map(|c| s.placed_in(*c)).filter(|p| !p.deleted() && s.starts_on(p)).filter_map(|p| p.base).for_each(|b| *count.entry(b).or_default() += 1);
    let v: Vec<(Key, usize, Option<Weight>)> = count.into_par_iter().map(|(b, n)| {
        let l = s.look(b);
        (b, n, (!l.path.is_empty() && !l.class.marker()).then(|| weigh(a, &normal(&l.path)).ok()).flatten())
    }).collect();
    let mut seen: FxHashSet<String> = Default::default();
    let mut sum = [0u64; 5];
    let mut lines: Vec<(u64, Line)> = v.into_iter().map(|(b, n, w)| {
        let w = w.unwrap_or_default();
        // Общая текстура в памяти одна, в итог она идёт один раз.
        let tex: u64 = w.textures.iter().filter_map(|t| a.size(t)).sum();
        sum[4] += w.textures.iter().filter(|t| seen.insert(t.to_string())).filter_map(|t| a.size(t)).sum::<u64>();
        let tris = (w.tris * n) as u64;
        for (s, x) in sum.iter_mut().zip([n as u64, tris, (w.shapes * n) as u64, w.bytes]) { *s += x }
        (tris, Line { key: Some(b), cells: vec![s.describe(b), s.sig_of(b).map_or(String::new(), sig_str), n.to_string(), tris.to_string(), (w.shapes * n).to_string(), (w.bytes / 1024).to_string(), (tex / 1024).to_string()] })
    }).collect();
    lines.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cells.cmp(&b.1.cells)));
    r.lines = lines.into_iter().map(|l| l.1).collect();
    r.lines.insert(0, Line { key: None, cells: vec![t!("Всего").into(), String::new(), sum[0].to_string(), sum[1].to_string(), sum[2].to_string(), (sum[3] / 1024).to_string(), (sum[4] / 1024).to_string()] });
    r
}
