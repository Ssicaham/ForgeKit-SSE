//! Рельеф большого куска мира одной картой: чтение и запись земли сразу многих ячеек, шум, размыв, кисть.
//! В CK это «Heightmap Editor».
use crate::ground::{band, normal_at, pull, Dot};
use crate::land::{SIDE, STEP};
use crate::plugin::{u32at, Sub};
use crate::session::{Key, Session};
use crate::shift::Block;
use crate::world::CELL;
use anyhow::{ensure, Result};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

type Grid = (i32, i32);
/// Точек на ячейку вдоль стороны; последняя общая с соседом.
pub const DOTS: i32 = SIDE as i32 - 1;
/// Высота хранится шагами по 8, разность соседей — одним байтом со знаком.
pub const UNIT: f32 = 8.0;
pub const STEEP: f32 = 127.0 * UNIT;

/// Высоты прямоугольника ячеек. Строки идут с юга на север, как в записи земли.
#[derive(Clone, PartialEq, Debug)]
pub struct Relief {
    pub block: Block,
    pub wide: usize,
    pub tall: usize,
    pub h: Vec<f32>,
    /// У каких ячеек земля есть: строками, как в `Block::grids`.
    pub real: Vec<bool>,
    /// Остаток от деления высот на шаг записи: у земли игры он бывает не нулевым, но один на весь мир.
    pub rest: f32,
}
/// Прямоугольник точек карты, конец не входит.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub x: (usize, usize),
    pub y: (usize, usize),
}
impl Area {
    pub fn of(r: &Relief) -> Area {
        Area { x: (0, r.wide), y: (0, r.tall) }
    }
    fn cut(self, r: &Relief) -> Area {
        Area { x: (self.x.0.min(r.wide), self.x.1.min(r.wide)), y: (self.y.0.min(r.tall), self.y.1.min(r.tall)) }
    }
    pub fn is_empty(&self) -> bool {
        self.x.0 >= self.x.1 || self.y.0 >= self.y.1
    }
    fn holds(&self, x: usize, y: usize) -> bool {
        x >= self.x.0 && x < self.x.1 && y >= self.y.0 && y < self.y.1
    }
}

