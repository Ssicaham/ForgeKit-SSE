//! Правка земли кистью: высоты, текстуры, цвет. Точки считаются по всему миру, поэтому кисть не замечает границ ячеек.
//!
//! Правила сверены со всей землёй игры (`fk-audit ground … land`): точки на общей кромке записаны у обоих соседей
//! одинаково; нормаль — среднее нормалей треугольников вокруг точки; доли слоёв складываются, остаток достаётся основе;
//! слои четверти нумеруются подряд с нуля; в записи доли идут по порядку точек, нулевых нет.
use crate::land::{Coat, Land, Plot, Soil, HALF, SIDE, STEP};
use crate::plugin::{u32at, Rec, RecHeader, Sub, F_COMPRESSED};
use crate::session::{key, Key, Session};
use crate::world::TEMPORARY;
use anyhow::{ensure, Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Высота хранится шагами по 8 единиц, разность соседей — одним байтом со знаком.
const UNIT: f32 = 8.0;
const STEEP: f32 = 127.0 * UNIT;
/// Шейдер земли смешивает шесть текстур: основу и пять слоёв.
pub const COATS: usize = 5;

/// Точка земли в мире: номер вдоль каждой оси, шаг 128 единиц.
pub type Dot = (i32, i32);

pub struct Tile {
    pub cell: Key,
    pub land: Key,
    pub soil: Soil,
    pub hide: u8,
    changed: bool,
}
/// Земля нескольких ячеек на время правки.
pub struct Ground {
    pub world: Key,
    pub tiles: BTreeMap<(i32, i32), Tile>,
    known: FxHashMap<Option<Key>, ([String; 2], f32)>,
    /// Четверти, в которые новая текстура уже не поместилась.
    pub full: usize,
}

/// Кисть: середина и радиус в единицах мира, доля радиуса, на которой сила спадает до нуля.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub at: [f32; 2],
    pub radius: f32,
    /// 0 — резкий край, 1 — спад от самой середины.
    pub falloff: f32,
}
impl Brush {
    /// Точки под кистью и сила в каждой, от 0 до 1.
    pub fn dots(&self) -> Vec<(Dot, f32)> {
        let r = self.radius.max(1.0);
        let lo = |i: usize| ((self.at[i] - r) / STEP).ceil() as i32;
        let hi = |i: usize| ((self.at[i] + r) / STEP).floor() as i32;
        let mut v: Vec<(Dot, f32)> = (lo(1)..=hi(1)).flat_map(|y| (lo(0)..=hi(0)).map(move |x| (x, y))).filter_map(|d| {
            let k = self.force([d.0 as f32 * STEP, d.1 as f32 * STEP]);
            (k > 0.0).then_some((d, k))
        }).collect();
        // Кисть меньше шага сетки правит одну ближайшую точку.
        if v.is_empty() {
            v.push((((self.at[0] / STEP).round() as i32, (self.at[1] / STEP).round() as i32), 1.0));
        }
        v
    }
    pub fn force(&self, p: [f32; 2]) -> f32 {
        let far = ((p[0] - self.at[0]).powi(2) + (p[1] - self.at[1]).powi(2)).sqrt() / self.radius.max(1.0);
        if far > 1.0 {
            return 0.0;
        }
        let core = 1.0 - self.falloff.clamp(0.0, 1.0);
        let k = if far <= core { 1.0 } else { 1.0 - (far - core) / (1.0 - core).max(1e-6) };
        // Плавный край без излома.
        k * k * (3.0 - 2.0 * k)
    }
}

/// Ячейки, в которых записана эта точка, и её место в каждой: на кромке их две, в углу — четыре.
pub(crate) fn homes((x, y): Dot) -> Vec<((i32, i32), usize)> {
    let one = |v: i32| { let (c, r) = (v.div_euclid(32), v.rem_euclid(32)); if r == 0 { vec![(c, 0), (c - 1, 32)] } else { vec![(c, r)] } };
    one(y).into_iter().flat_map(|(cy, j)| one(x).into_iter().map(move |(cx, i)| ((cx, cy), j as usize * SIDE + i as usize))).collect()
}
/// Четверти, в которых записана точка ячейки: номер четверти и место в ней.
fn quarters(at: usize) -> Vec<(usize, usize)> {
    let one = |v: usize| match v { 16 => vec![(0, 16), (1, 0)], v if v < 16 => vec![(0, v)], v => vec![(1, v - 16)] };
    one(at / SIDE).into_iter().flat_map(|(q, j)| one(at % SIDE).into_iter().map(move |(p, i)| (q * 2 + p, j * HALF + i))).collect()
}

