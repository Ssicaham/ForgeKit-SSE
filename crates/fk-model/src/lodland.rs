//! Сетка дальней земли: из высот ячеек выбираются точки, которые важнее всего, пока не наберётся нужное число
//! треугольников. Так устроены и готовые плитки игры: точки стоят ровно на сетке земли и ровно на её высоте,
//! треугольников около двух тысяч, по краям юбка.
use crate::nif::raw::Raw;
use fk_core::land::{Land, HALF, SIDE};
use fk_core::world::CELL;
use rustc_hash::FxHashMap;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

const NONE: u32 = u32::MAX;

/// Сетка высот со стороной `side` точек.
pub struct Field {
    pub side: usize,
    pub high: Vec<f32>,
}
impl Field {
    fn at(&self, x: i32, y: i32) -> f32 {
        self.high[y as usize * self.side + x as usize]
    }
}
#[derive(Clone, Copy)]
struct Tri {
    v: [u32; 3],
    /// Сосед через сторону от `v[i]` к `v[i+1]`.
    near: [u32; 3],
    /// Худшая точка внутри и насколько она отстоит.
    worst: (f32, i32, i32),
    /// Растёт при каждом изменении: старые записи очереди узнаются по нему.
    turn: u32,
}
struct Item {
    err: f32,
    tri: u32,
    turn: u32,
}
impl PartialEq for Item {
    fn eq(&self, o: &Item) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Item) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Item) -> Ordering {
        self.err.total_cmp(&o.err).then(o.tri.cmp(&self.tri))
    }
}
struct Net<'a> {
    f: &'a Field,
    pts: Vec<(i32, i32)>,
    tris: Vec<Tri>,
    heap: BinaryHeap<Item>,
}
/// Удвоенная площадь: больше нуля — против часовой стрелки.
fn area(a: (i32, i32), b: (i32, i32), c: (i32, i32)) -> i64 {
    (b.0 - a.0) as i64 * (c.1 - a.1) as i64 - (b.1 - a.1) as i64 * (c.0 - a.0) as i64
}
/// Лежит ли `d` внутри круга через `a`, `b`, `c`.
fn inside(a: (i32, i32), b: (i32, i32), c: (i32, i32), d: (i32, i32)) -> bool {
    let r = |p: (i32, i32)| { let (x, y) = ((p.0 - d.0) as i64, (p.1 - d.1) as i64); (x, y, x * x + y * y) };
    let (a, b, c) = (r(a), r(b), r(c));
    a.0 * (b.1 * c.2 - c.1 * b.2) - a.1 * (b.0 * c.2 - c.0 * b.2) + a.2 * (b.0 * c.1 - c.0 * b.1) > 0
}

