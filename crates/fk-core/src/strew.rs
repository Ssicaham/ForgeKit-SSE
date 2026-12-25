//! Объекты региона: где вырастут деревья, камни и кусты по его списку. «Generate» из CK.
//!
//! Смысл чисел — по разбору Hoddminir «Region generation, part II»: радиус задаёт клетку со стороной в два радиуса,
//! плотность — вероятность объекта в ней, в процентах; список идёт сверху вниз, дети сразу после родителя; занятое место
//! следующим объектам не достаётся. В файлах самой игры эти списки пусты, поэтому сверить их не с чем.
use crate::ground::Brush;
use crate::place::{angles, matrix, Site};
use crate::plugin::{u32at, Sub};
use crate::session::{Key, Session};
use crate::sky::inside;
use crate::sow::dice;
use crate::world::{Spot, CELL};
use crate::Sig;
use anyhow::{ensure, Result};
use rustc_hash::FxHashMap;

pub mod flag {
    pub const SLOPE: u8 = 1;
    pub const PAINT: u8 = 2;
    pub const SIZE: u8 = 4;
    pub const TURN: [u8; 3] = [8, 16, 32];
    pub const TREE: u8 = 64;
    pub const ROCK: u8 = 128;
}
/// Длина одной строки списка в записи.
const ROW: usize = 52;

/// Строка списка объектов региона.
#[derive(Clone, Debug, PartialEq)]
pub struct Crop {
    pub base: Option<Key>,
    /// Номер строки-родителя в этом же списке.
    pub parent: Option<usize>,
    /// Вероятность в клетке, в процентах.
    pub density: f32,
    /// Вероятность сдвинуться к такому же объекту, в процентах.
    pub cluster: u8,
    pub slope: [u8; 2],
    pub flags: u8,
    /// Ширина полосы вокруг родителя.
    pub band: u16,
    pub radius: u16,
    pub high: [f32; 2],
    pub sink: f32,
    pub sink_var: f32,
    pub size_var: f32,
    /// Разброс поворота в градусах.
    pub turn: [u16; 3],
    /// Байты, смысл которых неизвестен: возвращаются на место как были.
    pub rest: [u8; 8],
}
impl Crop {
    pub fn new(base: Key, parent: Option<usize>) -> Crop {
        Crop { base: Some(base), parent, density: 30.0, cluster: 0, slope: [0, 40], flags: flag::TURN[2], band: if parent.is_some() { 512 } else { 0 }, radius: if parent.is_some() { 128 } else { 512 }, high: [0.0; 2], sink: 0.0, sink_var: 0.0, size_var: 0.0, turn: [0, 0, 360], rest: [0; 8] }
    }
    pub fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }
    /// Сколько таких встанет на ячейку, если земля вся подходит.
    pub fn per_cell(&self) -> f32 {
        (CELL / (self.radius.max(1) as f32 * 2.0)).powi(2) * self.density / 100.0
    }
}
/// Список объектов региона и правила его соседства с другими.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub crops: Vec<Crop>,
    pub priority: u8,
    /// Там, где этот регион накладывается на другие, растёт только он.
    pub alone: bool,
}
/// Будущий объект.
#[derive(Clone, Debug, PartialEq)]
pub struct Seed {
    pub crop: usize,
    pub spot: Spot,
}
/// Земля под объектом: высота и нормаль. `None` — земли нет.
pub type Lay<'a> = dyn Fn([f32; 2]) -> Option<(f32, [f32; 3])> + Sync + 'a;

fn gap(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
/// Расстояние до края области.
fn to_edge(v: &[[f32; 2]], p: [f32; 2]) -> f32 {
    (0..v.len()).map(|i| {
        let (a, b) = (v[i], v[(i + 1) % v.len()]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let k = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
        gap(p, [a[0] + d[0] * k, a[1] + d[1] * k])
    }).fold(f32::MAX, f32::min)
}

/// Кто уже занял место: поиск соседей по клеткам.
struct Taken {
    step: f32,
    at: FxHashMap<(i32, i32), Vec<([f32; 2], f32, bool, usize)>>,
    widest: f32,
}
impl Taken {
    fn tile(&self, p: [f32; 2]) -> (i32, i32) {
        ((p[0] / self.step).floor() as i32, (p[1] / self.step).floor() as i32)
    }
    fn add(&mut self, p: [f32; 2], r: f32, tree: bool, crop: usize) {
        self.widest = self.widest.max(r);
        self.at.entry(self.tile(p)).or_default().push((p, r, tree, crop));
    }
    fn near(&self, p: [f32; 2], reach: f32) -> impl Iterator<Item = &([f32; 2], f32, bool, usize)> {
        let ((x0, y0), (x1, y1)) = (self.tile([p[0] - reach, p[1] - reach]), self.tile([p[0] + reach, p[1] + reach]));
        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (x, y))).filter_map(|t| self.at.get(&t)).flatten()
    }
    /// Свободно ли место для объекта. Деревья отстоят друг от друга вдвое дальше: место нужно и кронам.
    fn free(&self, p: [f32; 2], r: f32, tree: bool, crop: usize) -> bool {
        let wide = if tree { 2.0 } else { 1.0 };
        !self.near(p, (r + self.widest) * wide).any(|(q, s, t, c)| {
            let need = if *c == crop { r } else { (r + s) * 0.9 };
            gap(p, *q) < need * if tree && *t { 2.0 } else { 1.0 }
        })
    }
}