impl Ground {
    pub fn height(&self, d: Dot) -> Option<f32> {
        homes(d).into_iter().find_map(|(c, i)| self.tiles.get(&c).map(|t| t.soil.heights[i]))
    }
    fn put_height(&mut self, d: Dot, h: f32) {
        for (c, i) in homes(d) {
            if let Some(t) = self.tiles.get_mut(&c) {
                t.soil.heights[i] = h;
                t.changed = true;
            }
        }
    }
    /// Поставить точки на новые высоты. Слишком крутой склон запись не вместит: он выравнивается до самого крутого из возможных.
    pub fn set_heights(&mut self, new: &[(Dot, f32)]) {
        let mut at: FxHashMap<Dot, f32> = new.iter().filter(|x| self.height(x.0).is_some()).map(|x| (x.0, (x.1 / UNIT).round() * UNIT)).collect();
        for _ in 0..64 {
            let mut calm = true;
            for (d, _) in new {
                let Some(h) = at.get(d).copied() else { continue };
                let near = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter_map(|s| { let n = (d.0 + s.0, d.1 + s.1); at.get(&n).copied().or_else(|| self.height(n)) });
                let (lo, hi) = near.fold((f32::MIN, f32::MAX), |(a, b), n| (a.max(n - STEEP), b.min(n + STEEP)));
                let k = if lo <= hi { h.clamp(lo, hi) } else { (lo + hi) / 2.0 };
                if k != h {
                    at.insert(*d, k);
                    calm = false;
                }
            }
            if calm {
                break;
            }
        }
        let moved: Vec<Dot> = at.iter().filter(|(d, h)| self.height(**d) != Some(**h)).map(|x| *x.0).collect();
        for d in &moved {
            self.put_height(*d, at[d]);
        }
        self.smooth_normals(&moved);
    }
    /// Нормали точек, вокруг которых изменились высоты.
    fn smooth_normals(&mut self, moved: &[Dot]) {
        let all: FxHashSet<Dot> = moved.iter().flat_map(|d| (-1..=1).flat_map(move |y| (-1..=1).map(move |x| (d.0 + x, d.1 + y)))).collect();
        let new: Vec<(Dot, [i8; 3])> = all.into_iter().filter_map(|d| Some((d, self.normal(d)?))).collect();
        for (d, n) in new {
            for (c, i) in homes(d) {
                if let Some(t) = self.tiles.get_mut(&c) {
                    if t.soil.normals[i] != n {
                        t.soil.normals[i] = n;
                        t.changed = true;
                    }
                }
            }
        }
    }
    /// Пересчитать нормали целых ячеек. Возвращает, у скольких из них нашлись другие.
    pub fn renew_normals(&mut self, grids: &[(i32, i32)]) -> usize {
        let was: Vec<Option<Vec<[i8; 3]>>> = grids.iter().map(|g| self.tiles.get(g).map(|t| t.soil.normals.clone())).collect();
        let side = SIDE as i32 - 1;
        let all: Vec<Dot> = grids.iter().flat_map(|g| (0..=side).flat_map(move |y| (0..=side).map(move |x| (g.0 * side + x, g.1 * side + y)))).collect();
        self.smooth_normals(&all);
        grids.iter().zip(was).filter(|(g, w)| self.tiles.get(g).map(|t| &t.soil.normals) != w.as_ref()).count()
    }
    /// Высоты кромки, которые уже решены: их получают все, у кого эти точки есть.
    pub(crate) fn trust(&mut self, edge: &[(Dot, f32)]) {
        for (d, h) in edge {
            if homes(*d).iter().any(|(c, i)| self.tiles.get(c).is_some_and(|t| t.soil.heights[*i] != *h)) { self.put_height(*d, *h) }
        }
        self.smooth_normals(&edge.iter().map(|x| x.0).collect::<Vec<_>>());
    }
    pub fn normal(&self, d: Dot) -> Option<[i8; 3]> {
        normal_at(&|d| self.height(d), d)
    }