impl Net<'_> {
    fn p(&self, v: u32) -> (i32, i32) {
        self.pts[v as usize]
    }
    /// Найти худшую точку треугольника и поставить его в очередь.
    fn scan(&mut self, t: u32) {
        let [a, b, c] = self.tris[t as usize].v.map(|v| self.p(v));
        let all = area(a, b, c) as f64;
        let z = [a, b, c].map(|p| self.f.at(p.0, p.1) as f64);
        let mut worst = (0f32, a.0, a.1);
        let (y0, y1) = (a.1.min(b.1).min(c.1), a.1.max(b.1).max(c.1));
        for y in y0..=y1 {
            // Отрезок строки внутри треугольника: по знакам трёх сторон.
            let (mut lo, mut hi) = (a.0.min(b.0).min(c.0), a.0.max(b.0).max(c.0));
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (dx, dy) = ((q.0 - p.0) as i64, (q.1 - p.1) as i64);
                // dx·(y−py) − dy·(x−px) ≥ 0
                let k = dx * (y - p.1) as i64 + dy * p.0 as i64;
                match dy.cmp(&0) {
                    Ordering::Greater => hi = hi.min(k.div_euclid(dy) as i32),
                    Ordering::Less => lo = lo.max(-(k.div_euclid(-dy)) as i32),
                    Ordering::Equal if k < 0 => (lo, hi) = (1, 0),
                    _ => {}
                }
            }
            for x in lo..=hi {
                let (u, v) = (area(b, c, (x, y)) as f64, area(c, a, (x, y)) as f64);
                let h = (u * z[0] + v * z[1] + (all - u - v) * z[2]) / all;
                let e = (self.f.at(x, y) as f64 - h).abs() as f32;
                if e > worst.0 {
                    worst = (e, x, y);
                }
            }
        }
        let t2 = &mut self.tris[t as usize];
        t2.worst = worst;
        t2.turn += 1;
        if worst.0 > 0.0 {
            self.heap.push(Item { err: worst.0, tri: t, turn: t2.turn });
        }
    }
    fn link(&mut self, t: u32, from: u32, to: u32) {
        if t != NONE {
            if let Some(n) = self.tris[t as usize].near.iter_mut().find(|n| **n == from) {
                *n = to;
            }
        }
    }
    fn add(&mut self, v: [u32; 3], near: [u32; 3]) -> u32 {
        self.tris.push(Tri { v, near, worst: (0.0, 0, 0), turn: 0 });
        self.tris.len() as u32 - 1
    }
    fn put(&mut self, t: u32, v: [u32; 3], near: [u32; 3]) {
        (self.tris[t as usize].v, self.tris[t as usize].near) = (v, near);
    }
    /// Повернуть общую сторону, пока соседи не станут треугольниками Делоне. Сторона `i` лежит напротив новой точки.
    fn settle(&mut self, t: u32, i: usize, touched: &mut Vec<u32>) {
        let mut todo = vec![(t, self.tris[t as usize].v[i])];
        while let Some((t, from)) = todo.pop() {
            let me = self.tris[t as usize];
            let Some(i) = me.v.iter().position(|v| *v == from) else { continue };
            let (a, b, c, o) = (me.v[i], me.v[(i + 1) % 3], me.v[(i + 2) % 3], me.near[i]);
            if o == NONE {
                continue;
            }
            let them = self.tris[o as usize];
            let j = them.near.iter().position(|n| *n == t).unwrap();
            let d = them.v[(j + 2) % 3];
            if !inside(self.p(a), self.p(b), self.p(c), self.p(d)) {
                continue;
            }
            // Было (a b c) и (b a d), стало (c a d) и (c d b).
            let (nbc, nca) = (me.near[(i + 1) % 3], me.near[(i + 2) % 3]);
            let (nad, ndb) = (them.near[(j + 1) % 3], them.near[(j + 2) % 3]);
            self.put(t, [c, a, d], [nca, nad, o]);
            self.put(o, [c, d, b], [t, ndb, nbc]);
            self.link(nad, o, t);
            self.link(nbc, t, o);
            touched.extend([t, o]);
            // Стороны напротив новой точки c.
            todo.push((t, a));
            todo.push((o, d));
        }
    }
    fn insert(&mut self, t: u32) {
        let (_, x, y) = self.tris[t as usize].worst;
        let p = self.pts.len() as u32;
        self.pts.push((x, y));
        let me = self.tris[t as usize];
        let edge = (0..3).find(|i| area(self.p(me.v[*i]), self.p(me.v[(*i + 1) % 3]), (x, y)) == 0);
        let mut touched = vec![t];
        let mut check = vec![];
        if let Some(i) = edge {
            // Точка на стороне: делятся оба треугольника.
            let (a, b, c, o) = (me.v[i], me.v[(i + 1) % 3], me.v[(i + 2) % 3], me.near[i]);
            let (nbc, nca) = (me.near[(i + 1) % 3], me.near[(i + 2) % 3]);
            let t2 = self.add([p, b, c], [NONE, nbc, t]);
            self.put(t, [a, p, c], [NONE, t2, nca]);
            self.link(nbc, t, t2);
            touched.push(t2);
            check.extend([(t, 2), (t2, 1)]);
            if o != NONE {
                let them = self.tris[o as usize];
                let j = them.near.iter().position(|n| *n == t).unwrap();
                let d = them.v[(j + 2) % 3];
                let (nad, ndb) = (them.near[(j + 1) % 3], them.near[(j + 2) % 3]);
                let o2 = self.add([a, d, p], [nad, o, t]);
                self.put(o, [p, d, b], [o2, ndb, t2]);
                self.link(nad, o, o2);
                self.tris[t as usize].near[0] = o2;
                self.tris[t2 as usize].near[0] = o;
                touched.extend([o, o2]);
                check.extend([(o, 1), (o2, 0)]);
            }
        } else {
            let ([a, b, c], [nab, nbc, nca]) = (me.v, me.near);
            let t2 = self.add([b, c, p], [nbc, NONE, t]);
            let t3 = self.add([c, a, p], [nca, t, t2]);
            self.tris[t2 as usize].near[1] = t3;
            self.put(t, [a, b, p], [nab, t2, t3]);
            self.link(nbc, t, t2);
            self.link(nca, t, t3);
            touched.extend([t2, t3]);
            check.extend([(t, 0), (t2, 0), (t3, 0)]);
        }
        for (t, i) in check {
            self.settle(t, i, &mut touched);
        }
        touched.sort_unstable();
        touched.dedup();
        for t in touched {
            self.scan(t);
        }
    }
}