impl Relief {
    pub fn flat(block: Block, h: f32) -> Relief {
        let (w, t) = block.size();
        let (wide, tall) = ((w * DOTS + 1) as usize, (t * DOTS + 1) as usize);
        Relief { block, wide, tall, h: vec![h; wide * tall], real: vec![false; (w * t) as usize], rest: 0.0 }
    }
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.h[y * self.wide + x]
    }
    /// Место точки мира на карте.
    pub fn dot(&self, (x, y): Dot) -> Option<usize> {
        let (i, j) = (x - self.block.lo.0 * DOTS, y - self.block.lo.1 * DOTS);
        (i >= 0 && j >= 0 && (i as usize) < self.wide && (j as usize) < self.tall).then(|| j as usize * self.wide + i as usize)
    }
    /// Точка мира в этом месте карты.
    pub fn world(&self, x: usize, y: usize) -> Dot {
        (self.block.lo.0 * DOTS + x as i32, self.block.lo.1 * DOTS + y as i32)
    }
    /// Место карты под точкой мира, дробное.
    pub fn place(&self, p: [f32; 2]) -> [f32; 2] {
        [p[0] / STEP - (self.block.lo.0 * DOTS) as f32, p[1] / STEP - (self.block.lo.1 * DOTS) as f32]
    }
    /// Самая низкая и самая высокая точка.
    pub fn span(&self) -> (f32, f32) {
        self.h.par_iter().fold(|| (f32::MAX, f32::MIN), |a, h| (a.0.min(*h), a.1.max(*h))).reduce(|| (f32::MAX, f32::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
    pub fn cell(&self, g: Grid) -> Vec<f32> {
        let i = self.dot((g.0 * DOTS, g.1 * DOTS)).unwrap();
        (0..SIDE).flat_map(|y| self.h[i + y * self.wide..i + y * self.wide + SIDE].iter().copied()).collect()
    }
    /// Округлить до шага записи и срезать то, что круче возможного: два прохода дают самую высокую землю, которая ещё
    /// помещается. Возвращает, сколько точек пришлось опустить.
    pub fn fit(&mut self) -> usize {
        let rest = self.rest;
        self.h.par_iter_mut().for_each(|h| *h = if h.is_finite() { ((h.clamp(-200_000.0, 200_000.0) - rest) / UNIT).round() * UNIT + rest } else { rest });
        let was = self.h.clone();
        let w = self.wide;
        for y in 0..self.tall {
            for x in 0..w {
                let i = y * w + x;
                let mut h = self.h[i];
                if x > 0 { h = h.min(self.h[i - 1] + STEEP) }
                if y > 0 { h = h.min(self.h[i - w] + STEEP) }
                self.h[i] = h;
            }
        }
        for y in (0..self.tall).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let mut h = self.h[i];
                if x + 1 < w { h = h.min(self.h[i + 1] + STEEP) }
                if y + 1 < self.tall { h = h.min(self.h[i + w] + STEEP) }
                self.h[i] = h;
            }
        }
        self.h.par_iter().zip(&was).filter(|(a, b)| a != b).count()
    }
    /// Подвести карту к высотам земли за её краем: у общей кромки высота должна быть одна.
    pub fn lean(&mut self, edge: &FxHashMap<Dot, f32>) {
        let gap: Vec<(Dot, f32)> = edge.iter().filter_map(|(d, h)| Some((*d, h - self.h[self.dot(*d)?]))).collect();
        if let Some(band) = band(&gap) {
            for (d, k) in pull(&gap, band) {
                if let Some(i) = self.dot(d) { self.h[i] += k }
            }
        }
        for (d, h) in edge { if let Some(i) = self.dot(*d) { self.h[i] = *h } }
    }
    /// Сделать карту из картинки: `at(u, v)` отдаёт высоту в долях от ширины и высоты картинки, v — с юга.
    pub fn draw(&mut self, at: impl Fn(f32, f32) -> f32 + Sync) {
        let (w, t) = (self.wide, self.tall);
        self.h.par_chunks_mut(w).enumerate().for_each(|(y, row)| row.iter_mut().enumerate().for_each(|(x, h)| *h = at(x as f32 / (w - 1) as f32, y as f32 / (t - 1) as f32)));
    }
    /// Изменить точки внутри круга: сила падает от середины к краю.
    pub fn brush(&mut self, at: [f32; 2], radius: f32, falloff: f32, mut f: impl FnMut(usize, usize, f32, f32) -> f32) -> Area {
        let r = radius.max(0.5);
        let end = |c: f32, n: usize| (((c - r).floor().max(0.0) as usize).min(n), ((c + r).ceil().max(-1.0) as isize + 1).clamp(0, n as isize) as usize);
        let a = Area { x: end(at[0], self.wide), y: end(at[1], self.tall) };
        for y in a.y.0..a.y.1 {
            for x in a.x.0..a.x.1 {
                let d = ((x as f32 - at[0]).powi(2) + (y as f32 - at[1]).powi(2)).sqrt() / r;
                if d > 1.0 { continue }
                let k = if falloff <= 0.0 { 1.0 } else { ((1.0 - d) / falloff).clamp(0.0, 1.0) };
                let i = y * self.wide + x;
                self.h[i] = f(x, y, self.h[i], k * k * (3.0 - 2.0 * k));
            }
        }
        a
    }
    /// Сгладить: каждая точка тянется к среднему соседей.
    pub fn smooth(&mut self, a: Area, power: f32) {
        let a = a.cut(self);
        if a.is_empty() { return }
        let was = self.h.clone();
        let (w, t) = (self.wide, self.tall);
        self.h.par_chunks_mut(w).enumerate().skip(a.y.0).take(a.y.1 - a.y.0).for_each(|(y, row)| {
            for (x, h) in row.iter_mut().enumerate().take(a.x.1).skip(a.x.0) {
                let (mut s, mut n) = (0.0, 0.0);
                for j in y.saturating_sub(1)..(y + 2).min(t) { for i in x.saturating_sub(1)..(x + 2).min(w) { s += was[j * w + i]; n += 1.0; } }
                *h += (s / n - *h) * power.clamp(0.0, 1.0);
            }
        });
    }
}