    /// Поднять или опустить на `by` в середине кисти.
    pub fn raise(&mut self, b: &Brush, by: f32) {
        let new: Vec<(Dot, f32)> = b.dots().into_iter().filter_map(|(d, k)| Some((d, self.height(d)? + by * k))).collect();
        self.set_heights(&new);
    }
    /// Подвинуть к высоте `to` на долю `power`.
    pub fn level(&mut self, b: &Brush, to: f32, power: f32) {
        let new: Vec<(Dot, f32)> = b.dots().into_iter().filter_map(|(d, k)| { let h = self.height(d)?; Some((d, toward(h, to, k * power))) }).collect();
        self.set_heights(&new);
    }
    /// Сгладить: каждая точка идёт к среднему соседей.
    pub fn soften(&mut self, b: &Brush, power: f32) {
        let new: Vec<(Dot, f32)> = b.dots().into_iter().filter_map(|(d, k)| {
            let h = self.height(d)?;
            let near: Vec<f32> = (-1..=1).flat_map(|y| (-1..=1).map(move |x| (d.0 + x, d.1 + y))).filter_map(|n| self.height(n)).collect();
            Some((d, toward(h, near.iter().sum::<f32>() / near.len() as f32, k * power)))
        }).collect();
        self.set_heights(&new);
    }
    /// Неровности: у каждой точки свой постоянный сдвиг, поэтому повторный мазок их усиливает, а не перемешивает.
    pub fn roughen(&mut self, b: &Brush, by: f32) {
        let new: Vec<(Dot, f32)> = b.dots().into_iter().filter_map(|(d, k)| {
            let n = (d.0 as u32).wrapping_mul(0x9E37_79B1) ^ (d.1 as u32).wrapping_mul(0x85EB_CA77);
            let n = (n ^ n >> 15).wrapping_mul(0xC2B2_AE3D);
            Some((d, self.height(d)? + by * k * ((n >> 16) as f32 / 32_767.5 - 1.0)))
        }).collect();
        self.set_heights(&new);
    }

