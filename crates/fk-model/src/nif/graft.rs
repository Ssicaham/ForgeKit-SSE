//! Несколько моделей в одной: блоки частей копируются как есть, меняются только ссылки между ними и номера строк.
//!
//! У каждого вида блока известно, где в нём лежат ссылки. Модель с незнакомым блоком не берётся целиком: молча
//! потерять анимацию или частицы хуже, чем отказаться.
use super::raw::Raw;
use super::{Ref, Transform};
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;

/// Места в блоке, где лежат номера других блоков и номера строк.
#[derive(Default, Debug, PartialEq)]
pub struct Links {
    pub refs: Vec<usize>,
    pub texts: Vec<usize>,
}
fn u32at(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(b.get(o..o + 4).context(t!("блок обрезан"))?.try_into().unwrap()))
}
/// Список: число и столько же ссылок. Возвращает место после него.
fn list(b: &[u8], o: usize, l: &mut Links) -> Result<usize> {
    let n = u32at(b, o)? as usize;
    ensure!(n <= b.len() / 4, t!("блок обрезан"));
    l.refs.extend((0..n).map(|i| o + 4 + i * 4));
    Ok(o + 4 + n * 4)
}
/// Имя, дополнительные данные, контроллер.
fn named(b: &[u8], o: usize, l: &mut Links) -> Result<usize> {
    l.texts.push(o);
    let e = list(b, o + 4, l)?;
    l.refs.push(e);
    Ok(e + 4)
}
/// То же, флаги, место, поворот, размер и столкновения.
fn placed(b: &[u8], l: &mut Links) -> Result<usize> {
    let e = named(b, 0, l)?;
    l.refs.push(e + 56);
    Ok(e + 60)
}
/// Место ссылки на дополнительные данные: она стоит за всеми точками.
fn more_data(b: &[u8]) -> Result<usize> {
    let has = |o: usize| b.get(o).map(|x| *x != 0).context(t!("блок обрезан"));
    let n = (u32at(b, 4)? & 0xFFFF) as usize;
    let mut o = 9 + if has(8)? { n * 12 } else { 0 };
    let flags = u32at(b, o)? & 0xFFFF;
    o += 6;
    if has(o)? { o += n * if flags & 0x1000 != 0 { 36 } else { 12 } }
    o += 1 + 16;
    if has(o)? { o += n * 16 }
    o += 1 + if flags & 1 != 0 { n * 8 } else { 0 };
    Ok(o + 2)
}
/// `None` — вид блока незнаком.
pub fn links(kind: &str, b: &[u8]) -> Result<Option<Links>> {
    let mut l = Links::default();
    match kind {
        "BSFadeNode" | "NiNode" | "BSOrderedNode" | "BSValueNode" | "NiBillboardNode" | "BSMultiBoundNode" => {
            let e = placed(b, &mut l)?;
            let e = list(b, e, &mut l)?;
            let e = list(b, e, &mut l)?;
            if kind == "BSMultiBoundNode" { l.refs.push(e) }
        }
        "BSTriShape" => {
            let e = placed(b, &mut l)?;
            l.refs.extend([e + 16, e + 20, e + 24]);
        }
        // Формы старого Skyrim: данные, кожа, материалы (их нет), вид и прозрачность.
        "NiTriShape" | "NiTriStrips" => {
            let e = placed(b, &mut l)?;
            ensure!(u32at(b, e + 8)? == 0, t!("необычные материалы формы"));
            l.refs.extend([e, e + 4, e + 17, e + 21]);
        }
        "NiTriShapeData" | "NiTriStripsData" => l.refs.push(more_data(b)?),
        // Перед именем стоит вид материала.
        "BSLightingShaderProperty" => {
            let e = named(b, 4, &mut l)?;
            l.refs.push(e + 24);
        }
        "BSEffectShaderProperty" | "NiAlphaProperty" => drop(named(b, 0, &mut l)?),
        "BSXFlags" | "BSInvMarker" | "BSBound" | "NiIntegerExtraData" | "NiFloatExtraData" | "NiBooleanExtraData" | "BSFurnitureMarkerNode" => l.texts.push(0),
        "NiStringExtraData" => l.texts.extend([0, 4]),
        "bhkCollisionObject" => l.refs.extend([0, 6]),
        "bhkRigidBody" | "bhkRigidBodyT" => {
            // В конце — число сочленений, сами они и два байта флагов. У статики сочленений нет.
            ensure!(b.len() > 6 && u32at(b, b.len() - 6)? == 0, t!("у тела есть сочленения"));
            l.refs.push(0);
        }
        "bhkMoppBvTreeShape" | "bhkConvexTransformShape" | "bhkTransformShape" | "BSMultiBound" => l.refs.push(0),
        "bhkCompressedMeshShape" => l.refs.extend([0, 52]),
        "bhkListShape" => drop(list(b, 0, &mut l)?),
        "BSShaderTextureSet" | "bhkCompressedMeshShapeData" | "bhkConvexVerticesShape" | "bhkBoxShape" | "bhkSphereShape" | "bhkCapsuleShape" | "BSMultiBoundOBB" | "BSMultiBoundAABB" | "BSMultiBoundSphere" => {}
        _ => return Ok(None),
    }
    ensure!(l.refs.iter().chain(&l.texts).all(|o| o + 4 <= b.len()), t!("блок обрезан"));
    Ok(Some(l))
}
/// Дополнительные данные корня, которые нужны только самому предмету: место в инвентаре, где сидеть.
const OWN: [&str; 4] = ["BSXFlags", "BSInvMarker", "BSBound", "BSFurnitureMarkerNode"];