/// Отличие готовой сетки от земли: среднее по точкам и наибольшее.
pub fn error(f: &Field, pts: &[(i32, i32)], tris: &[[u32; 3]]) -> (f32, f32) {
    let (mut sum, mut n, mut most) = (0f64, 0usize, 0f32);
    for t in tris {
        let v = t.map(|i| pts[i as usize]);
        let all = area(v[0], v[1], v[2]) as f64;
        if all <= 0.0 { continue }
        for y in v.iter().map(|p| p.1).min().unwrap()..=v.iter().map(|p| p.1).max().unwrap() {
            for x in v.iter().map(|p| p.0).min().unwrap()..=v.iter().map(|p| p.0).max().unwrap() {
                let k = [area(v[1], v[2], (x, y)), area(v[2], v[0], (x, y)), area(v[0], v[1], (x, y))];
                if k.iter().all(|k| *k >= 0) {
                    let h = (0..3).map(|i| k[i] as f64 * f.at(v[i].0, v[i].1) as f64).sum::<f64>() / all;
                    let e = (h - f.at(x, y) as f64).abs();
                    sum += e;
                    n += 1;
                    most = most.max(e as f32);
                }
            }
        }
    }
    ((sum / n.max(1) as f64) as f32, most)
}
/// Упрощённая сетка: точки (столбец, строка) и треугольники против часовой стрелки, если смотреть сверху.
pub struct Mesh {
    pub pts: Vec<(i32, i32)>,
    pub tris: Vec<[u32; 3]>,
    /// Наибольшее отличие от настоящей земли.
    pub off: f32,
}
/// Набрать не больше `most` треугольников; остановиться раньше, если отличие меньше `enough`.
pub fn thin(f: &Field, most: usize, enough: f32) -> Mesh {
    let n = f.side as i32 - 1;
    let mut net = Net { f, pts: vec![(0, 0), (n, 0), (n, n), (0, n)], tris: vec![], heap: BinaryHeap::new() };
    net.add([0, 1, 2], [NONE, NONE, 1]);
    net.add([0, 2, 3], [0, NONE, NONE]);
    net.scan(0);
    net.scan(1);
    while net.tris.len() + 2 <= most {
        let Some(i) = net.heap.pop() else { break };
        if net.tris[i.tri as usize].turn != i.turn {
            continue;
        }
        if i.err <= enough {
            break;
        }
        net.insert(i.tri);
    }
    let off = net.tris.iter().map(|t| t.worst.0).fold(0.0, f32::max);
    Mesh { tris: net.tris.iter().map(|t| t.v).collect(), pts: net.pts, off }
}

/// Плитка: `level` ячеек по стороне, угол на юго-западе.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tile {
    pub level: i32,
    pub x: i32,
    pub y: i32,
}
impl Tile {
    pub fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        (0..self.level).flat_map(move |i| (0..self.level).map(move |j| (self.x + i, self.y + j)))
    }
    pub fn name(self, world: &str) -> String {
        format!("{world}.{}.{}.{}", self.level, self.x, self.y)
    }
}
/// Земля и вода мира.
pub struct Ground {
    pub land: FxHashMap<(i32, i32), Arc<Land>>,
    pub water: FxHashMap<(i32, i32), f32>,
    /// Высота там, где земли нет.
    pub bare: f32,
}
/// Сторона плитки в единицах модели; в мире она больше в `level` раз.
pub(crate) const WIDE: f32 = CELL;
/// На столько опущена юбка, в единицах модели.
const SKIRT: f32 = 250.0;
/// Треугольников земли в плитке вместе с юбкой около двух тысяч, как у готовых.
const MOST: usize = 1950;