    /// Покрасить текстурой: под серединой кисти её доля доходит до `most`, мазок приближает её на `power`.
    pub fn paint(&mut self, b: &Brush, texture: Option<Key>, most: f32, power: f32) {
        self.full = 0;
        let mut full: FxHashSet<((i32, i32), usize)> = FxHashSet::default();
        for (d, k) in b.dots() {
            for (c, at) in homes(d) {
                let Some(t) = self.tiles.get_mut(&c) else { continue };
                for (q, i) in quarters(at) {
                    let p = &mut t.soil.quads[q];
                    let k = k * power;
                    if p.base == texture {
                        // Основа видна там, где слоёв нет.
                        p.coats.iter_mut().for_each(|c| c.weight[i] *= 1.0 - k * most);
                        t.changed = true;
                        continue;
                    }
                    let j = match p.coats.iter().position(|c| c.texture == texture) {
                        Some(j) => j,
                        None => {
                            p.coats.retain(|c| c.weight.iter().any(|w| *w > 0.0));
                            if p.coats.len() >= COATS {
                                full.insert((c, q));
                                continue;
                            }
                            p.coats.push(Coat { texture, weight: vec![0.0; HALF * HALF] });
                            p.coats.len() - 1
                        }
                    };
                    let was = p.coats[j].weight[i];
                    let now = if was < most { (was + k).min(most) } else { was };
                    p.coats[j].weight[i] = now;
                    let rest: f32 = p.coats.iter().enumerate().filter(|c| c.0 != j).map(|c| c.1.weight[i]).sum();
                    if rest > 1.0 - now {
                        let f = (1.0 - now) / rest;
                        p.coats.iter_mut().enumerate().filter(|c| c.0 != j).for_each(|c| c.1.weight[i] *= f);
                    }
                    t.changed = true;
                }
            }
        }
        self.full = full.len();
    }
    /// Покрасить вершины: цвет умножается на текстуру.
    pub fn tint(&mut self, b: &Brush, color: [u8; 3], power: f32) {
        for (d, k) in b.dots() {
            for (c, at) in homes(d) {
                let Some(t) = self.tiles.get_mut(&c) else { continue };
                let v = &mut t.soil.colors.get_or_insert_with(|| vec![[255; 3]; SIDE * SIDE])[at];
                *v = std::array::from_fn(|i| toward(v[i] as f32, color[i] as f32, k * power).round() as u8);
                t.changed = true;
            }
        }
    }
    /// Самая заметная текстура в точке.
    pub fn texture_at(&self, p: [f32; 2]) -> Option<Option<Key>> {
        let d = ((p[0] / STEP).round() as i32, (p[1] / STEP).round() as i32);
        let (c, at) = homes(d).into_iter().find(|h| self.tiles.contains_key(&h.0))?;
        let (q, i) = quarters(at)[0];
        let q = &self.tiles[&c].soil.quads[q];
        let rest = 1.0 - q.coats.iter().map(|c| c.weight[i]).sum::<f32>();
        let best = q.coats.iter().max_by(|a, b| a.weight[i].total_cmp(&b.weight[i]));
        Some(best.filter(|b| b.weight[i] > rest).map_or(q.base, |b| b.texture))
    }
    /// Сделать текстуру основой четверти, в которой лежит точка.
    pub fn set_base(&mut self, p: [f32; 2], texture: Option<Key>) {
        let (x, y) = ((p[0] / STEP).floor() as i32, (p[1] / STEP).floor() as i32);
        let q = (y.rem_euclid(32) / 16 * 2 + x.rem_euclid(32) / 16) as usize;
        if let Some(t) = self.tiles.get_mut(&(x.div_euclid(32), y.div_euclid(32))) {
            t.soil.quads[q].base = texture;
            t.soil.quads[q].coats.retain(|c| c.texture != texture);
            t.changed = true;
        }
    }
    /// Подвести землю ячеек `now` к этим высотам на кромке: чем дальше от неё, тем слабее. Полоса тем шире, чем больше
    /// разница, иначе склон не поместился бы в запись. Высота на самой кромке у всех соседей одна.
    pub(crate) fn lean(&mut self, now: &FxHashSet<(i32, i32)>, edge: &FxHashMap<Dot, f32>) {
        let own = |g: &Ground, d: Dot| homes(d).into_iter().filter(|(c, _)| now.contains(c)).find_map(|(c, i)| g.tiles.get(&c).map(|t| t.soil.heights[i]));
        let gap: Vec<(Dot, f32)> = edge.iter().filter_map(|(d, h)| Some((*d, h - own(self, *d)?))).collect();
        let Some(band) = band(&gap) else { return };
        let mut new: Vec<(Dot, f32)> = pull(&gap, band).into_iter().filter(|(d, _)| !edge.contains_key(d)).filter_map(|(d, k)| Some((d, own(self, d)? + k))).collect();
        new.sort_unstable_by_key(|x| x.0);
        edge.iter().for_each(|(d, h)| self.put_height(*d, *h));
        self.set_heights(&new);
        self.smooth_normals(&edge.keys().copied().collect::<Vec<_>>());
    }
    pub fn changed(&self) -> bool {
        self.tiles.values().any(|t| t.changed)
    }
    /// Земля для рисования: только ячейки, которых коснулась кисть.
    pub fn lands(&mut self, s: &Session) -> Vec<Arc<Land>> {
        let known = &mut self.known;
        self.tiles.iter().filter(|t| t.1.changed).map(|(g, t)| Arc::new(s.show_soil(&t.soil, t.land, *g, t.hide, known))).collect()
    }
}
/// Среднее нормалей треугольников вокруг точки. Диагонали квадратов чередуются, как в самой игре.
pub(crate) fn normal_at(height: &impl Fn(Dot) -> Option<f32>, (x, y): Dot) -> Option<[i8; 3]> {
    const RING: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
    let h = height((x, y))?;
    let used = RING.iter().filter(|r| (x + y).rem_euclid(2) == 0 || r.0 == 0 || r.1 == 0);
    // За краем открытой земли соседей нет: считаем её продолжением той же плоскости.
    let p: Vec<[f32; 3]> = used.map(|r| [r.0 as f32 * STEP, r.1 as f32 * STEP, height((x + r.0, y + r.1)).map_or_else(|| height((x - r.0, y - r.1)).map_or(0.0, |o| h - o), |n| n - h)]).collect();
    let mut n = [0.0f32; 3];
    for i in 0..p.len() {
        let (u, v) = (p[i], p[(i + 1) % p.len()]);
        let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = c.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        (0..3).for_each(|k| n[k] += c[k] / l);
    }
    let l = n.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    Some(n.map(|v| (v / l * 127.0).round() as i8))
}
/// Ширина полосы сглаживания в точках: чем больше разница высот, тем шире.
pub(crate) fn band(gap: &[(Dot, f32)]) -> Option<i32> {
    let most = gap.iter().map(|g| g.1.abs()).fold(0.0, f32::max);
    (most > 0.0).then(|| ((most * 1.5 / 800.0).ceil() as i32).clamp(12, 64))
}
/// Насколько сдвинуть точки вокруг кромки, чтобы земля плавно к ней подошла: решает ближайшая точка кромки.
pub(crate) fn pull(gap: &[(Dot, f32)], band: i32) -> FxHashMap<Dot, f32> {
    let mut near: FxHashMap<Dot, (i32, f32)> = FxHashMap::default();
    for (d, k) in gap {
        for y in -band..=band {
            for x in -band..=band {
                let (p, far) = ((d.0 + x, d.1 + y), x * x + y * y);
                if far < band * band && near.get(&p).is_none_or(|o| far < o.0 || far == o.0 && k.abs() > o.1.abs()) { near.insert(p, (far, *k)); }
            }
        }
    }
    near.into_iter().map(|(d, (far, k))| { let t = 1.0 - (far as f32).sqrt() / band as f32; (d, k * t * t * (3.0 - 2.0 * t)) }).collect()
}
fn toward(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k.clamp(0.0, 1.0)
}