/// Почему модель нельзя сложить с другими. `None` — можно.
pub fn unfit(r: &Raw) -> Option<String> {
    if r.bs != 100 && r.bs != 83 { return Some(t!("модель не от Skyrim").into()) }
    if r.roots.len() != 1 || !matches!(r.blocks.get(r.roots[0] as usize).map(|b| b.0.as_str()), Some("BSFadeNode" | "NiNode")) { return Some(t!("необычный корень модели").into()) }
    for (k, b) in &r.blocks {
        match links(k, b) {
            Err(e) => return Some(format!("{k}: {e:#}")),
            Ok(None) => return Some(tf!("в модели есть {k}: анимация, частицы или кости не складываются")),
            Ok(Some(l)) => {
                if l.refs.iter().any(|o| u32at(b, *o).is_ok_and(|x| x != u32::MAX && x as usize >= r.blocks.len())) || l.texts.iter().any(|o| u32at(b, *o).is_ok_and(|x| x != u32::MAX && x as usize >= r.strings.len())) {
                    return Some(tf!("{k}: ссылка в никуда"));
                }
            }
        }
    }
    None
}
/// Блоки, до которых не дойти от корня: если они есть, места ссылок определены неверно или файл с мусором.
pub fn stray(r: &Raw) -> Vec<usize> {
    let mut seen = vec![false; r.blocks.len()];
    let mut todo: Vec<usize> = r.roots.iter().map(|x| *x as usize).collect();
    while let Some(i) = todo.pop() {
        if i >= seen.len() || std::mem::replace(&mut seen[i], true) { continue }
        let (k, b) = &r.blocks[i];
        if let Ok(Some(l)) = links(k, b) { todo.extend(l.refs.iter().filter_map(|o| u32at(b, *o).ok()).filter(|x| *x != u32::MAX).map(|x| x as usize)) }
    }
    (0..seen.len()).filter(|i| !seen[*i]).collect()
}
/// Числа узлов `BSValueNode`: номера ламп и огней, которые игра вешает на модель.
pub fn values(r: &Raw) -> Vec<u32> {
    let one = |b: &[u8]| -> Result<u32> { let mut l = Links::default(); let e = placed(b, &mut l)?; let e = list(b, e, &mut l)?; let e = list(b, e, &mut l)?; u32at(b, e) };
    r.blocks.iter().filter(|b| b.0 == "BSValueNode").filter_map(|b| one(&b.1).ok()).collect()
}
/// Есть ли у модели тела столкновений.
pub fn solid(r: &Raw) -> bool {
    r.blocks.iter().any(|b| b.0 == "bhkCollisionObject")
}