/// Вид шума.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Grain {
    /// Обычные холмы.
    #[default]
    Hills,
    /// Острые хребты.
    Ridges,
    /// Округлые бугры с узкими долинами.
    Mounds,
}
/// Шум: названия величин — как в окне CK.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Noise {
    pub seed: u32,
    pub grain: Grain,
    /// Размер самых крупных форм в единицах мира (в CK — частота, обратная ему величина).
    pub size: f32,
    pub amplitude: f32,
    pub base: f32,
    pub octaves: u32,
    pub persistence: f32,
    /// Насколько изгибаются формы.
    pub warp: f32,
}
impl Default for Noise {
    fn default() -> Noise {
        Noise { seed: 1, grain: Grain::Hills, size: 30_000.0, amplitude: 4000.0, base: 0.0, octaves: 7, persistence: 0.48, warp: 0.3 }
    }
}
/// Шум решётки градиентов: от −1 до 1, в узлах ноль.
fn lattice(seed: u32, x: f32, y: f32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (x - i, y - j);
    let grad = |a: i32, b: i32, p: f32, q: f32| {
        let mut h = (a as u32).wrapping_mul(0x9E37_79B1) ^ (b as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
        let t = ((h ^ (h >> 15)) >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU;
        t.cos() * p + t.sin() * q
    };
    let (a, b) = (i as i32, j as i32);
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let (s, t) = (fade(u), fade(v));
    mix(mix(grad(a, b, u, v), grad(a + 1, b, u - 1.0, v), s), mix(grad(a, b + 1, u, v - 1.0), grad(a + 1, b + 1, u - 1.0, v - 1.0), s), t) * std::f32::consts::SQRT_2
}
impl Noise {
    /// Высота шума в точке мира.
    pub fn at(&self, p: [f32; 2]) -> f32 {
        let k = 1.0 / self.size.max(1.0);
        let (mut x, mut y) = (p[0] * k, p[1] * k);
        if self.warp > 0.0 {
            let (a, b) = (lattice(self.seed ^ 0x5A5A, x, y), lattice(self.seed ^ 0xA5A5, x + 5.2, y + 1.3));
            (x, y) = (x + a * self.warp, y + b * self.warp);
        }
        let (mut sum, mut amp, mut all) = (0.0, 1.0, 0.0);
        for o in 0..self.octaves.clamp(1, 12) {
            let n = lattice(self.seed.wrapping_add(o.wrapping_mul(7919)), x, y);
            sum += amp * match self.grain { Grain::Hills => n, Grain::Ridges => 1.0 - 2.0 * n.abs(), Grain::Mounds => 2.0 * n.abs() - 1.0 };
            all += amp;
            amp *= self.persistence.clamp(0.05, 0.95);
            // Чуть меньше двойки: узлы решёток разного размера не должны совпадать.
            (x, y) = (x * 1.97 + 11.3, y * 1.97 - 7.1);
        }
        self.base + self.amplitude * sum / all
    }
}
/// Размыв водой и осыпание склонов.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Erosion {
    /// Сколько раз вода пройдёт по каждой точке в среднем, в сотых.
    pub iterations: u32,
    /// Как охотно вода уносит землю и как охотно оставляет её.
    pub rate: f32,
    pub sediment: f32,
    /// Круче этого угла склон осыпается; 90 — не осыпается.
    pub slope: f32,
    pub seed: u32,
}
impl Default for Erosion {
    fn default() -> Erosion {
        Erosion { iterations: 60, rate: 0.3, sediment: 0.3, slope: 50.0, seed: 1 }
    }
}
/// Случайные числа от 0 до 1; ряд задан начальным числом.
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
}
/// Сторона плитки размыва в точках. Капля живёт меньше половины плитки и из неё почти не выходит.
const TILE: usize = 128;