/// Высоты в виде разностей. Первая точка строки отсчитывается от начала прошлой строки, остальные — от соседа слева.
pub fn pack_heights(h: &[f32], tail: [u8; 3]) -> Result<Vec<u8>> {
    let at = |x: usize, y: usize| (h[y * SIDE + x] / UNIT) as f64;
    // Дробная часть общего начала сохраняется: у земли игры она бывает не нулевой.
    let start = at(0, 0);
    let mut o = (start as f32).to_le_bytes().to_vec();
    let mut row = start;
    for y in 0..SIDE {
        let mut was = row;
        for x in 0..SIDE {
            let d = (at(x, y) - was).round();
            ensure!((-128.0..=127.0).contains(&d), t!("слишком крутой склон: запись земли его не вместит"));
            o.push(d as i8 as u8);
            was += d;
            if x == 0 {
                row = was;
            }
        }
    }
    o.extend(tail);
    Ok(o)
}

impl Session {
    /// Земля ячеек вокруг для правки. Мир может брать её у родителя: тогда правится земля родителя.
    pub fn open_ground(&self, world: Key, grids: &[(i32, i32)]) -> Ground {
        let from = self.lender(world, 0);
        let tiles = grids.iter().filter_map(|g| {
            let cell = self.grid_cell(from, *g)?;
            let land = self.land_of(cell)?;
            let own = self.grid_cell(world, *g).unwrap_or(cell);
            Some((*g, Tile { cell, land, soil: self.soil(land)?, hide: self.hidden_quads(own), changed: false }))
        }).collect();
        Ground { world, tiles, known: Default::default(), full: 0 }
    }
    /// Записать правку земли одним шагом отмены.
    pub fn save_ground(&mut self, g: &Ground, what: &str) -> Result<()> {
        self.txn(tf!("Земля: {what}"), None, |s| s.write_ground(g))
    }
    pub(crate) fn write_ground(&mut self, g: &Ground) -> Result<()> {
        g.tiles.values().filter(|t| t.changed).try_for_each(|t| self.write_soil(t.land, &t.soil))
    }
    pub(crate) fn write_soil(&mut self, k: Key, l: &Soil) -> Result<()> {
        self.grab(k)?;
        // Мастера добавляем заранее: номера записей ниже уже окончательные.
        let mut forms: FxHashMap<Key, u32> = FxHashMap::default();
        for t in l.quads.iter().flat_map(|q| q.base.into_iter().chain(q.coats.iter().filter_map(|c| c.texture))) {
            self.local_or_add(t)?;
        }
        for t in l.quads.iter().flat_map(|q| q.base.into_iter().chain(q.coats.iter().filter_map(|c| c.texture))) {
            forms.insert(t, self.local(t).unwrap());
        }
        let r = self.active.records[&k].clone();
        let old = r.subs()?;
        let find = |s: &[u8; 4]| old.iter().find(|x| x.sig == *s).map(|x| &x.data);
        let tail = find(b"VHGT").and_then(|d| d.get(4 + SIDE * SIDE..4 + SIDE * SIDE + 3)).map_or([0; 3], |t| [t[0], t[1], t[2]]);
        let coats = l.quads.iter().any(|q| q.base.is_some() || !q.coats.is_empty());
        let was = find(b"DATA").filter(|d| d.len() >= 4).map_or(0x19, |d| u32at(d, 0));
        let flags = was & !6 | 1 | (l.colors.is_some() as u32) << 1 | (coats as u32) << 2;
        let mut subs = vec![Sub::new(b"DATA", flags.to_le_bytes().to_vec()), Sub::new(b"VNML", l.normals.iter().flatten().map(|x| *x as u8).collect::<Vec<u8>>()), Sub::new(b"VHGT", pack_heights(&l.heights, tail)?)];
        if let Some(c) = &l.colors {
            subs.push(Sub::new(b"VCLR", c.iter().flatten().copied().collect::<Vec<u8>>()));
        }
        let form = |t: Option<Key>| t.map_or(0, |t| forms[&t]).to_le_bytes();
        for (q, p) in l.quads.iter().enumerate() {
            if p.base.is_some() {
                subs.push(Sub::new(b"BTXT", [&form(p.base)[..], &[q as u8, 0, 0xFF, 0xFF]].concat()));
            }
            for (i, c) in p.coats.iter().filter(|c| c.weight.iter().any(|w| *w > 0.0)).enumerate() {
                subs.push(Sub::new(b"ATXT", [&form(c.texture)[..], &[q as u8, 0], &(i as u16).to_le_bytes()].concat()));
                subs.push(Sub::new(b"VTXT", c.weight.iter().enumerate().filter(|w| *w.1 > 0.0).flat_map(|(i, w)| [&(i as u32).to_le_bytes()[..], &w.to_le_bytes()].concat()).collect::<Vec<u8>>()));
            }
        }
        // Чего программа не знает, остаётся как было.
        subs.extend(old.iter().filter(|x| !matches!(&x.sig, b"DATA" | b"VNML" | b"VHGT" | b"VCLR" | b"BTXT" | b"ATXT" | b"VTXT")).cloned());
        self.put(k, Some(r.with_subs(&subs)));
        Ok(())
    }
    /// Ровная земля в квадрате мира, где её ещё нет: на высоте земли по умолчанию этого мира.
    pub fn create_land(&mut self, world: Key, grid: (i32, i32)) -> Result<Key> {
        ensure!(self.lender(world, 0) == world, t!("этот мир берёт землю у родителя: правьте её там"));
        self.txn(t!("Земля: создать").into(), None, |s| {
            let spot = crate::world::Spot { pos: [(grid.0 as f32 + 0.5) * 4096.0, (grid.1 as f32 + 0.5) * 4096.0, 0.0], ..Default::default() };
            let (cell, _) = s.owner_for(crate::place::Site::World(world), &spot, false)?;
            ensure!(s.land_of(cell).is_none(), t!("земля здесь уже есть"));
            let mut h = 0.0;
            s.peek(world, &mut |x, d| {
                if x == *b"DNAM" && d.len() >= 4 {
                    h = f32::from_bits(u32at(d, 0));
                }
                true
            });
            // Кромка нового куска встаёт вровень с соседями: щели между ячейками не будет.
            let mut near = s.open_ground(world, &[(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)].map(|d| (grid.0 + d.0, grid.1 + d.1)));
            let h = (h / UNIT).round() * UNIT;
            let k = s.blank_land(cell)?;
            let soil = Soil { heights: vec![h; SIDE * SIDE], normals: vec![[0, 0, 127]; SIDE * SIDE], colors: None, quads: std::array::from_fn(|_| Plot::default()) };
            let edge: FxHashMap<Dot, f32> = (0..SIDE * SIDE).filter(|i| { let (x, y) = (i % SIDE, i / SIDE); x == 0 || y == 0 || x == 32 || y == 32 }).filter_map(|i| { let d = (grid.0 * 32 + (i % SIDE) as i32, grid.1 * 32 + (i / SIDE) as i32); Some((d, near.height(d)?)) }).collect();
            near.tiles.insert(grid, Tile { cell, land: k, soil, hide: 0, changed: true });
            near.lean(&[grid].into_iter().collect(), &edge);
            let all: Vec<Dot> = (0..SIDE as i32).flat_map(|y| (0..SIDE as i32).map(move |x| (grid.0 * 32 + x, grid.1 * 32 + y))).collect();
            near.smooth_normals(&all);
            near.tiles.values().filter(|t| t.changed).try_for_each(|t| s.write_soil(t.land, &t.soil))?;
            Ok(k)
        })
    }
    /// Пустая запись земли; высоты в неё ещё предстоит записать.
    pub(crate) fn blank_land(&mut self, cell: Key) -> Result<Key> {
        let k = key(self.active.idx, self.alloc_id()?);
        self.set_parent(k, Some((cell, TEMPORARY)));
        let head = RecHeader { sig: *b"LAND", flags: F_COMPRESSED, form_id: self.local(k).context(t!("нет номера"))?, vcs: 0, version: 44, unk: 0 };
        self.put(k, Some(Rec { h: head, payload: Default::default() }.with_subs(&[])));
        Ok(k)
    }
    /// Какие четверти земли спрятаны, сразу все.
    pub(crate) fn set_hidden(&mut self, cell: Key, hide: u8) -> Result<()> {
        if self.hidden_quads(cell) == hide { return Ok(()) }
        let r = self.grab(cell)?;
        let mut subs = r.subs()?;
        let d = &mut subs.iter_mut().find(|x| x.sig == *b"XCLC").context(t!("у ячейки нет места в мире"))?.data;
        d.resize(d.len().max(12), 0);
        d[8] = hide;
        self.put(cell, Some(r.with_subs(&subs)));
        Ok(())
    }
    /// Спрятать или показать четверть земли: на её месте обычно стоит модель.
    pub fn hide_quad(&mut self, cell: Key, quad: usize, on: bool) -> Result<()> {
        ensure!(quad < 4, t!("в ячейке четыре четверти"));
        self.txn(t!("Земля: спрятать четверть").into(), None, |s| {
            let r = s.grab(cell)?;
            let mut subs = r.subs()?;
            let d = &mut subs.iter_mut().find(|x| x.sig == *b"XCLC").context(t!("у ячейки нет места в мире"))?.data;
            d.resize(d.len().max(12), 0);
            d[8] = if on { d[8] | 1 << quad } else { d[8] & !(1 << quad) };
            s.put(cell, Some(r.with_subs(&subs)));
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flat(n: i32) -> Ground {
        let soil = Soil { heights: vec![0.0; SIDE * SIDE], normals: vec![[0, 0, 127]; SIDE * SIDE], colors: None, quads: Default::default() };
        Ground { world: 0, tiles: (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).map(|g| (g, Tile { cell: 1, land: (g.1 * n + g.0) as Key, soil: soil.clone(), hide: 0, changed: false })).collect(), known: Default::default(), full: 0 }
    }
    #[test]
    fn heights_survive_packing() {
        let mut g = flat(1);
        g.raise(&Brush { at: [2048.0, 2048.0], radius: 1500.0, falloff: 0.8 }, 900.0);
        let mut h = g.tiles[&(0, 0)].soil.heights.clone();
        h.iter_mut().for_each(|x| *x += 3.0);
        let b = pack_heights(&h, [7, 8, 9]).unwrap();
        assert_eq!((b.len(), &b[b.len() - 3..]), (1096, &[7u8, 8, 9][..]));
        assert_eq!(crate::land::heights(&b).unwrap(), h, "и дробное начало тоже");
        h[40] += 5000.0;
        assert!(pack_heights(&h, [0; 3]).is_err());
    }
    #[test]
    fn the_brush_ignores_cell_borders() {
        let mut g = flat(2);
        // Угол четырёх ячеек.
        g.raise(&Brush { at: [4096.0, 4096.0], radius: 600.0, falloff: 0.5 }, 200.0);
        let corner = [((0, 0), SIDE * SIDE - 1), ((1, 0), 32 * SIDE), ((0, 1), 32), ((1, 1), 0)];
        assert!(corner.iter().all(|(c, i)| g.tiles[c].soil.heights[*i] == 200.0));
        assert_eq!(g.normal((32, 32)), Some([0, 0, 127]), "вершина холма ровная");
        // Склон смотрит от вершины, и у обоих соседей кромка с одной нормалью.
        let n = g.normal((32, 35)).unwrap();
        assert!(n[1] > 20 && n[0].abs() <= 1, "{n:?}");
        assert_eq!(g.tiles[&(0, 1)].soil.normals[3 * SIDE + 32], g.tiles[&(1, 1)].soil.normals[3 * SIDE]);
        assert!(g.tiles.values().all(|t| t.changed));
        // Обрыв круче возможного выравнивается, и запись его вмещает.
        g.raise(&Brush { at: [2000.0, 2000.0], radius: 10.0, falloff: 0.0 }, 9000.0);
        assert!(g.tiles.values().all(|t| pack_heights(&t.soil.heights, [0; 3]).is_ok()));
        let h = g.height((16, 16)).unwrap();
        assert!((1000.0..=1016.0).contains(&h), "{h}");
        // Излом склона: насколько каждая точка отстоит от середины между соседями.
        let bend = |g: &Ground| (26..=38).map(|x| (g.height((x - 1, 32)).unwrap() + g.height((x + 1, 32)).unwrap() - 2.0 * g.height((x, 32)).unwrap()).abs()).sum::<f32>();
        let was = bend(&g);
        g.soften(&Brush { at: [4096.0, 4096.0], radius: 1200.0, falloff: 0.0 }, 1.0);
        assert!(was > 0.0 && bend(&g) < was * 0.8, "{was} → {}", bend(&g));
        g.level(&Brush { at: [4096.0, 4096.0], radius: 900.0, falloff: 0.0 }, 40.0, 1.0);
        assert_eq!((g.height((32, 32)), g.height((37, 32))), (Some(40.0), Some(40.0)));
    }
    #[test]
    fn paint_adds_up_to_one_in_every_quarter() {
        let mut g = flat(1);
        let b = Brush { at: [2048.0, 2048.0], radius: 700.0, falloff: 0.5 };
        for t in 1..=4 {
            g.paint(&b, Some(t), 1.0, 0.7);
        }
        let t = &g.tiles[&(0, 0)];
        for q in &t.soil.quads {
            assert_eq!(q.coats.len(), 4);
            for i in 0..HALF * HALF {
                let sum: f32 = q.coats.iter().map(|c| c.weight[i]).sum();
                assert!((-1e-6..=1.0 + 1e-5).contains(&sum));
            }
        }
        // Общая точка четвертей раскрашена одинаково.
        let mid = |q: usize, i: usize| t.soil.quads[q].coats.iter().map(|c| c.weight[i]).collect::<Vec<_>>();
        assert!(mid(0, HALF * HALF - 1) == mid(3, 0) && mid(1, 16 * HALF) == mid(2, 16));
        assert_eq!(g.texture_at([2048.0, 2048.0]), Some(Some(4)));
        assert_eq!(g.texture_at([100.0, 100.0]), Some(None));
        // Пять слоёв и основа — предел; шестой слой не помещается, пока не освободится место.
        g.paint(&b, Some(5), 1.0, 0.5);
        g.paint(&b, Some(6), 1.0, 0.5);
        assert_eq!(g.full, 4);
        // Основа закрашивает слои.
        g.paint(&Brush { falloff: 0.0, radius: 9000.0, ..b }, None, 1.0, 1.0);
        g.paint(&b, Some(6), 1.0, 0.5);
        assert_eq!((g.full, g.tiles[&(0, 0)].soil.quads[0].coats.len()), (0, 1));
        g.tint(&b, [255, 0, 0], 1.0);
        assert_eq!(g.tiles[&(0, 0)].soil.colors.as_ref().unwrap()[16 * SIDE + 16], [255, 0, 0]);
    }
}
