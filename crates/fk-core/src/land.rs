//! Земля внешней ячейки: высоты, нормали, цвета и слои текстур. Правка кистью — в `ground.rs`.
use crate::plugin::u32at;
use crate::session::{Key, Session};
use crate::world::CELL;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Точек вдоль стороны ячейки и вдоль стороны её четверти.
pub const SIDE: usize = 33;
pub const HALF: usize = 17;
/// Расстояние между соседними точками.
pub const STEP: f32 = CELL / 32.0;
/// Текстура земли, у которой запись не указана: такая же стоит в настройках CK.
const DIRT: [&str; 2] = ["landscape\\dirt02.dds", "landscape\\dirt02_n.dds"];

/// Слой текстуры: цвет и рельеф, блеск и доля в каждой точке четверти.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub textures: [String; 2],
    /// Запись `LTEX`: по ней растёт трава.
    pub texture: Option<Key>,
    pub gloss: f32,
    pub weight: Vec<f32>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quad {
    /// Спрятана флагом ячейки: на её месте обычно стоит модель.
    pub hidden: bool,
    /// Первый слой — основа, доли в каждой точке в сумме дают единицу.
    pub layers: Vec<Layer>,
}
/// Точки идут с запада на восток, строки — с юга на север. Четверти: юго-запад, юго-восток, северо-запад, северо-восток.
#[derive(Clone, Debug, PartialEq)]
pub struct Land {
    pub key: Key,
    pub grid: (i32, i32),
    pub heights: Vec<f32>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 3]>,
    pub quads: [Quad; 4],
}

/// Слой текстуры в записи: доли заданы там, где они не нулевые.
#[derive(Clone, Debug, PartialEq)]
pub struct Coat {
    pub texture: Option<Key>,
    pub weight: Vec<f32>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plot {
    /// Основа; `None` — земля по умолчанию.
    pub base: Option<Key>,
    pub coats: Vec<Coat>,
}
/// Запись земли: то, что хранит плагин.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Soil {
    pub heights: Vec<f32>,
    pub normals: Vec<[i8; 3]>,
    pub colors: Option<Vec<[u8; 3]>>,
    pub quads: [Plot; 4],
}

impl Land {
    /// Точка в мире.
    pub fn point(&self, x: usize, y: usize) -> [f32; 3] {
        [self.grid.0 as f32 * CELL + x as f32 * STEP, self.grid.1 as f32 * CELL + y as f32 * STEP, self.heights[y * SIDE + x]]
    }
    /// Высота в точке мира внутри этой ячейки.
    pub fn height(&self, x: f32, y: f32) -> f32 {
        let at = |v: f32, g: i32| ((v - g as f32 * CELL) / STEP).clamp(0.0, 31.999);
        let (x, y) = (at(x, self.grid.0), at(y, self.grid.1));
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let h = |a: usize, b: usize| self.heights[(j + b) * SIDE + i + a];
        let [a, b, c, d] = [h(0, 0), h(1, 0), h(0, 1), h(1, 1)];
        // Квадрат делится той же диагональю, что и на картинке.
        if diagonal(i, j) {
            if u > v { a + (b - a) * u + (d - b) * v } else { a + (d - c) * u + (c - a) * v }
        } else if u + v < 1.0 {
            a + (b - a) * u + (c - a) * v
        } else {
            d + (c - d) * (1.0 - u) + (b - d) * (1.0 - v)
        }
    }
    /// Треугольники всей ячейки по номерам точек; спрятанные четверти пропущены, если `all` не просит обратного.
    pub fn triangles(&self, all: bool) -> Vec<[u32; 3]> {
        let mut t = vec![];
        for j in 0..SIDE - 1 {
            for i in 0..SIDE - 1 {
                if all || !self.quads[(j / 16) * 2 + i / 16].hidden {
                    t.extend(square(i, j, SIDE));
                }
            }
        }
        t
    }
}
/// Диагонали соседних квадратов чередуются: иначе склоны получались бы полосатыми.
fn diagonal(i: usize, j: usize) -> bool {
    (i + j).is_multiple_of(2)
}
/// Два треугольника квадрата с углом (i, j) в сетке шириной `wide` точек, лицом вверх.
pub fn square(i: usize, j: usize, wide: usize) -> [[u32; 3]; 2] {
    let p = |a: usize, b: usize| ((j + b) * wide + i + a) as u32;
    if diagonal(i, j) { [[p(0, 0), p(1, 0), p(1, 1)], [p(0, 0), p(1, 1), p(0, 1)]] } else { [[p(0, 0), p(1, 0), p(0, 1)], [p(1, 0), p(1, 1), p(0, 1)]] }
}