impl Relief {
    pub fn add_noise(&mut self, a: Area, n: &Noise, power: f32, replace: bool) {
        let a = a.cut(self);
        if a.is_empty() { return }
        let (w, lo) = (self.wide, self.block.lo);
        self.h.par_chunks_mut(w).enumerate().skip(a.y.0).take(a.y.1 - a.y.0).for_each(|(y, row)| {
            for (x, h) in row.iter_mut().enumerate().take(a.x.1).skip(a.x.0) {
                let z = n.at([(lo.0 * DOTS + x as i32) as f32 * STEP, (lo.1 * DOTS + y as i32) as f32 * STEP]);
                *h = if replace { *h + (z - *h) * power } else { *h + z * power };
            }
        });
    }
    /// Дождь: капли стекают по склону, уносят землю на крутом и оставляют на пологом. Земли в сумме не прибавляется.
    /// Плитки, которые не соприкасаются, считаются одновременно, поэтому итог не зависит от числа ядер.
    pub fn erode(&mut self, a: Area, e: &Erosion, tick: &(dyn Fn(f32) -> bool + Sync)) {
        let a = a.cut(self);
        if a.is_empty() { return }
        let (w, t) = (self.wide, self.tall);
        let (cols, rows) = (w.div_ceil(TILE), t.div_ceil(TILE));
        let turns = 4;
        let each = (TILE * TILE) as f32 * e.iterations as f32 / 100.0 / turns as f32;
        for turn in 0..turns {
            // Сетка плиток каждый раз сдвигается, чтобы её швы не остались на земле.
            let off = turn * TILE / turns;
            for color in 0..4 {
                if !tick((turn as f32 + color as f32 / 4.0) / turns as f32) { return }
                let tiles: Vec<(usize, usize)> = (0..rows + 1).flat_map(|j| (0..cols + 1).map(move |i| (i, j))).filter(|(i, j)| i % 2 + j % 2 * 2 == color).collect();
                let h = &self.h;
                let done: Vec<(usize, usize, usize, usize, Vec<f32>)> = tiles.par_iter().filter_map(|&(i, j)| {
                    // Плитка вместе с полями вокруг неё: капля из середины туда заходит.
                    let end = |k: usize, n: usize| (((k * TILE).saturating_sub(off + TILE / 2)).min(n), (k * TILE + TILE + TILE / 2).saturating_sub(off).min(n));
                    let ((x0, x1), (y0, y1)) = (end(i, w), end(j, t));
                    if x1 < x0 + 4 || y1 < y0 + 4 { return None }
                    let mut p = Patch { w: x1 - x0, t: y1 - y0, h: (y0..y1).flat_map(|y| h[y * w + x0..y * w + x1].iter().copied()).collect() };
                    let mut dice = Dice((e.seed as u64) << 40 ^ (turn as u64) << 32 ^ (j as u64) << 16 ^ i as u64);
                    for _ in 0..each as usize {
                        let (x, y) = ((k0(i, off) + dice.roll() * TILE as f32 - x0 as f32).max(0.0), (k0(j, off) + dice.roll() * TILE as f32 - y0 as f32).max(0.0));
                        if a.holds(x as usize + x0, y as usize + y0) { p.drop(x, y, e) }
                    }
                    Some((x0, y0, x1, y1, p.h))
                }).collect();
                // Соседние плитки одного цвета перекрываются только полями; туда попадает лишь то, что изменилось.
                let was = self.h.clone();
                for (x0, y0, x1, y1, p) in done {
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let (i, k) = (y * w + x, (y - y0) * (x1 - x0) + x - x0);
                            if a.holds(x, y) { self.h[i] += p[k] - was[i] }
                        }
                    }
                }
            }
        }
        if e.slope < 89.0 { self.crumble(a, e.slope, 40) }
    }
    /// Осыпание: лишнее съезжает к соседу ниже, пока склон не станет положе угла.
    pub fn crumble(&mut self, a: Area, slope: f32, rounds: usize) {
        let a = a.cut(self);
        let most = slope.clamp(5.0, 89.0).to_radians().tan() * STEP;
        let (w, t) = (self.wide, self.tall);
        for _ in 0..rounds {
            let h = &self.h;
            // Сколько точка отдаёт каждому из четырёх соседей; отданное одним равно полученному другим.
            let flow = |x: usize, y: usize, i: usize, j: usize| -> f32 { ((h[y * w + x] - h[j * w + i]) - most).max(0.0) / 5.0 };
            let new: Vec<f32> = (0..w * t).into_par_iter().map(|k| {
                let (x, y) = (k % w, k / w);
                if !a.holds(x, y) { return h[k] }
                let mut z = h[k];
                for (i, j) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if i < w && j < t && a.holds(i, j) { z += flow(i, j, x, y) - flow(x, y, i, j) }
                }
                z
            }).collect();
            let calm = new.par_iter().zip(&self.h).all(|(a, b)| (a - b).abs() < 0.5);
            self.h = new;
            if calm { return }
        }
    }
}
fn k0(i: usize, off: usize) -> f32 {
    (i * TILE) as f32 - off as f32
}
struct Patch {
    w: usize,
    t: usize,
    h: Vec<f32>,
}
impl Patch {
    /// Высота и наклон между четырьмя точками.
    fn slope(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let k = j * self.w + i;
        let (a, b, c, d) = (self.h[k], self.h[k + 1], self.h[k + self.w], self.h[k + self.w + 1]);
        ((a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v, (b - a) * (1.0 - v) + (d - c) * v, (c - a) * (1.0 - u) + (d - b) * u)
    }
    fn spread(&mut self, x: f32, y: f32, by: f32) {
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let k = j * self.w + i;
        for (k, s) in [(k, (1.0 - u) * (1.0 - v)), (k + 1, u * (1.0 - v)), (k + self.w, (1.0 - u) * v), (k + self.w + 1, u * v)] { self.h[k] += by * s }
    }
    fn drop(&mut self, mut x: f32, mut y: f32, e: &Erosion) {
        let (mut dx, mut dy, mut speed, mut water, mut load) = (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32);
        let inside = |x: f32, y: f32, p: &Patch| x >= 0.0 && y >= 0.0 && x < (p.w - 2) as f32 && y < (p.t - 2) as f32;
        if !inside(x, y, self) { return }
        for _ in 0..TILE / 2 - 4 {
            let (z, gx, gy) = self.slope(x, y);
            // Инерция: капля не поворачивает мгновенно.
            (dx, dy) = (dx * 0.3 - gx * 0.7, dy * 0.3 - gy * 0.7);
            let l = (dx * dx + dy * dy).sqrt();
            if l < 1e-4 { break }
            (dx, dy) = (dx / l, dy / l);
            let (nx, ny) = (x + dx, y + dy);
            if !inside(nx, ny, self) { break }
            let fall = self.slope(nx, ny).0 - z;
            // Чем круче, быстрее и полноводнее, тем больше капля может нести.
            let can = (-fall / STEP).max(0.01) * speed * water * 40.0;
            if fall > 0.0 || load > can {
                // В гору или с перегрузом: земля остаётся здесь, но яма не становится холмом.
                let give = if fall > 0.0 { load.min(fall) } else { (load - can) * e.sediment.clamp(0.0, 1.0) };
                load -= give;
                self.spread(x, y, give);
            } else {
                let take = ((can - load) * e.rate.clamp(0.0, 1.0)).min(-fall);
                load += take;
                self.spread(x, y, -take);
            }
            speed = (speed * speed - fall / STEP * 4.0).clamp(0.01, 16.0).sqrt();
            water *= 0.985;
            (x, y) = (nx, ny);
        }
        // Высохшая капля оставляет всё, что несла.
        if inside(x, y, self) { self.spread(x, y, load) }
    }
}

/// Как записывать карту в мир.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Lay {
    /// Создавать землю там, где её нет.
    pub create: bool,
    /// Подвести края карты к земле вокруг неё.
    pub lean: bool,
    /// Создавать землю и в тех ячейках, где карта после чтения не менялась.
    pub all: bool,
}
impl Default for Lay {
    fn default() -> Lay {
        Lay { create: true, lean: true, all: false }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Laid {
    pub cells: usize,
    pub new: usize,
    /// Точек, которые пришлось опустить: круче запись земли не вмещает.
    pub cut: usize,
}

impl Session {
    /// Прочитать землю прямоугольника. Где её нет — высота земли этого мира по умолчанию.
    pub fn relief(&self, world: Key, block: &Block) -> Result<Relief> {
        ensure!(self.sig_of(world) == Some(*b"WRLD"), t!("это не мир"));
        ensure!((block.size().0 as i64) * (block.size().1 as i64) <= 65_536, t!("прямоугольник больше 65 536 ячеек"));
        let from = self.lender(world, 0);
        let grids: Vec<Grid> = block.grids().collect();
        let got: Vec<Option<Vec<f32>>> = grids.par_iter().map(|g| self.soil_heights(self.land_of(self.grid_cell(from, *g)?)?)).collect();
        let mut r = Relief::flat(*block, self.bare_height(world));
        for ((g, h), real) in grids.iter().zip(got).zip(0..) {
            let Some(h) = h else { continue };
            if !r.real.contains(&true) { r.rest = h[0].rem_euclid(UNIT) }
            r.real[real] = true;
            let i = r.dot((g.0 * DOTS, g.1 * DOTS)).unwrap();
            for y in 0..SIDE { let w = r.wide; r.h[i + y * w..i + y * w + SIDE].copy_from_slice(&h[y * SIDE..y * SIDE + SIDE]); }
        }
        Ok(r)
    }
    /// Одни высоты земли: слои текстур читать долго.
    fn soil_heights(&self, k: Key) -> Option<Vec<f32>> {
        let mut h = None;
        self.peek(k, &mut |s, d| { if s == *b"VHGT" { h = crate::land::heights(d) } h.is_none() });
        h
    }
    /// Высоты прежней земли на краю карты — у соседей, которых она не накрывает.
    pub fn relief_edge(&self, world: Key, block: &Block) -> FxHashMap<Dot, f32> {
        let ring: Vec<Grid> = Block { lo: (block.lo.0 - 1, block.lo.1 - 1), hi: (block.hi.0 + 1, block.hi.1 + 1) }.grids().filter(|g| !block.holds(*g)).collect();
        let far: Vec<(Grid, Vec<f32>)> = ring.par_iter().filter_map(|g| Some((*g, self.soil_heights(self.land_of(self.grid_cell(world, *g)?)?)?))).collect();
        let (x, y) = ((block.lo.0 * DOTS, (block.hi.0 + 1) * DOTS), (block.lo.1 * DOTS, (block.hi.1 + 1) * DOTS));
        far.iter().flat_map(|(g, h)| h.iter().enumerate().map(move |(i, h)| ((g.0 * DOTS + (i % SIDE) as i32, g.1 * DOTS + (i / SIDE) as i32), *h))).filter(|(d, _)| d.0 >= x.0 && d.0 <= x.1 && d.1 >= y.0 && d.1 <= y.1).collect()
    }
    /// Записать карту в мир одной отменой. Текстуры, цвета и всё остальное у земли остаётся прежним. `was` — карта, какой
    /// её прочитали: ячейки, где она с тех пор та же, не записываются, даже если их правили в другом окне.
    pub fn lay_relief(&mut self, world: Key, map: &Relief, was: Option<&Relief>, how: Lay) -> Result<Laid> {
        ensure!(self.lender(world, 0) == world, t!("этот мир берёт землю у родителя: правьте её там"));
        let mut r = map.clone();
        let edge = self.relief_edge(world, &r.block);
        if how.lean { r.lean(&edge) }
        let mut done = Laid { cut: r.fit(), ..Default::default() };
        // Срезанный пик не должен оторваться от соседа за краем.
        if how.lean && done.cut > 0 { for (d, h) in &edge { if let Some(i) = r.dot(*d) { r.h[i] = *h } } }
        let r = r;
        let grids: Vec<Grid> = r.block.grids().collect();
        let work: Vec<(Grid, Vec<f32>, bool)> = grids.par_iter().filter_map(|g| {
            let same = was.filter(|w| w.block == map.block).is_some_and(|w| w.cell(*g) == map.cell(*g));
            let new = r.cell(*g);
            match self.grid_cell(world, *g).and_then(|c| self.land_of(c)) {
                // Разница меньше шага записи — не правка.
                Some(_) if same => None,
                Some(k) => self.soil_heights(k).is_none_or(|old| old.iter().zip(&new).any(|(a, b)| (a - b).abs() >= UNIT / 2.0)).then_some((*g, new, false)),
                None => (how.create && (how.all || !same)).then_some((*g, new, true)),
            }
        }).collect();
        if work.is_empty() { return Ok(done) }
        self.txn(tf!("Карта высот: ячеек {}", work.len()), None, |s| {
            let mut lands: Vec<(Grid, Key)> = Vec::with_capacity(work.len());
            for (g, _, fresh) in &work {
                let c = match s.grid_cell(world, *g) { Some(c) => c, None => s.new_cell(world, Some(*g))? };
                s.ensure_active(c)?;
                let k = if *fresh { s.blank_land(c)? } else { let k = s.land_of(c).unwrap(); s.grab(k)?; k };
                done.new += *fresh as usize;
                lands.push((*g, k));
            }
            done.cells = lands.len();
            let me = &*s;
            // Нормали считаются по карте; за её краем — по прежней земле.
            let beyond = me.margin(world, &r);
            let ready: Vec<Result<(Key, crate::plugin::Rec)>> = lands.par_iter().zip(&work).map(|((g, k), (_, h, _))| {
                let at = |d: Dot| r.dot(d).map(|i| r.h[i]).or_else(|| beyond.get(&d).copied());
                let n: Vec<u8> = (0..SIDE * SIDE).flat_map(|i| normal_at(&at, (g.0 * DOTS + (i % SIDE) as i32, g.1 * DOTS + (i / SIDE) as i32)).unwrap_or([0, 0, 127])).map(|x| x as u8).collect();
                Ok((*k, me.active.records[k].with_subs(&with_heights(me.active.records[k].subs()?, h, n)?)))
            }).collect();
            for x in ready { let (k, rec) = x?; s.put(k, Some(rec)); }
            // У соседей за краем меняются только нормали кромки, а без подведения — и её высоты.
            let near: Vec<Grid> = Block { lo: (r.block.lo.0 - 1, r.block.lo.1 - 1), hi: (r.block.hi.0 + 1, r.block.hi.1 + 1) }.grids().filter(|g| { let edge = |v: i32, lo: i32, hi: i32| v <= lo || v >= hi; edge(g.0, r.block.lo.0, r.block.hi.0) || edge(g.1, r.block.lo.1, r.block.hi.1) }).collect();
            let mut g = s.open_ground(world, &near);
            g.trust(&edge.keys().filter_map(|d| Some((*d, r.h[r.dot(*d)?]))).collect::<Vec<_>>());
            s.write_ground(&g)?;
            Ok(done)
        })
    }
    /// Полоса прежней земли шириной в одну точку вокруг карты.
    fn margin(&self, world: Key, r: &Relief) -> FxHashMap<Dot, f32> {
        let b = &r.block;
        let ring: Vec<Grid> = Block { lo: (b.lo.0 - 1, b.lo.1 - 1), hi: (b.hi.0 + 1, b.hi.1 + 1) }.grids().filter(|g| !b.holds(*g)).collect();
        ring.par_iter().filter_map(|g| Some((*g, self.soil_heights(self.land_of(self.grid_cell(world, *g)?)?)?))).flat_map_iter(|(g, h)| h.into_iter().enumerate().map(move |(i, h)| ((g.0 * DOTS + (i % SIDE) as i32, g.1 * DOTS + (i / SIDE) as i32), h)).collect::<Vec<_>>()).filter(|(d, _)| r.dot(*d).is_none()).collect()
    }
    /// Высота воды мира по умолчанию.
    pub fn sea(&self, world: Key) -> f32 {
        let mut h = 0.0;
        self.peek(self.lender(world, 3), &mut |s, d| { if s == *b"DNAM" && d.len() >= 8 { h = f32::from_bits(u32at(d, 4)) } true });
        h
    }
    /// Прямоугольник всех внешних ячеек мира.
    pub fn world_block(&self, world: Key) -> Option<Block> {
        let m = self.map();
        let g = &m.world(world)?.grid;
        g.keys().fold(None, |b: Option<Block>, k| Some(b.map_or(Block { lo: *k, hi: *k }, |b| Block { lo: (b.lo.0.min(k.0), b.lo.1.min(k.1)), hi: (b.hi.0.max(k.0), b.hi.1.max(k.1)) })))
    }
}
/// Те же подзаписи земли с другими высотами и нормалями.
fn with_heights(old: Vec<Sub>, h: &[f32], normals: Vec<u8>) -> Result<Vec<Sub>> {
    let find = |s: &[u8; 4]| old.iter().find(|x| x.sig == *s).map(|x| &x.data);
    let tail = find(b"VHGT").and_then(|d| d.get(4 + SIDE * SIDE..4 + SIDE * SIDE + 3)).map_or([0; 3], |t| [t[0], t[1], t[2]]);
    let flags = find(b"DATA").filter(|d| d.len() >= 4).map_or(0x18, |d| u32at(d, 0)) | 1;
    let mut v = vec![Sub::new(b"DATA", flags.to_le_bytes().to_vec()), Sub::new(b"VNML", normals), Sub::new(b"VHGT", crate::ground::pack_heights(h, tail)?)];
    v.extend(old.into_iter().filter(|x| !matches!(&x.sig, b"DATA" | b"VNML" | b"VHGT")));
    Ok(v)
}
/// Сколько единиц мира в карте такого числа ячеек.
pub fn length(cells: i32) -> f32 {
    cells as f32 * CELL
}

#[cfg(test)]
mod tests {
    use super::*;
    fn map(n: i32, f: impl Fn(f32, f32) -> f32) -> Relief {
        let mut r = Relief::flat(Block::new((0, 0), (n - 1, n - 1)), 0.0);
        let w = r.wide;
        r.h.iter_mut().enumerate().for_each(|(i, h)| *h = f((i % w) as f32, (i / w) as f32));
        r
    }
    fn steep(r: &Relief) -> f32 {
        (0..r.tall).flat_map(|y| (0..r.wide).map(move |x| (x, y))).map(|(x, y)| { let h = r.at(x, y); let a = if x > 0 { (h - r.at(x - 1, y)).abs() } else { 0.0 }; a.max(if y > 0 { (h - r.at(x, y - 1)).abs() } else { 0.0 }) }).fold(0.0, f32::max)
    }
    #[test]
    fn a_peak_is_lowered_only_as_far_as_the_record_needs() {
        let mut r = map(2, |x, y| if (x, y) == (30.0, 30.0) { 5000.0 } else { 3.0 });
        assert_eq!(r.fit(), 1);
        assert_eq!((r.at(30, 30), r.at(29, 30), steep(&r)), (1016.0, 0.0, 1016.0));
        // Плавный склон не меняется, мусор становится нулём.
        let mut r = map(2, |x, _| x * 1000.0);
        assert_eq!(r.fit(), 0);
        r.h[5] = f32::NAN;
        r.fit();
        assert!(r.h.iter().all(|h| h.is_finite()) && steep(&r) <= STEEP);
    }
    #[test]
    fn noise_is_smooth_repeatable_and_stays_in_range() {
        for grain in [Grain::Hills, Grain::Ridges, Grain::Mounds] {
            let n = Noise { grain, amplitude: 1000.0, base: 50.0, ..Default::default() };
            let mut r = map(8, |_, _| 7.0);
            r.add_noise(Area::of(&r), &n, 1.0, true);
            let (lo, hi) = r.span();
            assert!(lo >= -950.0 - 1.0 && hi <= 1050.0 + 1.0 && hi - lo > 300.0, "{grain:?} {lo} {hi}");
            assert!(steep(&r) < 260.0, "{grain:?}: {}", steep(&r));
            assert_eq!(r.at(3, 5), n.at([384.0, 640.0]));
            assert_ne!(Noise { seed: 2, ..n }.at([384.0, 640.0]), r.at(3, 5));
        }
        // Одинаковая точка мира даёт одно и то же на разных картах: куски сходятся.
        let n = Noise::default();
        let mut a = Relief::flat(Block::new((0, 0), (1, 1)), 0.0);
        let mut b = Relief::flat(Block::new((1, 0), (2, 1)), 0.0);
        a.add_noise(Area::of(&a), &n, 1.0, false);
        b.add_noise(Area::of(&b), &n, 1.0, false);
        assert!((0..a.tall).all(|y| a.at(64, y) == b.at(32, y)));
    }
    #[test]
    fn water_moves_the_land_but_does_not_make_it() {
        let n = Noise { amplitude: 6000.0, ..Default::default() };
        let mut r = map(8, |_, _| 0.0);
        r.add_noise(Area::of(&r), &n, 1.0, false);
        let was = r.clone();
        let sum = |r: &Relief| r.h.iter().map(|h| *h as f64).sum::<f64>();
        r.erode(Area::of(&was), &Erosion { slope: 90.0, ..Default::default() }, &|_| true);
        let moved: f64 = r.h.iter().zip(&was.h).map(|(a, b)| (a - b).abs() as f64).sum();
        assert!(moved > 1e5, "{moved}");
        assert!((sum(&r) - sum(&was)).abs() < moved * 0.01, "{} из {moved}", sum(&r) - sum(&was));
        let (a, b) = (r.span(), was.span());
        assert!(a.0 >= b.0 - 200.0 && a.1 <= b.1 + 200.0, "{a:?} {b:?}: ни ям, ни столбов");
        assert!(steep(&r) < steep(&was) * 3.0 + 200.0, "{} {}", steep(&r), steep(&was));
        // Тот же посев — тот же итог.
        let mut again = was.clone();
        again.erode(Area::of(&was), &Erosion { slope: 90.0, ..Default::default() }, &|_| true);
        assert_eq!(again.h, r.h);
        // За пределами участка ничего не меняется.
        let mut part = was.clone();
        let a = Area { x: (40, 120), y: (60, 200) };
        part.erode(a, &Erosion::default(), &|_| true);
        assert!((0..part.tall).all(|y| (0..part.wide).all(|x| a.holds(x, y) || part.at(x, y) == was.at(x, y))));
        assert_ne!(part.h, was.h);
    }
    #[test]
    fn steep_slopes_crumble() {
        let mut r = map(3, |x, _| if x < 48.0 { 0.0 } else { 900.0 });
        let sum: f64 = r.h.iter().map(|h| *h as f64).sum();
        r.crumble(Area::of(&r), 40.0, 400);
        let most = 40f32.to_radians().tan() * STEP;
        assert!(steep(&r) < most * 1.1, "{} и {most}", steep(&r));
        assert!((r.h.iter().map(|h| *h as f64).sum::<f64>() - sum).abs() < 1.0 * r.h.len() as f64 * 0.05);
    }
    #[test]
    fn the_brush_reaches_only_its_circle() {
        let mut r = map(2, |_, _| 0.0);
        let a = r.brush([20.0, 30.0], 5.0, 1.0, |_, _, h, k| h + 100.0 * k);
        assert_eq!((a.x, a.y, r.at(20, 30), r.at(26, 30)), ((15, 26), (25, 36), 100.0, 0.0));
        assert!(r.at(23, 30) > 0.0 && r.at(23, 30) < 100.0);
        assert!(r.brush([-50.0, 900.0], 5.0, 1.0, |_, _, _, _| unreachable!()).is_empty());
        let was = r.at(20, 30);
        r.smooth(a, 1.0);
        assert!(r.at(20, 30) < was);
    }
}