impl Ground {
    /// Высота в точке общей сетки мира (шаг — 1/32 ячейки).
    fn dot(&self, x: i32, y: i32) -> f32 {
        let (cx, cy) = (x.div_euclid(32), y.div_euclid(32));
        let (i, j) = (x.rem_euclid(32) as usize, y.rem_euclid(32) as usize);
        // Точка на границе есть у обеих ячеек: берём ту, где земля есть.
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            if (dx == 1 && i != 0) || (dy == 1 && j != 0) {
                continue;
            }
            if let Some(l) = self.land.get(&(cx - dx, cy - dy)) {
                return l.heights[(j + dy as usize * 32) * SIDE + i + dx as usize * 32];
            }
        }
        self.bare
    }
    /// Высота земли в точке мира; там, где земли нет, ответа нет.
    pub fn height(&self, x: f32, y: f32) -> Option<f32> {
        self.land.get(&((x / CELL).floor() as i32, (y / CELL).floor() as i32)).map(|l| l.height(x, y))
    }
    pub fn field(&self, t: Tile) -> Field {
        // Дальше восьми ячеек каждая точка земли не нужна: сетка редеет, но плитка остаётся 256 на 256.
        let step = (t.level / 8).max(1);
        let side = (t.level * 32 / step) as usize + 1;
        Field { side, high: (0..side * side).map(|i| self.dot(t.x * 32 + (i % side) as i32 * step, t.y * 32 + (i / side) as i32 * step)).collect() }
    }
    /// Сетки земли и воды плитки. `None` — земли в ней нет.
    pub fn lumps(&self, t: Tile) -> Option<Lumps> {
        if !t.cells().any(|c| self.land.contains_key(&c)) {
            return None;
        }
        let f = self.field(t);
        let m = thin(&f, MOST, 0.5 * t.level as f32);
        let k = WIDE / (f.side - 1) as f32;
        let land = Lump { v: m.pts.iter().map(|p| [p.0 as f32 * k, p.1 as f32 * k, f.at(p.0, p.1) / t.level as f32]).collect(), tris: m.tris.iter().map(|t| t.map(|i| i as u16)).collect() };
        let water = self.pools(t).into_iter().map(|p| {
            let mut m = Lump::default();
            for ((x, y), h) in p {
                let (w, n) = (WIDE / t.level as f32, m.v.len() as u16);
                let (a, b, z) = ((x - t.x) as f32 * w, (y - t.y) as f32 * w, h / t.level as f32);
                m.v.extend([[a, b, z], [a + w, b, z], [a, b + w, z], [a + w, b + w, z]]);
                m.tris.extend([[n, n + 1, n + 2], [n + 1, n + 3, n + 2]]);
            }
            m
        }).collect();
        Some(Lumps { land, water })
    }
    /// Модель плитки. `None` — земли в ней нет.
    pub fn model(&self, t: Tile, world: &str) -> Option<Vec<u8>> {
        self.lumps(t).map(|l| l.model(t, world))
    }
    /// Вода плитки: ячейки, где она выше самого низкого места земли. Рядом каждая высота — своя форма.
    fn pools(&self, t: Tile) -> Vec<Vec<((i32, i32), f32)>> {
        let mut v: Vec<Vec<((i32, i32), f32)>> = vec![];
        for c in t.cells() {
            let Some(h) = self.water.get(&c).copied() else { continue };
            let low = self.land.get(&c).map_or(self.bare, |l| l.heights.iter().copied().fold(f32::MAX, f32::min));
            if low >= h {
                continue;
            }
            match v.iter_mut().find(|p| t.level != 4 || p[0].1 == h) {
                Some(p) => p.push((c, h)),
                None => v.push(vec![(c, h)]),
            }
        }
        v
    }
}
/// Сетка одной части плитки: в единицах модели, без юбки.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lump {
    pub v: Vec<[f32; 3]>,
    pub tris: Vec<[u16; 3]>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lumps {
    pub land: Lump,
    pub water: Vec<Lump>,
}
impl Lumps {
    /// Земля с юбкой: край плитки уходит вниз, чтобы между соседями не было щелей.
    fn skirted(&self) -> Lump {
        let mut m = self.land.clone();
        let mut used: FxHashMap<(u16, u16), u32> = FxHashMap::default();
        for f in &m.tris { for e in 0..3 { let (a, b) = (f[e], f[(e + 1) % 3]); *used.entry((a.min(b), a.max(b))).or_default() += 1 } }
        let mut low: FxHashMap<u16, u16> = FxHashMap::default();
        for f in self.land.tris.iter() {
            for e in 0..3 {
                let (a, b) = (f[e], f[(e + 1) % 3]);
                let (p, q) = (self.land.v[a as usize], self.land.v[b as usize]);
                let edge = (0..2).any(|i| p[i] == q[i] && (p[i] == 0.0 || p[i] == WIDE));
                if !edge || used[&(a.min(b), a.max(b))] != 1 { continue }
                let mut down = |i: u16, v: &mut Vec<[f32; 3]>| *low.entry(i).or_insert_with(|| { let p = v[i as usize]; v.push([p[0], p[1], p[2] - SKIRT]); v.len() as u16 - 1 });
                let (c, d) = (down(a, &mut m.v), down(b, &mut m.v));
                m.tris.extend([[a, c, d], [a, d, b]]);
            }
        }
        m
    }
    /// Модель плитки в том же виде, что у готовых плиток игры.
    pub fn model(&self, t: Tile, world: &str) -> Vec<u8> {
        let Lump { v, tris } = self.skirted();
        let mut o = Raw { bs: 100, marks: std::array::from_fn(|_| vec![0]), strings: ["chunk", "land", "WATER"].map(|s| s.as_bytes().to_vec()).into(), roots: vec![0], ..Default::default() };
        if self.water.is_empty() {
            o.strings.pop();
        }
        let wet = self.water.len() as i32;
        // Узел, земля, шейдер, текстуры, узел воды, вода, границы.
        let bound = if wet > 0 { 5 + wet + 2 } else { 4 };
        o.blocks.push(("BSMultiBoundNode".into(), holder(0, &if wet > 0 { vec![1, 4] } else { vec![1] }, bound)));
        let half = |x: f32| fk_half(x).to_le_bytes();
        let mut body = vec![];
        for p in &v {
            floats(&mut body, &[p[0], p[1], p[2], 0.0]);
            body.extend(half(p[0] / WIDE));
            body.extend(half(1.0 - p[1] / WIDE));
        }
        o.blocks.push(("BSTriShape".into(), shape(1, t.level as f32, &v, 2, 0x3000_0000_0405, &body, &tris)));
        let mut s = vec![];
        for x in [0x12u32, u32::MAX, 0, u32::MAX, 0x8040_1000, 3] { s.extend(x.to_le_bytes()) }
        floats(&mut s, &[0.0, 0.0, 1.0, 1.0]);
        s.extend(3u32.to_le_bytes());
        floats(&mut s, &[0.0, 0.0, 0.0, 1.0]);
        s.extend(0u32.to_le_bytes());
        floats(&mut s, &[1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
        o.blocks.push(("BSLightingShaderProperty".into(), s));
        let mut set = 9u32.to_le_bytes().to_vec();
        for i in 0..9 {
            let p = match i { 0 => format!("Data\\Textures\\Terrain\\{world}\\{}.DDS", t.name(world)), 1 => format!("Data\\Textures\\Terrain\\{world}\\{}_n.DDS", t.name(world)), _ => String::new() };
            set.extend((p.len() as u32).to_le_bytes());
            set.extend(p.as_bytes());
        }
        o.blocks.push(("BSShaderTextureSet".into(), set));
        let big = |v: &[[f32; 3]]| v.iter().map(|p| p.map(|x| x * t.level as f32)).collect::<Vec<_>>();
        if wet > 0 {
            o.blocks.push(("BSMultiBoundNode".into(), holder(2, &(5..5 + wet).collect::<Vec<_>>(), 5 + wet)));
            let mut every = vec![];
            for Lump { v, tris } in &self.water {
                // Отрезки по ячейкам: столбец за столбцом с юга на север.
                let mut parts = vec![(0u32, 0u32); if t.level == 4 { 16 } else { 1 }];
                let mut tris: Vec<(usize, [u16; 3])> = tris.iter().map(|f| {
                    let part = |i: usize| ((f.iter().map(|k| v[*k as usize][i]).sum::<f32>() / 3.0 / WIDE * 4.0) as usize).min(3);
                    (if t.level == 4 { part(0) * 4 + part(1) } else { 0 }, *f)
                }).collect();
                tris.sort_by_key(|x| x.0);
                for (i, x) in tris.iter().enumerate() {
                    let p = &mut parts[x.0];
                    if p.1 == 0 { p.0 = i as u32 * 3 }
                    p.1 += 1;
                }
                let tris: Vec<[u16; 3]> = tris.into_iter().map(|x| x.1).collect();
                let mut body = vec![];
                v.iter().for_each(|p| floats(&mut body, &[p[0], p[1], p[2], 0.0]));
                let mut b = shape(u32::MAX, t.level as f32, v, -1, 0x1000_0000_0004, &body, &tris);
                b.extend((parts.len() as u32).to_le_bytes());
                for (at, n) in parts {
                    b.push(0);
                    b.extend(at.to_le_bytes());
                    b.extend(n.to_le_bytes());
                }
                o.blocks.push(("BSSubIndexTriShape".into(), b));
                every.extend(big(v));
            }
            cage(&mut o, &every);
        }
        cage(&mut o, &big(&v));
        o.write()
    }
}
pub(crate) fn floats(o: &mut Vec<u8>, v: &[f32]) {
    v.iter().for_each(|x| o.extend(x.to_le_bytes()));
}
pub(crate) fn holder(name: u32, kids: &[i32], bound: i32) -> Vec<u8> {
    let mut b = vec![];
    for v in [name, 0, u32::MAX, 0xE] { b.extend(v.to_le_bytes()) }
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    b.extend(u32::MAX.to_le_bytes());
    b.extend((kids.len() as u32).to_le_bytes());
    kids.iter().for_each(|k| b.extend(k.to_le_bytes()));
    for v in [0, bound, 1] { b.extend(v.to_le_bytes()) }
    b
}
pub(crate) fn shape(name: u32, scale: f32, v: &[[f32; 3]], shader: i32, desc: u64, body: &[u8], tris: &[[u16; 3]]) -> Vec<u8> {
    let mut b = vec![];
    for x in [name, 0, u32::MAX, 0xE] { b.extend(x.to_le_bytes()) }
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, scale]);
    b.extend(u32::MAX.to_le_bytes());
    let (lo, hi) = ends(v);
    let c: [f32; 3] = std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0);
    let r = v.iter().map(|p| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>()).fold(0.0, f32::max).sqrt();
    floats(&mut b, &[c[0], c[1], c[2], r]);
    for x in [-1, shader, -1] { b.extend(x.to_le_bytes()) }
    b.extend(desc.to_le_bytes());
    b.extend((tris.len() as u16).to_le_bytes());
    b.extend((v.len() as u16).to_le_bytes());
    b.extend((body.len() as u32 + tris.len() as u32 * 6).to_le_bytes());
    b.extend(body);
    tris.iter().flatten().for_each(|i| b.extend(i.to_le_bytes()));
    b.extend(0u32.to_le_bytes());
    b
}
pub(crate) fn ends(v: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    (std::array::from_fn(|i| v.iter().map(|p| p[i]).fold(f32::MAX, f32::min)), std::array::from_fn(|i| v.iter().map(|p| p[i]).fold(f32::MIN, f32::max)))
}
/// Границы узла: блок и коробка, в единицах мира.
pub(crate) fn cage(o: &mut Raw, v: &[[f32; 3]]) {
    let n = o.blocks.len() as u32 + 1;
    o.blocks.push(("BSMultiBound".into(), n.to_le_bytes().to_vec()));
    let (lo, hi) = ends(v);
    let mut b = vec![];
    floats(&mut b, &std::array::from_fn::<f32, 3, _>(|i| (lo[i] + hi[i]) / 2.0));
    floats(&mut b, &std::array::from_fn::<f32, 3, _>(|i| ((hi[i] - lo[i]) / 2.0).max(1.0)));
    o.blocks.push(("BSMultiBoundAABB".into(), b));
}
/// Число половинной точности.
pub(crate) fn fk_half(x: f32) -> u16 {
    let s = if x < 0.0 { 0x8000 } else { 0 };
    let x = x.abs().min(65504.0);
    if x < 6.1e-5 {
        return s | (x * 16_777_216.0).round() as u16;
    }
    let b = x.to_bits();
    let e = ((b >> 23) as i32 - 112) as u32;
    // Прибавленная половина последнего разряда округляет к ближайшему и переносится в порядок, где это нужно.
    s | (((e << 10) | ((b >> 13) & 0x3FF)) + ((b >> 12) & 1)) as u16
}