/// Высоты записаны разностями: первая точка строки — от начала прошлой строки, остальные — от соседа слева.
pub fn heights(d: &[u8]) -> Option<Vec<f32>> {
    if d.len() < 4 + SIDE * SIDE {
        return None;
    }
    let mut start = f32::from_bits(u32at(d, 0));
    let mut out = Vec::with_capacity(SIDE * SIDE);
    for r in 0..SIDE {
        let row = &d[4 + r * SIDE..][..SIDE];
        start += row[0] as i8 as f32;
        let mut h = start;
        out.push(h * 8.0);
        for b in &row[1..] {
            h += *b as i8 as f32;
            out.push(h * 8.0);
        }
    }
    Some(out)
}

/// Доли слоёв складываются, а основе достаётся остаток: так сходятся общие кромки соседних четвертей у всей земли игры.
fn share(layers: &mut [Layer]) {
    let Some((base, over)) = layers.split_first_mut() else { return };
    for (k, b) in base.weight.iter_mut().enumerate() {
        let sum: f32 = over.iter().map(|l| l.weight[k]).sum();
        *b = (1.0 - sum).max(0.0);
        if sum > 1.0 {
            over.iter_mut().for_each(|l| l.weight[k] /= sum);
        }
    }
}

/// Прочитанная земля: распаковывать её при каждой правке расстановки незачем.
#[derive(Clone, Default)]
pub struct Lands(FxHashMap<(Key, Key), (usize, Arc<Land>)>);