/// Разложить объекты по области. `areas` — спад к краю и границы, `cells` — квадраты, в которых можно ставить, `shut` —
/// места, отданные другим регионам. Одно и то же зерно даёт одно и то же.
pub fn strew(crops: &[Crop], areas: &[(u32, Vec<[f32; 2]>)], cells: &[(i32, i32)], lay: &Lay, shut: &(dyn Fn([f32; 2]) -> bool + Sync), grain: u32) -> Vec<Seed> {
    let widest = crops.iter().map(|c| c.radius).max().unwrap_or(0) as f32;
    let mut busy = Taken { step: (widest * 2.0).max(256.0), at: Default::default(), widest: 0.0 };
    let open: rustc_hash::FxHashSet<(i32, i32)> = cells.iter().copied().collect();
    let allowed = |p: [f32; 2]| open.contains(&((p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32)) && !shut(p);
    // Доля плотности у края области.
    let share = |p: [f32; 2]| areas.iter().filter(|a| a.1.len() > 2 && inside(&a.1, p)).map(|(fall, v)| if *fall == 0 { 1.0 } else { (to_edge(v, p) / *fall as f32).min(1.0) }).fold(0.0, f32::max);
    let mut out: Vec<Seed> = vec![];
    // Сверху вниз; дети — сразу после родителя.
    let mut order: Vec<usize> = vec![];
    fn walk(crops: &[Crop], up: Option<usize>, deep: usize, order: &mut Vec<usize>) {
        for i in (0..crops.len()).filter(|i| crops[*i].parent == up) {
            if deep < 16 && !order.contains(&i) {
                order.push(i);
                walk(crops, Some(i), deep + 1, order);
            }
        }
    }
    walk(crops, None, 0, &mut order);
    for i in order {
        let c = &crops[i];
        if c.base.is_none() || c.radius == 0 || c.density <= 0.0 {
            continue;
        }
        let (r, side) = (c.radius as f32, c.radius as f32 * 2.0);
        let tree = c.has(flag::TREE);
        // Номер места — его клетка: от порядка обхода ничего не зависит.
        let salt = grain.wrapping_mul(0x9E37) ^ (i as u32) << 8;
        let put = |x: i32, y: i32, ring: Option<([f32; 2], f32, f32)>, salt: u32, busy: &mut Taken, out: &mut Vec<Seed>| {
            let roll = |n: u32| dice(x, y, salt ^ n);
            let mut p = [(x as f32 + 0.5 + (roll(1) - 0.5) * 0.7) * side, (y as f32 + 0.5 + (roll(2) - 0.5) * 0.7) * side];
            if roll(3) * 100.0 < c.cluster as f32 {
                let near = busy.near(p, side * 2.0).filter(|q| q.3 == i).min_by(|a, b| gap(a.0, p).total_cmp(&gap(b.0, p)));
                if let Some(q) = near {
                    let l = gap(q.0, p);
                    let k = ((l - r * 1.05) / l.max(1.0)).clamp(0.0, 0.5);
                    p = std::array::from_fn(|i| p[i] + (q.0[i] - p[i]) * k);
                }
            }
            if let Some((mid, from, to)) = ring {
                if !(from..=to).contains(&gap(mid, p)) { return }
            }
            if !allowed(p) || roll(4) * 100.0 >= c.density * share(p) || !busy.free(p, r, tree, i) { return }
            let Some((z, up)) = lay(p) else { return };
            let steep = up[2].clamp(-1.0, 1.0).acos().to_degrees();
            // Нули в обеих высотах CK ставит каждому новому объекту: понимаем их как «без ограничений».
            let any = c.high == [0.0; 2];
            if steep < c.slope[0] as f32 || steep > c.slope[1] as f32 || !any && (z < c.high[0] || z > c.high[1]) { return }
            // Разброс в обе стороны, если так отмечено, иначе только в одну.
            let vary = |n: u32, both: bool| if both { roll(n) * 2.0 - 1.0 } else { roll(n) };
            let turn: [f32; 3] = std::array::from_fn(|k| (c.turn[k] as f32 * vary(5 + k as u32, c.has(flag::TURN[k]))).to_radians());
            let rot = if c.has(flag::SLOPE) { angles(times(lean(up), matrix(turn))) } else { angles(matrix(turn)) };
            let scale = (1.0 + c.size_var * vary(8, c.has(flag::SIZE))).clamp(0.05, 10.0);
            let sink = c.sink + c.sink_var * vary(9, true);
            busy.add(p, r, tree, i);
            out.push(Seed { crop: i, spot: Spot { pos: [p[0], p[1], z - sink], rot, scale: (scale * 1000.0).round() / 1000.0 } });
        };
        match c.parent {
            None => {
                let mut seen: rustc_hash::FxHashSet<(i32, i32)> = Default::default();
                for (_, v) in areas.iter().filter(|a| a.1.len() > 2) {
                    let end = |k: usize, f: fn(f32, f32) -> f32| v.iter().map(|p| p[k]).reduce(f).unwrap();
                    // Только открытые ячейки: регион бывает размером с полмира.
                    let clip = |k: usize, lo: f32, hi: f32| { let g = |c: &(i32, i32)| if k == 0 { c.0 } else { c.1 }; (lo.max(cells.iter().map(g).min().unwrap_or(0) as f32 * CELL), hi.min((cells.iter().map(g).max().unwrap_or(-1) + 1) as f32 * CELL)) };
                    let (x, y) = (clip(0, end(0, f32::min), end(0, f32::max)), clip(1, end(1, f32::min), end(1, f32::max)));
                    for gy in (y.0 / side).floor() as i32..=(y.1 / side).floor() as i32 {
                        for gx in (x.0 / side).floor() as i32..=(x.1 / side).floor() as i32 {
                            if seen.insert((gx, gy)) { put(gx, gy, None, salt, &mut busy, &mut out) }
                        }
                    }
                }
            }
            Some(up) => {
                let from = crops[up].radius as f32;
                let to = from + c.band as f32;
                let parents: Vec<[f32; 2]> = out.iter().filter(|s| s.crop == up).map(|s| [s.spot.pos[0], s.spot.pos[1]]).collect();
                for (n, mid) in parents.into_iter().enumerate() {
                    let g = |v: f32| (v / side).floor() as i32;
                    for gy in g(mid[1] - to)..=g(mid[1] + to) {
                        for gx in g(mid[0] - to)..=g(mid[0] + to) {
                            // Одна клетка может достаться двум родителям: жребий у каждого свой.
                            put(gx, gy, Some((mid, from, to)), salt ^ (n as u32).wrapping_mul(0x5F35), &mut busy, &mut out);
                        }
                    }
                }
            }
        }
    }
    out
}
fn times(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
/// Кратчайший поворот, который кладёт вертикаль на эту нормаль.
fn lean(n: [f32; 3]) -> [[f32; 3]; 3] {
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
    let [x, y, z] = n.map(|v| v / l);
    if z < -0.999 {
        return [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
    }
    let k = 1.0 / (1.0 + z);
    [[1.0 - x * x * k, -x * y * k, x], [-x * y * k, 1.0 - y * y * k, y], [-x, -y, z]]
}

impl Session {
    /// Список объектов региона.
    pub fn plan(&self, k: Key) -> Option<Plan> {
        let (mut r, mut kind, mut has) = (Plan::default(), 0, false);
        let mut raw: Vec<[u8; ROW]> = vec![];
        let (p, _) = self.peek(k, &mut |s, d| {
            match &s {
                b"RDAT" if d.len() >= 6 => {
                    kind = u32at(d, 0);
                    if kind == 2 { (has, r.alone, r.priority) = (true, d[4] & 1 != 0, d[5]) }
                }
                b"RDOT" => raw.extend(d.chunks_exact(ROW).map(|c| <[u8; ROW]>::try_from(c).unwrap())),
                _ => {}
            }
            true
        })?;
        let n = raw.len();
        r.crops = raw.iter().map(|d| {
            let (w, f) = (|o: usize| u16::from_le_bytes([d[o], d[o + 1]]), |o: usize| f32::from_bits(u32at(d, o)));
            let up = w(4) as usize;
            let mut rest = [0; 8];
            rest[..2].copy_from_slice(&d[6..8]);
            rest[2..].copy_from_slice(&d[46..52]);
            Crop { base: self.global(p, u32at(d, 0)), parent: (up < n).then_some(up), density: f(8), cluster: d[12], slope: [d[13], d[14]], flags: d[15], band: w(16), radius: w(18), high: [f(20), f(24)], sink: f(28), sink_var: f(32), size_var: f(36), turn: [w(40), w(42), w(44)], rest }
        }).collect();
        (has || n > 0).then_some(r)
    }
    /// Записать список. Правки одного и того же подряд сливаются в один шаг отмены.
    pub fn set_plan(&mut self, k: Key, p: &Plan) -> Result<()> {
        ensure!(self.sig_of(k) == Some(*b"REGN"), tf!("{}: это не регион", self.describe(k)));
        ensure!(p.crops.iter().all(|c| c.density.is_finite() && c.high.iter().chain([&c.sink, &c.sink_var, &c.size_var]).all(|x| x.is_finite())), t!("в списке не число"));
        self.txn(tf!("{}: объекты региона", self.describe(k)), Some(format!("crops {k}")), |s| {
            s.ensure_active(k)?;
            s.master_all(p.crops.iter().filter_map(|c| c.base))?;
            let mut b = vec![];
            for c in &p.crops {
                b.extend(c.base.map_or(Ok(0), |g| s.local_or_add(g))?.to_le_bytes());
                b.extend(c.parent.map_or(0xFFFF, |p| p as u16).to_le_bytes());
                b.extend(&c.rest[..2]);
                b.extend(c.density.to_le_bytes());
                b.extend([c.cluster, c.slope[0], c.slope[1], c.flags]);
                b.extend([c.band, c.radius].iter().flat_map(|x| x.to_le_bytes()));
                b.extend([c.high[0], c.high[1], c.sink, c.sink_var, c.size_var].iter().flat_map(|x| x.to_le_bytes()));
                b.extend(c.turn.iter().flat_map(|x| x.to_le_bytes()));
                b.extend(&c.rest[2..]);
            }
            let r = s.active.records[&k].clone();
            let mut subs = r.subs()?;
            let head = subs.iter().position(|x| x.sig == *b"RDAT" && x.data.len() >= 6 && u32at(&x.data, 0) == 2);
            let at = match head {
                Some(i) => { (subs[i].data[4], subs[i].data[5]) = (p.alone as u8, p.priority); i + 1 }
                None => {
                    // Перед остальными данными: так они лежат в файлах игры.
                    let i = subs.iter().position(|x| x.sig == *b"RDAT").unwrap_or(subs.len());
                    subs.insert(i, Sub::new(b"RDAT", [&2u32.to_le_bytes()[..], &[p.alone as u8, p.priority, 0, 0]].concat()));
                    i + 1
                }
            };
            let end = subs[at..].iter().position(|x| x.sig == *b"RDAT").map_or(subs.len(), |n| at + n);
            match subs[at..end].iter().position(|x| x.sig == *b"RDOT") {
                Some(i) => subs[at + i].data = b,
                None => subs.insert(at, Sub::new(b"RDOT", b)),
            }
            s.put(k, Some(r.with_subs(&subs)));
            Ok(())
        })
    }
    /// Какие записи годятся в список региона.
    pub fn grows(sig: Sig) -> bool {
        matches!(&sig, b"TREE" | b"FLOR" | b"STAT" | b"MSTT" | b"LTEX")
    }
    /// Что и где вырастет в этих ячейках.
    pub fn seeds(&self, region: Key, cells: &[(i32, i32)], grain: u32) -> Result<Vec<Seed>> {
        let r = self.region(region).filter(|r| r.world.is_some());
        let Some((r, plan)) = r.zip(self.plan(region)) else { anyhow::bail!(t!("у региона нет мира или списка объектов")) };
        let world = r.world.unwrap();
        let mut ready = Default::default();
        let lands = self.lands(world, cells, &mut ready);
        let by: FxHashMap<(i32, i32), _> = lands.iter().map(|l| (l.grid, l.clone())).collect();
        let lay = |p: [f32; 2]| {
            let l = by.get(&((p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32))?;
            // Наклон берём по самой земле рядом: нормали в записи сглажены.
            const D: f32 = 48.0;
            let h = |x: f32, y: f32| l.height(x, y);
            let (dx, dy) = ((h(p[0] + D, p[1]) - h(p[0] - D, p[1])) / (2.0 * D), (h(p[0], p[1] + D) - h(p[0], p[1] - D)) / (2.0 * D));
            let n = (1.0 + dx * dx + dy * dy).sqrt();
            Some((h(p[0], p[1]), [-dx / n, -dy / n, 1.0 / n]))
        };
        // Регион, который растёт один, вытесняет остальных с меньшим приоритетом.
        let above: Vec<_> = self.regions(world).into_iter().filter(|x| x.key != region).filter(|x| self.plan(x.key).is_some_and(|p| p.alone && !p.crops.is_empty() && p.priority > plan.priority)).collect();
        Ok(strew(&plan.crops, &r.areas, cells, &lay, &|p| above.iter().any(|x| x.holds(p)), grain))
    }
    /// Поставить объекты одним шагом отмены. `gone` — прежние объекты этого региона, которые уступают место.
    pub fn plant(&mut self, region: Key, seeds: &[Seed], gone: &[Key]) -> Result<Vec<Key>> {
        let world = self.region(region).and_then(|r| r.world);
        let Some((world, plan)) = world.zip(self.plan(region)) else { anyhow::bail!(t!("у региона нет мира или списка объектов")) };
        ensure!(gone.iter().all(|k| crate::session::key_plugin(*k) == self.active.idx), t!("чужие объекты не убираются"));
        self.txn(tf!("{}: расставить объекты ({})", self.describe(region), seeds.len()), None, |s| {
            for k in gone {
                s.put(*k, None);
                s.set_parent(*k, None);
            }
            let all: Vec<(Key, &Seed)> = seeds.iter().filter_map(|x| Some((plan.crops.get(x.crop)?.base?, x))).collect();
            let (soil, things): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| s.sig_of(x.0) == Some(*b"LTEX"));
            // Текстуры ложатся пятнами в радиус объекта; соседние ячейки открываем ради кромок.
            if !soil.is_empty() {
                let near: std::collections::BTreeSet<(i32, i32)> = soil.iter().flat_map(|(_, x)| { let (a, b) = x.spot.grid(); (-1..=1).flat_map(move |j| (-1..=1).map(move |i| (a + i, b + j))) }).collect();
                let mut g = s.open_ground(world, &near.into_iter().collect::<Vec<_>>());
                for (t, x) in &soil {
                    g.paint(&Brush { at: [x.spot.pos[0], x.spot.pos[1]], radius: plan.crops[x.crop].radius as f32, falloff: 0.5 }, Some(*t), 1.0, 1.0);
                }
                s.write_ground(&g)?;
            }
            things.into_iter().map(|(b, x)| s.place_in(b, Site::World(world), x.spot, None)).collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SQUARE: [[f32; 2]; 4] = [[0.0, 0.0], [16384.0, 0.0], [16384.0, 16384.0], [0.0, 16384.0]];
    fn cells() -> Vec<(i32, i32)> { (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).collect() }
    fn flat(_: [f32; 2]) -> Option<(f32, [f32; 3])> { Some((100.0, [0.0, 0.0, 1.0])) }
    fn go(c: &[Crop], fall: u32, lay: &Lay) -> Vec<Seed> { strew(c, &[(fall, SQUARE.to_vec())], &cells(), lay, &|_| false, 7) }
    fn at(s: &Seed) -> [f32; 2] { [s.spot.pos[0], s.spot.pos[1]] }

    #[test]
    fn the_count_follows_the_formula() {
        for (radius, density) in [(512, 30.0), (256, 100.0), (128, 5.0)] {
            let c = Crop { radius, density, ..Crop::new(1, None) };
            let v = go(std::slice::from_ref(&c), 0, &flat);
            let want = c.per_cell() * 16.0;
            assert!((v.len() as f32 / want - 1.0).abs() < 0.25, "{radius} {density}: {} из {want}", v.len());
            // Одинаковые не стоят друг на друге.
            for (i, a) in v.iter().enumerate() { assert!(v[..i].iter().all(|b| gap(at(a), at(b)) >= radius as f32)) }
        }
        assert_eq!(go(&[Crop::new(1, None)], 0, &flat), go(&[Crop::new(1, None)], 0, &flat), "то же зерно — то же самое");
    }
    #[test]
    fn slope_height_and_edges_are_respected() {
        let c = Crop { radius: 256, density: 100.0, slope: [10, 30], high: [0.0, 5000.0], ..Crop::new(1, None) };
        // Слева ровно, посередине склон 20°, справа 45°; к северу выше.
        let lay = |p: [f32; 2]| { let a = if p[0] < 5000.0 { 0.0f32 } else if p[0] < 10000.0 { 20.0 } else { 45.0 }.to_radians(); Some((p[1], [a.sin(), 0.0, a.cos()])) };
        let v = go(&[c.clone()], 0, &lay);
        assert!(v.len() > 60 && v.iter().all(|s| (5000.0..10000.0).contains(&s.spot.pos[0]) && s.spot.pos[1] <= 5000.0), "{}", v.len());
        let c = Crop { slope: [0, 90], high: [0.0; 2], ..c };
        let (all, soft) = (go(&[c.clone()], 0, &flat), go(&[c.clone()], 4096, &flat));
        let rim = |v: &[Seed]| v.iter().filter(|s| to_edge(&SQUARE, at(s)) < 1024.0).count();
        assert!(rim(&soft) * 4 < rim(&all) && soft.len() > all.len() / 4, "к краю реже: {} и {}", rim(&soft), rim(&all));
        let half = strew(&[c], &[(0, SQUARE.to_vec())], &cells(), &flat, &|p| p[0] < 8192.0, 7);
        assert!(!half.is_empty() && half.iter().all(|s| s.spot.pos[0] >= 8192.0), "место другого региона не занято");
    }
    #[test]
    fn children_stand_around_their_parents_and_trees_keep_apart() {
        let rock = Crop { radius: 400, density: 40.0, ..Crop::new(1, None) };
        let fern = Crop { radius: 100, density: 60.0, band: 500, ..Crop::new(2, Some(0)) };
        let tree = Crop { radius: 200, density: 100.0, flags: flag::TREE, ..Crop::new(3, None) };
        let v = go(&[rock, fern, tree.clone(), Crop { base: Some(4), ..tree }], 0, &flat);
        let of = |i: usize| v.iter().filter(|s| s.crop == i).map(at).collect::<Vec<_>>();
        let (rocks, ferns, a, b) = (of(0), of(1), of(2), of(3));
        assert!(rocks.len() > 10 && ferns.len() > rocks.len() && a.len() > 50, "{} {} {}", rocks.len(), ferns.len(), a.len());
        for f in &ferns { assert!(rocks.iter().any(|r| (400.0..=900.0).contains(&gap(*f, *r)))) }
        for t in &a { assert!(rocks.iter().all(|r| gap(*t, *r) >= 540.0 - 0.1)); assert!(b.iter().all(|u| gap(*t, *u) >= 720.0 - 0.1)) }
    }
    #[test]
    fn objects_lean_turn_and_sink() {
        let n = [0.5f32, 0.0, 0.75f32.sqrt()];
        let c = Crop { radius: 256, density: 100.0, slope: [0, 90], flags: flag::SLOPE | flag::TURN[2], sink: 20.0, sink_var: 5.0, size_var: 0.2, turn: [0, 0, 180], ..Crop::new(1, None) };
        let v = go(&[c], 0, &|_| Some((100.0, n)));
        for s in &v {
            let m = matrix(s.spot.rot);
            assert!((0..3).all(|i| (m[i][2] - n[i]).abs() < 1e-3), "ось вверх лежит вдоль нормали: {m:?}");
            assert!((75.0..=85.0).contains(&s.spot.pos[2]) && (1.0..=1.2).contains(&s.spot.scale));
        }
        let mut a: Vec<f32> = v.iter().map(|s| { let m = matrix(s.spot.rot); m[1][0].atan2(m[0][0]) }).collect();
        a.sort_by(f32::total_cmp);
        assert!(a[0] < -2.0 && a[a.len() - 1] > 2.0, "повернуты по-разному");
    }
    #[test]
    fn a_cluster_pulls_its_kind_together() {
        let near = |cluster: u8| {
            let v = go(&[Crop { radius: 200, density: 30.0, cluster, ..Crop::new(1, None) }], 0, &flat);
            let mut d: Vec<f32> = v.iter().map(|a| v.iter().filter(|b| *b != a).map(|b| gap(at(a), at(b))).fold(f32::MAX, f32::min)).collect();
            d.sort_by(f32::total_cmp);
            d[d.len() / 2]
        };
        assert!(near(100) < near(0) * 0.9, "{} и {}", near(100), near(0));
    }
}
