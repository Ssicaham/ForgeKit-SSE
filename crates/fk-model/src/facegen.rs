//! Готовая голова NPC, как её делает CK: части головы сдвигаются морфами и складываются в одну модель.
//!
//! Правила измерены на готовых лицах игры (`fk-audit faces`): морф расы берётся целиком, худоба — (100 − вес)/100,
//! ползунок — своя сила у одного из двух морфов пары, нос, глаза и рот — целиком выбранный вариант.
use crate::assets::Assets;
use crate::dds::Texture;
use crate::nif::raw::Raw;
use crate::nif::{Block, Nif, Ref};
use crate::tri::Tri;
use anyhow::{bail, ensure, Context, Result};
use fk_core::face::{Bit, Face};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type V3 = [f32; 3];

/// Ползунки по порядку `NAM9`: морф для отрицательной силы и для положительной.
pub const PAIRS: [(&str, &str); 19] = [
    ("NoseShort", "NoseLong"), ("NoseDown", "NoseUp"), ("JawUp", "JawDown"), ("JawNarrow", "JawWide"), ("JawBack", "JawForward"),
    ("CheeksDown", "CheeksUp"), ("CheeksIn", "CheeksOut"), ("EyesMoveDown", "EyesMoveUp"), ("EyesMoveIn", "EyesMoveOut"),
    ("BrowDown", "BrowUp"), ("BrowIn", "BrowOut"), ("BrowBack", "BrowForward"), ("LipMoveDown", "LipMoveUp"), ("LipMoveIn", "LipMoveOut"),
    ("ChinThin", "ChinWide"), ("ChinMoveUp", "ChinMoveDown"), ("Overbite", "Underbite"), ("EyesBack", "EyesForward"), ("", "VampireMorph"),
];

/// Какие морфы и с какой силой нужны лицу: (номер файла, имя, сила).
pub fn weights(f: &Face) -> Vec<(usize, String, f32)> {
    let mut v = vec![(0, f.kin.clone(), 1.0), (1, "SkinnyMorph".into(), 1.0 - (f.weight / 100.0).clamp(0.0, 1.0))];
    // Последнее число — не ползунок: у большинства NPC там метка «не задано». Клыки включает раса.
    if f.vampire {
        v.push((2, "VampireMorph".into(), 1.0));
    }
    for (x, (minus, plus)) in f.sliders.iter().zip(PAIRS).take(18) {
        let name = if *x < 0.0 { minus } else { plus };
        if *x != 0.0 && !name.is_empty() {
            v.push((2, name.into(), x.abs()));
        }
    }
    for (n, kind) in [(0, "NoseType"), (2, "EyesType"), (3, "LipType")] {
        if f.shapes[n] > 0 {
            v.push((2, format!("{kind}{}", f.shapes[n]), 1.0));
        }
    }
    v.retain(|x| x.2 > 0.0);
    v
}
/// Имя морфа в файле: у бровей перед ним стоит название головы.
fn named(t: &Tri, name: &str) -> Option<usize> {
    t.morphs.iter().position(|m| m.name.eq_ignore_ascii_case(name)).or_else(|| t.morphs.iter().position(|m| m.name.rsplit_once('-').is_some_and(|x| x.1.eq_ignore_ascii_case(name))))
}
/// Где лежат вершины формы: место, шаг, число. У `BSTriShape` с костями они в разделах кожи.
fn spots(kind: &str, shape: &[u8], skin: Option<&[u8]>) -> Result<(bool, usize, usize, usize)> {
    if kind == "BSDynamicTriShape" {
        let (at, n) = dynamic(shape)?;
        return Ok((false, at, 16, n));
    }
    let step = (shape[100] & 15) as usize * 4;
    let size = u32at(shape, 112)? as usize;
    if size > 0 {
        return Ok((false, 116, step, u16::from_le_bytes([shape[110], shape[111]]) as usize));
    }
    let b = skin.context(t!("у формы нет вершин"))?;
    let (size, step) = (u32at(b, 4)? as usize, u32at(b, 8)? as usize);
    ensure!(step >= 12 && size % step == 0 && b.len() >= 20 + size, t!("вершины формы записаны не так, как ожидалось"));
    Ok((true, 20, step, size / step))
}
/// Сдвинуть вершины. Файл с другим числом точек не подходит к модели и пропускается; его номер возвращается.
pub fn morph(pos: &mut [V3], files: &[Option<Arc<Tri>>; 3], w: &[(usize, String, f32)]) -> Vec<usize> {
    let odd: Vec<usize> = (0..3).filter(|i| files[*i].as_ref().is_some_and(|t| t.verts.len() != pos.len())).collect();
    for (f, name, k) in w {
        let Some(t) = files[*f].as_ref().filter(|_| !odd.contains(f)) else { continue };
        let Some(m) = named(t, name).map(|i| &t.morphs[i]) else { continue };
        for (i, p) in pos.iter_mut().enumerate() {
            let d = m.at(i);
            (0..3).for_each(|a| p[a] += d[a] * k);
        }
    }
    odd
}