pub struct Part<'a> {
    pub model: &'a Raw,
    /// Имя узла в общей модели: по нему сборку потом разбирают.
    pub name: String,
    pub at: Transform,
}
fn node(name: u32, extra: &[u32], t: &Transform, children: &[u32]) -> Vec<u8> {
    let mut o = vec![];
    let p = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
    p(&mut o, name);
    p(&mut o, extra.len() as u32);
    extra.iter().for_each(|e| p(&mut o, *e));
    p(&mut o, u32::MAX);
    p(&mut o, 0x8000E);
    t.t.iter().chain(t.r.iter().flatten()).chain([&t.s]).for_each(|x| o.extend(x.to_le_bytes()));
    p(&mut o, u32::MAX);
    p(&mut o, children.len() as u32);
    children.iter().for_each(|c| p(&mut o, *c));
    p(&mut o, 0);
    o
}
/// Сложить модели в одну. Каждая становится узлом под общим корнем вместе со своими столкновениями.
pub fn join(name: &str, parts: &[Part]) -> Result<Raw> {
    let bs = parts.first().context(t!("складывать нечего"))?.model.bs;
    ensure!(parts.iter().all(|p| p.model.bs == bs), t!("модели старого и нового Skyrim в одну не складываются"));
    let mut out = Raw { bs, marks: [b"ForgeKit\0".to_vec(), b"\0".to_vec(), b"\0".to_vec()], ..Default::default() };
    // Корень и флаги столкновений займут первые места.
    out.blocks = vec![Default::default(), Default::default()];
    let (root, bsx) = (out.word(name.as_bytes()), out.word(b"BSX"));
    let (mut children, mut flags, mut bodies) = (vec![], 0u32, 0);
    // Одинаковые наборы текстур повторяются у каждой копии предмета: хватит одного.
    let mut sets: HashMap<Vec<u8>, u32> = HashMap::new();
    for p in parts {
        if let Some(why) = unfit(p.model) { bail!("{}: {why}", p.name) }
        let top = p.model.roots[0] as usize;
        // Что переезжает: всё, до чего можно дойти, кроме собственных данных корня.
        let own: Vec<usize> = { let (k, b) = &p.model.blocks[top]; let l = links(k, b)?.unwrap(); let n = u32at(b, 4)? as usize; l.refs[..n].iter().filter_map(|o| u32at(b, *o).ok()).map(|x| x as usize).filter(|i| p.model.blocks.get(*i).is_some_and(|b| OWN.contains(&b.0.as_str()))).collect() };
        flags |= own.iter().filter(|i| p.model.blocks[**i].0 == "BSXFlags").filter_map(|i| u32at(&p.model.blocks[*i].1, 4).ok()).fold(0, |a, b| a | b);
        let lost = stray(p.model);
        let mut to = vec![u32::MAX; p.model.blocks.len()];
        for (i, (k, b)) in p.model.blocks.iter().enumerate() {
            if own.contains(&i) || lost.contains(&i) { continue }
            if k == "BSShaderTextureSet" {
                if let Some(x) = sets.get(b) { to[i] = *x; continue }
                sets.insert(b.clone(), out.blocks.len() as u32);
            }
            to[i] = out.blocks.len() as u32;
            out.blocks.push((if i == top { "NiNode".into() } else { k.clone() }, vec![]));
        }
        bodies += p.model.blocks.iter().enumerate().filter(|(i, b)| b.0 == "bhkCollisionObject" && to[*i] != u32::MAX).count();
        let words: Vec<u32> = p.model.strings.iter().map(|s| out.word(s)).collect();
        for (i, (k, b)) in p.model.blocks.iter().enumerate() {
            let at = to[i] as usize;
            if to[i] == u32::MAX || !out.blocks[at].1.is_empty() { continue }
            let mut b = b.clone();
            let l = links(k, &b)?.unwrap();
            for o in l.refs { let x = u32at(&b, o)?; if x != u32::MAX { b[o..o + 4].copy_from_slice(&to[x as usize].to_le_bytes()) } }
            for o in l.texts { let x = u32at(&b, o)?; if x != u32::MAX { b[o..o + 4].copy_from_slice(&words[x as usize].to_le_bytes()) } }
            if i == top {
                // Место корня игра не смотрит: оно задаётся объектом в мире. Здесь его занимает место части.
                b[..4].copy_from_slice(&out.word(p.name.as_bytes()).to_le_bytes());
                let e = 12 + u32at(&b, 4)? as usize * 4 + 4;
                for (n, x) in p.at.t.iter().chain(p.at.r.iter().flatten()).chain([&p.at.s]).enumerate() { b[e + n * 4..e + n * 4 + 4].copy_from_slice(&x.to_le_bytes()) }
                children.push(to[i]);
                // Ссылки на собственные данные корня опустели: такие записи из списка убираются.
                let n = u32at(&b, 4)? as usize;
                let keep: Vec<u8> = (0..n).map(|i| 8 + i * 4).filter(|o| u32at(&b, *o).is_ok_and(|x| x != u32::MAX)).flat_map(|o| b[o..o + 4].to_vec()).collect();
                let tail = b.split_off(8 + n * 4);
                b.truncate(4);
                b.extend((keep.len() as u32 / 4).to_le_bytes());
                b.extend(keep);
                b.extend(tail);
            }
            out.blocks[at].1 = b;
        }
    }
    // Так у моделей игры: с одним телом стоит 130, с несколькими — 10, то есть восьмой бит сменяется четвёртым.
    if bodies > 1 { flags = flags & !0x80 | 8 }
    out.blocks[0] = ("BSFadeNode".into(), node(root, &[1], &Transform::default(), &children));
    out.blocks[1] = ("BSXFlags".into(), [bsx.to_le_bytes(), flags.to_le_bytes()].concat());
    out.roots = vec![0 as Ref];
    Ok(out)
}
/// Части собранной модели: имя узла и его место. Обратное к [`join`].
pub fn split(r: &Raw) -> Vec<(String, Transform)> {
    let top = || -> Result<Vec<(String, Transform)>> {
        let (k, b) = r.blocks.get(*r.roots.first().context("")? as usize).context("")?;
        let mut l = Links::default();
        ensure!(k == "BSFadeNode");
        let e = placed(b, &mut l)?;
        (0..u32at(b, e)? as usize).map(|i| {
            let (k, b) = r.blocks.get(u32at(b, e + 4 + i * 4)? as usize).context("")?;
            ensure!(k == "NiNode");
            let name = String::from_utf8_lossy(r.text(u32at(b, 0)?).context("")?).to_string();
            let o = 12 + u32at(b, 4)? as usize * 4 + 4;
            let f = |i: usize| -> Result<f32> { Ok(f32::from_bits(u32at(b, o + i * 4)?)) };
            let mut t = Transform::default();
            for i in 0..3 { t.t[i] = f(i)?; for j in 0..3 { t.r[i][j] = f(3 + i * 3 + j)? } }
            t.s = f(12)?;
            Ok((name, t))
        }).collect()
    };
    top().unwrap_or_default()
}