impl Session {
    /// Запись земли внешней ячейки.
    pub fn land_of(&self, cell: Key) -> Option<Key> {
        self.children(cell).into_iter().find(|k| self.sig_of(*k) == Some(*b"LAND"))
    }
    /// Земля ячеек вокруг: свой мир может брать её у родителя.
    pub fn lands(&self, world: Key, grids: &[(i32, i32)], ready: &mut Lands) -> Vec<Arc<Land>> {
        let from = self.lender(world, 0);
        grids.iter().filter_map(|g| {
            let cell = self.grid_cell(from, *g)?;
            let k = self.land_of(cell)?;
            // Четверти прячет ячейка своего мира, даже если земля взята у родителя.
            let own = self.grid_cell(world, *g).unwrap_or(cell);
            let stamp = self.active.records.get(&k).map_or(0, |r| Arc::as_ptr(r) as usize);
            if let Some((_, l)) = ready.0.get(&(k, own)).filter(|x| x.0 == stamp) {
                return Some(l.clone());
            }
            let l = Arc::new(self.land(k, own, *g)?);
            ready.0.insert((k, own), (stamp, l.clone()));
            Some(l)
        }).collect()
    }
    fn land(&self, k: Key, cell: Key, grid: (i32, i32)) -> Option<Land> {
        let mut known = FxHashMap::default();
        Some(self.show_soil(&self.soil(k)?, k, grid, self.hidden_quads(cell), &mut known))
    }
    /// Какие четверти земли прячет ячейка: биты по номерам четвертей.
    pub fn hidden_quads(&self, cell: Key) -> u8 {
        let mut hide = 0;
        self.peek(cell, &mut |s, d| {
            if s == *b"XCLC" && d.len() >= 9 {
                hide = d[8];
            }
            true
        });
        hide & 15
    }
    /// Запись земли в том виде, в каком её правят.
    pub fn soil(&self, k: Key) -> Option<Soil> {
        let n = SIDE * SIDE;
        let mut l = Soil::default();
        let mut last = None;
        let mut over: [Vec<(u16, Coat)>; 4] = Default::default();
        let plugin = *self.versions(k).last()?;
        self.peek(k, &mut |s, d| {
            let tex = |d: &[u8]| self.global(plugin, u32at(d, 0));
            match &s {
                b"VHGT" => l.heights = heights(d).unwrap_or_default(),
                b"VNML" if d.len() >= n * 3 => l.normals = d.chunks_exact(3).take(n).map(|c| [c[0] as i8, c[1] as i8, c[2] as i8]).collect(),
                b"VCLR" if d.len() >= n * 3 => l.colors = Some(d.chunks_exact(3).take(n).map(|c| [c[0], c[1], c[2]]).collect()),
                b"BTXT" if d.len() >= 8 && d[4] < 4 => l.quads[d[4] as usize].base = tex(d),
                b"ATXT" if d.len() >= 8 && d[4] < 4 => {
                    over[d[4] as usize].push((u16::from_le_bytes([d[6], d[7]]), Coat { texture: tex(d), weight: vec![0.0; HALF * HALF] }));
                    last = Some(d[4] as usize);
                }
                b"VTXT" => {
                    if let Some(w) = last.take().and_then(|q| over[q].last_mut()) {
                        for c in d.chunks_exact(8) {
                            if let Some(x) = w.1.weight.get_mut(u16::from_le_bytes([c[0], c[1]]) as usize) {
                                *x = f32::from_bits(u32at(c, 4)).clamp(0.0, 1.0);
                            }
                        }
                    }
                }
                _ => {}
            }
            true
        })?;
        if l.heights.is_empty() {
            return None;
        }
        if l.normals.is_empty() {
            l.normals = vec![[0, 0, 127]; n];
        }
        for (q, mut v) in l.quads.iter_mut().zip(over) {
            v.sort_by_key(|x| x.0);
            q.coats = v.into_iter().map(|x| x.1).collect();
        }
        Some(l)
    }
    /// Земля для рисования. `known` — уже найденные текстуры.
    #[allow(clippy::type_complexity)]
    pub fn show_soil(&self, s: &Soil, key: Key, grid: (i32, i32), hide: u8, known: &mut FxHashMap<Option<Key>, ([String; 2], f32)>) -> Land {
        let mut ground = |t: Option<Key>| known.entry(t).or_insert_with(|| self.ground(t)).clone();
        let mut l = Land {
            key,
            grid,
            heights: s.heights.clone(),
            normals: s.normals.iter().map(|c| {
                let v = c.map(|x| x as f32);
                let k = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1.0);
                v.map(|x| x / k)
            }).collect(),
            colors: s.colors.as_ref().map_or_else(|| vec![[1.0; 3]; SIDE * SIDE], |c| c.iter().map(|c| c.map(|x| x as f32 / 255.0)).collect()),
            quads: Default::default(),
        };
        for (i, q) in l.quads.iter_mut().enumerate() {
            q.hidden = hide >> i & 1 != 0;
            let (textures, gloss) = ground(s.quads[i].base);
            q.layers.push(Layer { textures, texture: s.quads[i].base, gloss, weight: vec![1.0; HALF * HALF] });
            for c in &s.quads[i].coats {
                let (textures, gloss) = ground(c.texture);
                q.layers.push(Layer { textures, texture: c.texture, gloss, weight: c.weight.clone() });
            }
            share(&mut q.layers);
        }
        l
    }
    /// Текстуры и блеск записи `LTEX`.
    pub(crate) fn ground(&self, texture: Option<Key>) -> ([String; 2], f32) {
        let (mut set, mut gloss) = (None, 30.0);
        let r = texture.and_then(|k| self.peek(k, &mut |s, d| {
            match &s {
                b"TNAM" if d.len() >= 4 => set = Some(u32at(d, 0)),
                b"SNAM" if !d.is_empty() => gloss = d[0] as f32,
                _ => {}
            }
            true
        }));
        let t = r.zip(set).and_then(|((p, _), f)| self.global(p, f)).and_then(|t| crate::actor::textures(self, t));
        (t.map_or(DIRT.map(String::from), |t| {
            let [a, b, ..] = t;
            [a, b]
        }), gloss)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heights_are_sums_of_steps() {
        let mut d = 100f32.to_le_bytes().to_vec();
        d.extend(vec![0u8; SIDE * SIDE + 3]);
        // Первая строка: +2 в начале и −1 на третьей точке; вторая строка начинается на 5 ниже начала первой.
        d[4] = 2;
        d[4 + 2] = 0xFF;
        d[4 + SIDE] = 0xFB;
        let h = heights(&d).unwrap();
        assert_eq!((h[0], h[1], h[2], h[32], h[SIDE], h[SIDE + 5], h[SIDE * 2]), (816.0, 816.0, 808.0, 808.0, 776.0, 776.0, 776.0));
        assert!(heights(&d[..100]).is_none());
    }
    #[test]
    fn the_base_takes_what_is_left() {
        let l = |w: [f32; 3]| Layer { textures: Default::default(), texture: None, gloss: 0.0, weight: w.to_vec() };
        let mut v = [l([1.0; 3]), l([0.0, 0.25, 0.8]), l([0.0, 0.5, 0.8])];
        share(&mut v);
        assert_eq!(v.map(|l| l.weight), [vec![1.0, 0.25, 0.0], vec![0.0, 0.25, 0.5], vec![0.0, 0.5, 0.5]]);
    }
    #[test]
    fn height_between_points_lies_on_the_drawn_triangle() {
        let heights = (0..SIDE * SIDE).map(|i| ((i * 7919) % 97) as f32).collect::<Vec<_>>();
        let l = Land { key: 0, grid: (-1, 2), heights, normals: vec![], colors: vec![], quads: Default::default() };
        assert_eq!((l.point(0, 0)[0], l.point(32, 32)[1]), (-4096.0, 3.0 * 4096.0));
        for t in l.triangles(true).iter().step_by(37) {
            let p = t.map(|i| l.point(i as usize % SIDE, i as usize / SIDE));
            let mid: [f32; 3] = std::array::from_fn(|k| p[0][k] * 0.5 + p[1][k] * 0.3 + p[2][k] * 0.2);
            assert!((l.height(mid[0], mid[1]) - mid[2]).abs() < 0.05, "{mid:?} {}", l.height(mid[0], mid[1]));
            // Лицом вверх.
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1]], [p[2][0] - p[0][0], p[2][1] - p[0][1]]);
            assert!(u[0] * v[1] - u[1] * v[0] > 0.0);
        }
        assert_eq!(l.triangles(false).len(), 2048);
    }
}