/// Часть головы с прочитанными файлами.
pub struct Piece<'a> {
    pub bit: &'a Bit,
    pub model: Arc<Raw>,
    pub morphs: [Option<Arc<Tri>>; 3],
}

fn u32at(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(b.get(o..o + 4).context(t!("блок обрезан"))?.try_into().unwrap()))
}
fn put(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
/// Блок без дополнительных данных и анимации: имя, пустой список, нет контроллера. Возвращает место после них.
fn plain(b: &mut Vec<u8>, at: usize) -> Result<usize> {
    let n = u32at(b, at + 4)? as usize;
    ensure!(at + 12 + n * 4 <= b.len(), t!("блок обрезан"));
    b.drain(at + 8..at + 8 + n * 4);
    put(b, at + 4, 0);
    put(b, at + 8, u32::MAX);
    Ok(at + 12)
}
/// Место вершин в `BSDynamicTriShape` после `plain`: начало и число точек.
fn dynamic(b: &[u8]) -> Result<(usize, usize)> {
    // Имя, список, контроллер (12), флаги, место, поворот, размер, столкновения (60), шар (16), три ссылки, описание.
    let o = 12 + 60 + 16 + 12;
    let (nt, nv) = (u16::from_le_bytes([b[o + 8], b[o + 9]]) as usize, u16::from_le_bytes([b[o + 10], b[o + 11]]) as usize);
    let size = u32at(b, o + 12)? as usize;
    let small = u32at(b, o + 16 + size)? as usize;
    let at = o + 20 + size + if small > 0 { nv * 12 + nt * 6 } else { 0 };
    ensure!(u32at(b, at)? as usize == nv * 16 && b.len() >= at + 4 + nv * 16, t!("вершины лица записаны не так, как ожидалось"));
    Ok((at + 4, nv))
}
fn textures(t: &[String]) -> Vec<u8> {
    let mut o = (t.len() as u32).to_le_bytes().to_vec();
    for x in t {
        o.extend((x.len() as u32).to_le_bytes());
        o.extend(x.bytes());
    }
    o
}
fn read_textures(b: &[u8]) -> Result<Vec<String>> {
    let mut o = 4;
    (0..u32at(b, 0)?.min(16)).map(|_| {
        let n = u32at(b, o)? as usize;
        let s = b.get(o + 4..o + 4 + n).context(t!("набор текстур обрезан"))?;
        o += 4 + n;
        Ok(s.iter().map(|c| *c as char).collect())
    }).collect()
}

/// Что вышло и что стоит знать пользователю.
pub struct Built {
    pub nif: Vec<u8>,
    pub notes: Vec<String>,
}

/// Собрать голову. Части идут в том порядке, в котором даны.
pub fn build(f: &Face, pieces: &[Piece]) -> Result<Built> {
    let mut out = Raw { bs: 100, marks: std::array::from_fn(|_| vec![0]), ..Default::default() };
    let mut notes = vec![];
    let w = weights(f);
    out.word(format!("{:08X}.NIF", f.id).as_bytes());
    // Кости всех частей: имя → место из модели. Повороты CK не пишет.
    let mut bones: Vec<(Vec<u8>, V3)> = vec![];
    let mut shapes = vec![];
    for p in pieces {
        let m = &p.model;
        if m.bs != 100 {
            notes.push(tf!("{}: модель {} в формате 2011 года, часть пропущена. Пересохраните её для Special Edition", p.bit.name, p.bit.path));
            continue;
        }
        let shape = |b: &(String, Vec<u8>)| matches!(b.0.as_str(), "BSDynamicTriShape" | "BSTriShape");
        let Some(i) = m.blocks.iter().position(shape) else {
            notes.push(tf!("{}: в модели {} нет формы лица, часть пропущена", p.bit.name, p.bit.path));
            continue;
        };
        if m.blocks.iter().filter(|b| shape(b)).count() > 1 {
            notes.push(tf!("{}: в модели {} несколько форм, взята первая", p.bit.name, p.bit.path));
        }
        shapes.push((p, i));
    }
    ensure!(!shapes.is_empty(), t!("у NPC нет ни одной подходящей части головы"));
    let bone = |bones: &mut Vec<(Vec<u8>, V3)>, m: &Raw, r: u32| -> Result<usize> {
        let (_, b) = m.blocks.get(r as usize).context(t!("кость вне модели"))?;
        let name = m.text(u32at(b, 0)?).context(t!("кость без имени"))?.to_vec();
        let extra = u32at(b, 4)? as usize * 4;
        let at = 16 + extra;
        let t = [f32::from_bits(u32at(b, at)?), f32::from_bits(u32at(b, at + 4)?), f32::from_bits(u32at(b, at + 8)?)];
        Ok(bones.iter().position(|x| x.0 == name).unwrap_or_else(|| {
            bones.push((name, t));
            bones.len() - 1
        }))
    };
    // Сначала все кости: их узлы стоят в файле раньше форм.
    let mut uses: Vec<Vec<usize>> = vec![];
    for (p, i) in &shapes {
        let mut s = p.model.blocks[*i].1.clone();
        plain(&mut s, 0)?;
        let skin = u32at(&s, 88)?;
        let mut v = vec![];
        if let Some((_, b)) = p.model.blocks.get(skin as usize) {
            for k in 0..u32at(b, 12)? as usize {
                v.push(bone(&mut bones, &p.model, u32at(b, 16 + k * 4)?)?);
            }
        }
        uses.push(v);
    }
    let node = |name: u32, t: V3, kids: &[Ref], fade: bool| {
        let mut b = vec![];
        for v in [name, 0, u32::MAX, 0xE] { b.extend(v.to_le_bytes()) }
        for x in t.into_iter().chain([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0]) { b.extend(x.to_le_bytes()) }
        b.extend(u32::MAX.to_le_bytes());
        b.extend((kids.len() as u32).to_le_bytes());
        for k in kids { b.extend(k.to_le_bytes()) }
        b.extend(0u32.to_le_bytes());
        (if fade { "BSFadeNode" } else { "NiNode" }.to_string(), b)
    };
    let face_node = bones.len() as Ref + 1;
    out.blocks.push(node(0, [0.0; 3], &(1..=face_node).collect::<Vec<_>>(), true));
    for (name, t) in &bones {
        let n = out.word(name);
        out.blocks.push(node(n, *t, &[], false));
    }
    let n = out.word(b"BSFaceGenNiNodeSkinned");
    out.blocks.push(node(n, [0.0; 3], &[], false));
    let mut kids: Vec<Ref> = vec![];
    for ((p, i), used) in shapes.iter().zip(&uses) {
        let m = &p.model;
        let mut s = m.blocks[*i].1.clone();
        plain(&mut s, 0)?;
        let refs = [u32at(&s, 88)?, u32at(&s, 92)?, u32at(&s, 96)?];
        let get = |r: u32| m.blocks.get(r as usize).cloned();
        let mut part = get(refs[0]).map(|b| u32at(&b.1, 4)).transpose()?.and_then(get);
        let kind = m.blocks[*i].0.clone();
        let (inside, at, step, nv) = spots(&kind, &s, part.as_ref().map(|p| p.1.as_slice())).with_context(|| p.bit.path.clone())?;
        let at_v = |v: usize, a: usize| at + v * step + a * 4;
        let from: &mut Vec<u8> = if inside { &mut part.as_mut().unwrap().1 } else { &mut s };
        let mut pos: Vec<V3> = (0..nv).map(|v| std::array::from_fn(|a| f32::from_le_bytes(from[at_v(v, a)..][..4].try_into().unwrap()))).collect();
        for odd in morph(&mut pos, &p.morphs, &w) {
            notes.push(tf!("{}: файл морфов {} сделан для другой модели и не применён", p.bit.name, p.bit.morphs[odd]));
        }
        for (v, q) in pos.iter().enumerate() {
            (0..3).for_each(|a| from[at_v(v, a)..][..4].copy_from_slice(&q[a].to_le_bytes()));
        }
        let name = out.word(p.bit.name.as_bytes());
        put(&mut s, 0, name);
        let me = out.blocks.len();
        kids.push(me as Ref);
        out.blocks.push((kind, s));
        let set = |out: &mut Raw, slot: usize, b: Option<(String, Vec<u8>)>| -> usize {
            let n = out.blocks.len();
            put(&mut out.blocks[me].1, 88 + slot * 4, if b.is_some() { n as u32 } else { u32::MAX });
            out.blocks.extend(b);
            n
        };
        if let Some((k, mut b)) = get(refs[0]) {
            let data = get(u32at(&b, 0)?);
            if k == "BSDismemberSkinInstance" {
                // CK отмечает каждую часть тела видимой в редакторе.
                let o = 16 + u32at(&b, 12)? as usize * 4;
                for i in 0..u32at(&b, o)? as usize { b[o + 4 + i * 4] |= 1 }
            }
            put(&mut b, 8, face_node as u32);
            for (j, u) in used.iter().enumerate() { put(&mut b, 16 + j * 4, *u as u32 + 1) }
            let at = set(&mut out, 0, Some((k, b)));
            for (j, x) in [data, part].into_iter().enumerate() {
                let n = out.blocks.len() as u32;
                put(&mut out.blocks[at].1, j * 4, if x.is_some() { n } else { u32::MAX });
                out.blocks.extend(x);
            }
        }
        if let Some((k, mut b)) = get(refs[1]) {
            if k != "BSLightingShaderProperty" {
                bail!(tf!("{}: шейдер {k} у части головы не поддерживается", p.bit.name));
            }
            // Вид шейдера стоит перед именем; имени у него нет.
            let o = plain(&mut b, 4)?;
            put(&mut b, 4, u32::MAX);
            // Флаги (8), сдвиг и размер текстуры (16), ссылка на набор.
            let tex = o + 24;
            let old = get(u32at(&b, tex)?).map(|t| read_textures(&t.1)).transpose()?;
            let kind = u32at(&b, 0)?;
            let set_t = paint(f, p.bit, kind, old);
            // Волосы вдвое ярче, чем в записи; кожа шрамов и ушей — тон NPC.
            let color = match kind {
                6 => f.hair.map(|c| c.map(|x| x as f32 / 255.0 * 2.0)),
                5 => f.skin,
                _ => None,
            };
            if let Some(c) = color {
                let end = b.len() - 12;
                for (a, c) in c.iter().enumerate() { b[end + a * 4..][..4].copy_from_slice(&c.to_le_bytes()) }
            }
            let at = set(&mut out, 1, Some((k, b)));
            let n = out.blocks.len() as u32;
            put(&mut out.blocks[at].1, tex, if set_t.is_some() { n } else { u32::MAX });
            out.blocks.extend(set_t.map(|t| ("BSShaderTextureSet".to_string(), textures(&t))));
        }
        if let Some((k, mut b)) = get(refs[2]) {
            plain(&mut b, 0)?;
            put(&mut b, 0, u32::MAX);
            set(&mut out, 2, Some((k, b)));
        }
    }
    out.blocks[face_node as usize] = node(n, [0.0; 3], &kids, false);
    out.roots = vec![0];
    Ok(Built { nif: out.write(), notes })
}
/// Набор текстур части: из записи, если она его задаёт, иначе из модели. У лица в седьмом месте — окраска NPC.
fn paint(f: &Face, b: &Bit, kind: u32, old: Option<Vec<String>>) -> Option<Vec<String>> {
    let mut t = match (&b.textures, old) {
        (Some(new), old) => {
            let mut t = old.unwrap_or_default();
            t.resize(9, String::new());
            // Место записи → место в модели: кожа и подробности в записи стоят дальше. У лица и шрамов CK берёт из
            // записи четыре первых, у остальных частей только цвет; прочее остаётся из модели.
            for (from, to) in [(0, 0), (1, 1), (3, 2), (4, 3)].into_iter().take(if matches!(kind, 4 | 5) { 4 } else { 1 }) {
                if !new[from].is_empty() { t[to] = new[from].clone() }
            }
            t
        }
        (None, Some(old)) => old,
        (None, None) => return None,
    };
    t.resize(9, String::new());
    if kind == 4 {
        // Лицо без карты подробностей CK рисует с пустой.
        if t[3].is_empty() { t[3] = "Actors\\Character\\Male\\BlankDetailmap.dds".into() }
        t[6] = format!("data\\Textures\\Actors\\Character\\FaceGenData\\FaceTint\\{}\\{:08X}.dds", f.plugin, f.id);
    }
    Some(t)
}

/// Сторона картинки окраски и число её уровней: как у всех готовых в игре.
pub const SIDE: usize = 512;
const LEVELS: usize = 9;

/// Сложить слои окраски. `mask` читает маску: сторона, сторона, точки. Маски берутся по красному цвету.
pub fn blend(f: &Face, mask: &dyn Fn(&str) -> Option<Mask>, notes: &mut Vec<String>) -> Vec<[u8; 4]> {
    // Тон кожи — слой вида 6 поверх серого; без него остаётся тон из записи.
    let skin = f.layers.iter().find(|l| l.kind == 6);
    let base = match (skin, f.skin) {
        (Some(l), _) => std::array::from_fn(|i| 127.5 + (l.color[i] as f32 - 127.5) * l.value),
        (None, Some(s)) => s.map(|x| x * 255.0),
        (None, None) => [127.5; 3],
    };
    let mut c: Vec<[f32; 3]> = vec![base; SIDE * SIDE];
    for l in f.layers.iter().filter(|l| l.kind != 6 && l.value > 0.0) {
        let Some(m) = mask(&l.mask) else {
            notes.push(tf!("нет маски окраски {}", l.mask));
            continue;
        };
        let (w, h, m) = (m.0, m.1, &m.2);
        for (i, c) in c.iter_mut().enumerate() {
            let k = m[(i / SIDE * h / SIDE) * w + i % SIDE * w / SIDE][0] as f32 / 255.0 * l.value;
            (0..3).for_each(|a| c[a] += (l.color[a] as f32 - c[a]) * k);
        }
    }
    c.into_iter().map(|c| [c[0], c[1], c[2], 255.0].map(|x| x.round().clamp(0.0, 255.0) as u8)).collect()
}
/// Картинка окраски в файл DDS: DXT5, девять уровней.
pub fn pack(top: Vec<[u8; 4]>) -> Vec<u8> {
    crate::dds::write(top, SIDE, LEVELS, true)
}
/// Та же картинка без сжатия: для просмотра.
pub fn pack_plain(top: &[[u8; 4]]) -> Vec<u8> {
    let mut o = b"DDS ".to_vec();
    let mut u = |v: u32| o.extend(v.to_le_bytes());
    for v in [124, 0x100F, SIDE as u32, SIDE as u32, SIDE as u32 * 4, 0, 1] { u(v) }
    (0..11).for_each(|_| u(0));
    for v in [32, 0x41, 0, 32, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000] { u(v) }
    for v in [0x1000, 0, 0, 0, 0] { u(v) }
    o.extend(top.as_flattened());
    o
}

/// Наибольшее расхождение вершин двух голов. `None` — в них разные части.
pub fn apart(a: &[u8], b: &[u8]) -> Option<f32> {
    let forms = |x: &[u8]| -> Option<Vec<(String, Vec<V3>)>> {
        let n = Nif::read(x).ok()?;
        let mut v: Vec<_> = n.blocks.into_iter().filter_map(|b| if let Block::Shape(s) = b { Some((s.av.o.name.to_lowercase(), s.verts.pos)) } else { None }).collect();
        v.sort_by(|p, q| p.0.cmp(&q.0));
        Some(v)
    };
    let (a, b) = (forms(a)?, forms(b)?);
    if a.len() != b.len() || a.iter().zip(&b).any(|(p, q)| p.0 != q.0 || p.1.len() != q.1.len()) {
        return None;
    }
    Some(a.iter().zip(&b).flat_map(|(p, q)| p.1.iter().zip(&q.1)).flat_map(|(p, q)| (0..3).map(move |i| (p[i] - q[i]).abs())).fold(0.0, f32::max))
}

type Mask = Arc<(usize, usize, Vec<[u8; 4]>)>;
type Kept<T> = Mutex<HashMap<String, Option<T>>>;
/// Сборка голов по файлам игры. Модели, морфы и маски читаются один раз.
pub struct Shop<'a> {
    a: &'a Assets,
    models: Kept<Arc<Raw>>,
    morphs: Kept<Arc<Tri>>,
    masks: Kept<Mask>,
}
fn once<T: Clone>(kept: &Kept<T>, path: &str, make: impl FnOnce() -> Option<T>) -> Option<T> {
    if let Some(x) = kept.lock().unwrap().get(path) {
        return x.clone();
    }
    let v = make();
    kept.lock().unwrap().insert(path.into(), v.clone());
    v
}
impl<'a> Shop<'a> {
    pub fn new(a: &'a Assets) -> Shop<'a> {
        Shop { a, models: Default::default(), morphs: Default::default(), masks: Default::default() }
    }
    fn bytes(&self, p: &str) -> Option<Vec<u8>> {
        self.a.read(p).ok().flatten()
    }
    pub fn head(&self, f: &Face) -> Result<Built> {
        let mut lost = vec![];
        let mut pieces = vec![];
        for b in f.bits.iter().filter(|b| !b.path.is_empty()) {
            let p = Assets::normal(&b.path, "meshes");
            let Some(model) = once(&self.models, &p, || Raw::read(&self.bytes(&p)?).ok().map(Arc::new)) else {
                lost.push(tf!("{}: нет модели {}", b.name, b.path));
                continue;
            };
            let morphs = std::array::from_fn(|i| {
                if b.morphs[i].is_empty() {
                    return None;
                }
                let p = Assets::normal(&b.morphs[i], "meshes");
                let t = once(&self.morphs, &p, || Tri::read(&self.bytes(&p)?).ok().map(Arc::new));
                if t.is_none() {
                    lost.push(tf!("{}: нет файла морфов {}", b.name, b.morphs[i]));
                }
                t
            });
            pieces.push(Piece { bit: b, model, morphs });
        }
        let mut b = build(f, &pieces).map_err(|e| if lost.is_empty() { e } else { e.context(lost.join("; ")) })?;
        b.notes.splice(0..0, lost);
        Ok(b)
    }
    /// Окраска точками.
    pub fn skin(&self, f: &Face) -> (Vec<[u8; 4]>, Vec<String>) {
        let mut notes = vec![];
        let get = |p: &str| {
            let p = Assets::normal(p, "textures");
            once(&self.masks, &p, || {
                let t = Texture::read(&self.bytes(&p)?).ok()?;
                Some(Arc::new((t.width, t.height, t.pixels().ok()?)))
            })
        };
        (blend(f, &get, &mut notes), notes)
    }
}