/// Сторона картинки плитки и число уровней — как у готовых.
pub const DOTS: usize = 256;
const LEVELS: usize = 8;

impl Ground {
    fn spot(&self, t: Tile, i: usize) -> Option<(&Land, f32, f32)> {
        // Верхняя строка картинки — северный край.
        let k = t.level as f32 / DOTS as f32;
        let (x, y) = ((i % DOTS) as f32 * k + k / 2.0, (DOTS - 1 - i / DOTS) as f32 * k + k / 2.0);
        let l = self.land.get(&(t.x + x as i32, t.y + y as i32))?;
        Some((l, x.fract() * 32.0, y.fract() * 32.0))
    }
    /// Цвет плитки: слои земли по их долям и цвет вершин. `mean` — средний цвет текстуры.
    pub fn colors(&self, t: Tile, mean: &dyn Fn(&str) -> Option<[f32; 4]>) -> Vec<[u8; 4]> {
        let mut known: FxHashMap<String, [f32; 4]> = FxHashMap::default();
        (0..DOTS * DOTS).map(|i| {
            let Some((l, x, y)) = self.spot(t, i) else { return [90, 80, 65, 255] };
            let q = &l.quads[(y >= 16.0) as usize * 2 + (x >= 16.0) as usize];
            let (u, v) = (x - if x >= 16.0 { 16.0 } else { 0.0 }, y - if y >= 16.0 { 16.0 } else { 0.0 });
            let mut c = [0f32; 3];
            for w in &q.layers {
                let k = between(&|a, b| w.weight[b * HALF + a], u, v, HALF);
                if k <= 0.0 { continue }
                let m = *known.entry(w.textures[0].clone()).or_insert_with(|| mean(&w.textures[0]).unwrap_or([110.0, 100.0, 85.0, 255.0]));
                (0..3).for_each(|a| c[a] += m[a] * k);
            }
            let g: [f32; 3] = std::array::from_fn(|a| between(&|p, q| l.colors[q * SIDE + p][a], x, y, SIDE));
            // Готовые плитки светлее самих текстур. Зависимость подобрана по 42 тысячам точек восьми плиток игры:
            // средняя ошибка 6 из 255 против 44 у простого произведения.
            let c: [f32; 3] = std::array::from_fn(|a| (c[a] / 255.0).powf(1.18) * 2.41 * g[a] * 255.0);
            [c[0], c[1], c[2], 255.0].map(|v| v.round().clamp(0.0, 255.0) as u8)
        }).collect()
    }
    /// Наклон земли: X на восток, Y на север, Z вверх.
    pub fn normals(&self, t: Tile) -> Vec<[u8; 4]> {
        (0..DOTS * DOTS).map(|i| {
            let n = self.spot(t, i).map_or([0.0, 0.0, 1.0], |(l, x, y)| std::array::from_fn(|a| between(&|p, q| l.normals[q * SIDE + p][a], x, y, SIDE)));
            let k = n.iter().map(|v: &f32| v * v).sum::<f32>().sqrt().max(1e-6);
            let b = n.map(|v| ((v / k * 0.5 + 0.5) * 255.0).round() as u8);
            // Высота стоит вторым цветом: так у всех готовых плиток.
            [b[0], b[2], b[1], 255]
        }).collect()
    }
    /// Обе картинки плитки файлами DDS.
    pub fn pictures(&self, t: Tile, mean: &dyn Fn(&str) -> Option<[f32; 4]>) -> [Vec<u8>; 2] {
        [crate::dds::write(self.colors(t, mean), DOTS, LEVELS, false), crate::dds::write(self.normals(t), DOTS, LEVELS, true)]
    }
}
/// Значение между точками сетки.
fn between(at: &dyn Fn(usize, usize) -> f32, x: f32, y: f32, side: usize) -> f32 {
    let (i, j) = ((x as usize).min(side - 2), (y as usize).min(side - 2));
    let (u, v) = (x - i as f32, y - j as f32);
    (at(i, j) * (1.0 - u) + at(i + 1, j) * u) * (1.0 - v) + (at(i, j + 1) * (1.0 - u) + at(i + 1, j + 1) * u) * v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dds::{Format, Texture};
    use crate::nif::{Block, Nif};
    use fk_core::land::{Layer, Quad};
    fn hills(side: usize) -> Field {
        let high = (0..side * side).map(|i| {
            let (x, y) = ((i % side) as f32 / side as f32, (i / side) as f32 / side as f32);
            (x * 9.0).sin() * 300.0 + (y * 7.0 + x * 3.0).cos() * 500.0 + if x > 0.6 && y > 0.5 { 900.0 } else { 0.0 }
        }).collect();
        Field { side, high }
    }
    /// Стороны внутри общие ровно у двух треугольников, площади в сумме дают весь квадрат.
    fn whole(m: &Mesh, side: usize) {
        let mut edges = std::collections::HashMap::new();
        let mut sum = 0;
        for t in &m.tris {
            let v = t.map(|i| m.pts[i as usize]);
            let a = area(v[0], v[1], v[2]);
            assert!(a > 0, "вывернутый треугольник {v:?}");
            sum += a;
            for i in 0..3 { *edges.entry((t[i], t[(i + 1) % 3])).or_insert(0) += 1 }
        }
        let n = side as i64 - 1;
        assert_eq!(sum, 2 * n * n);
        for ((a, b), k) in &edges {
            let (p, q) = (m.pts[*a as usize], m.pts[*b as usize]);
            let rim = (p.0 == q.0 && (p.0 == 0 || p.0 as i64 == n)) || (p.1 == q.1 && (p.1 == 0 || p.1 as i64 == n));
            assert!(*k == 1 && edges.contains_key(&(*b, *a)) != rim, "сторона {p:?} {q:?}");
        }
    }
    #[test]
    fn a_flat_square_needs_two_triangles() {
        let m = thin(&Field { side: 33, high: vec![5.0; 33 * 33] }, 2000, 0.0);
        assert_eq!((m.tris.len(), m.off), (2, 0.0));
    }
    #[test]
    fn the_mesh_stays_whole_and_gets_closer() {
        for side in [5, 33, 129] {
            let f = hills(side);
            let mut last = f32::MAX;
            for most in [10, 100, 600, 2048] {
                let m = thin(&f, most, 0.0);
                whole(&m, side);
                assert!(m.tris.len() <= most && m.off <= last * 1.5, "{side} {most}: {} после {last}", m.off);
                last = m.off;
            }
            if side == 5 { assert_eq!(last, 0.0, "все точки взяты") }
        }
        let f = hills(129);
        let m = thin(&f, 2048, 0.0);
        assert!(m.off < 40.0, "{}", m.off);
        // Остановка по точности.
        let k = thin(&f, 100_000, 60.0);
        assert!(k.off <= 60.0 && k.tris.len() < m.tris.len(), "{} {}", k.off, k.tris.len());
    }
    fn world() -> Ground {
        let mut g = Ground { land: FxHashMap::default(), water: FxHashMap::default(), bare: -2048.0 };
        let layer = |t: &str, k: f32| Layer { textures: [t.into(), String::new()], texture: None, gloss: 0.0, weight: vec![k; HALF * HALF] };
        for c in (Tile { level: 4, x: -4, y: 0 }).cells() {
            let heights: Vec<f32> = (0..SIDE * SIDE).map(|i| { let (x, y) = ((c.0 * 32 + (i % SIDE) as i32) as f32, (c.1 * 32 + (i / SIDE) as i32) as f32); (x / 9.0).sin() * 200.0 + y * 8.0 }).collect();
            let quad = Quad { hidden: false, layers: vec![layer("a.dds", 0.25), layer("b.dds", 0.75)] };
            g.land.insert(c, Arc::new(Land { key: 0, grid: c, heights, normals: vec![[0.0, 0.0, 1.0]; SIDE * SIDE], colors: vec![[1.0, 0.5, 1.0]; SIDE * SIDE], quads: std::array::from_fn(|_| quad.clone()) }));
        }
        g.land.remove(&(-1, 3));
        g.water.extend([((-4, 0), 100.0), ((-3, 0), 100.0), ((-4, 1), -5000.0), ((-1, 3), -100.0)]);
        g
    }
    #[test]
    fn a_tile_is_written_like_the_games_own() {
        let g = world();
        let t = Tile { level: 4, x: -4, y: 0 };
        let b = g.model(t, "MyWorld").unwrap();
        let n = Nif::read(&b).unwrap();
        assert!(n.unread.is_empty() && n.broken.is_empty(), "{:?} {:?}", n.unread, n.broken);
        assert_eq!(n.kinds, ["BSMultiBoundNode", "BSTriShape", "BSLightingShaderProperty", "BSShaderTextureSet", "BSMultiBoundNode", "BSSubIndexTriShape", "BSSubIndexTriShape", "BSMultiBound", "BSMultiBoundAABB", "BSMultiBound", "BSMultiBoundAABB"]);
        assert_eq!(n.names, ["chunk", "land", "WATER"]);
        let shapes: Vec<_> = n.blocks.iter().filter_map(|b| if let Block::Shape(s) = b { Some(s) } else { None }).collect();
        let (land, a) = (shapes[0], &shapes[0].verts);
        assert!((1500..2300).contains(&land.tris.len()) && land.av.tr.s == 4.0, "{}", land.tris.len());
        // Каждая точка стоит на земле или на юбке под ней.
        let mut low = 0;
        for (p, uv) in a.pos.iter().zip(&a.uv) {
            let (x, y) = (p[0] / 32.0, p[1] / 32.0);
            let h = g.dot(-128 + x as i32, y as i32) / 4.0;
            assert!(x.fract() == 0.0 && y.fract() == 0.0 && ((p[2] - h).abs() < 0.01 || (p[2] - h + SKIRT).abs() < 0.01), "{p:?} {h}");
            low += ((p[2] - h + SKIRT).abs() < 0.01) as usize;
            assert!((uv[0] - p[0] / WIDE).abs() < 0.001 && (uv[1] - 1.0 + p[1] / WIDE).abs() < 0.001);
        }
        assert!(low >= 8);
        // Верх земли смотрит вверх.
        for t in land.tris.iter().take(1000) {
            let v = t.map(|i| a.pos[i as usize]);
            assert!((v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[1][1] - v[0][1]) * (v[2][0] - v[0][0]) > 0.0);
        }
        // Вода: две ячейки на высоте 100 вместе, яма без земли отдельно; слишком низкой воды не видно.
        let pools: Vec<(usize, f32)> = shapes[1..].iter().map(|s| (s.tris.len(), s.verts.pos[0][2] * 4.0)).collect();
        assert_eq!(pools, [(4, 100.0), (2, -100.0)]);
        assert!(g.model(Tile { level: 4, x: 40, y: 0 }, "MyWorld").is_none(), "без земли плитки нет");
        for l in [8, 16, 32] {
            let n = Nif::read(&g.model(Tile { level: l, x: -l, y: 0 }, "MyWorld").unwrap()).unwrap();
            assert!(n.unread.is_empty() && n.broken.is_empty() && n.kinds.iter().filter(|k| *k == "BSSubIndexTriShape").count() == 1, "{l}");
        }
    }
    #[test]
    fn pictures_show_layers_and_slopes() {
        let g = world();
        let t = Tile { level: 4, x: -4, y: 0 };
        let mean = |p: &str| Some(if p == "a.dds" { [200.0, 200.0, 0.0, 0.0] } else { [0.0, 40.0, 80.0, 0.0] });
        let c = g.colors(t, &mean);
        assert_eq!((c[DOTS * (DOTS - 1)], c[DOTS - 1]), ([90, 78, 111, 255], [90, 80, 65, 255]), "снизу юг, а в правом верхнем углу земли нет");
        assert_eq!(g.normals(t)[0], [128, 255, 128, 255]);
        let [a, b] = g.pictures(t, &mean);
        let (a, b) = (Texture::read(&a).unwrap(), Texture::read(&b).unwrap());
        assert_eq!((a.format, a.mips, b.format, b.width), (Format::Bc1, 8, Format::Bc3, DOTS));
        assert!((-9000..=9000).all(|i| { let x = i as f32 / 1000.0; (crate::nif::half(fk_half(x)) - x).abs() < 0.0005 * x.abs().max(1.0) }));
    }
}
