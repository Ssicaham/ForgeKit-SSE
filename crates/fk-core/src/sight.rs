//! Какая дальняя земля видна из ячейки (`TVDT`). В CK это «Precompute Occlusion» в окне World LOD.
//!
//! Запись разобрана на 112 ячейках, сделанных CK (`docs/CK-0.10.md`): по биту на каждую плитку дальней земли, дерево
//! обходится сверху вниз, дети идут ЮЗ, СЗ, ЮВ, СВ, младший бит первым, всё дополнено до целых четырёх байт. Единица —
//! плитка видна; если видна маленькая, видны и все большие над ней. Как CK решает, что видно, неизвестно: здесь это
//! честный взгляд поверх гор с запасом в сторону «видно», чтобы в игре не появлялись дыры.
use crate::land::{Lands, SIDE};
use crate::session::{Key, Session};
use crate::tops::put_sub;
use crate::world::CELL;
use anyhow::{ensure, Result};
use rayon::prelude::*;


type Grid = (i32, i32);
/// Сторона квадрата, по которым смотрим: четыре в ячейке.
const PART: i32 = 4;
const BLOCK: f32 = CELL / PART as f32;
/// Как смотреть. Чем числа больше, тем чаще плитка считается видимой.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Glance {
    /// Глаза над самым высоким местом квадрата.
    pub eyes: f32,
    /// Запас на то, чего нет в сводке высот.
    pub spare: f32,
    /// Высота деревьев и домов там, где наибольшие высоты не посчитаны.
    pub things: f32,
    /// Чем считать преграду: ноль — самым низким местом хребта, единица — самым высоким.
    pub firm: f32,
    /// Со скольких мест по стороне ячейки смотреть: 4, 2 или 1.
    pub spots: i32,
}
impl Default for Glance {
    fn default() -> Glance {
        Glance { eyes: 200.0, spare: 64.0, things: 1536.0, firm: 0.0, spots: 4 }
    }
}

/// Дерево плиток мира: угол и сторона — из файла настроек дальней земли.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quads {
    pub corner: Grid,
    pub size: i32,
}
impl Quads {
    /// Сколько бит в записи.
    pub fn bits(self) -> usize {
        let (mut n, mut k, mut l) = (0, 1, self.size);
        while l >= 4 { n += k; k *= 4; l /= 2 }
        n
    }
    pub fn len(self) -> usize {
        self.bits().div_ceil(32) * 4
    }
    fn walk(self, f: &mut dyn FnMut(usize, i32, Grid)) {
        fn go(q: Quads, at: &mut usize, l: i32, x: i32, y: i32, f: &mut dyn FnMut(usize, i32, Grid)) {
            f(*at, l, (x, y));
            *at += 1;
            if l > 4 { let h = l / 2; for (i, j) in [(0, 0), (0, h), (h, 0), (h, h)] { go(q, at, h, x + i, y + j, f) } }
        }
        if self.size >= 4 { go(self, &mut 0, self.size, self.corner.0, self.corner.1, f) }
    }
    /// Собрать запись; `seen` отвечает для самых маленьких плиток, большие видны вместе с ними.
    pub fn write(self, seen: &dyn Fn(Grid) -> bool) -> Vec<u8> {
        let mut all: Vec<(i32, Grid, bool)> = Vec::with_capacity(self.bits());
        self.walk(&mut |_, l, g| all.push((l, g, l == 4 && seen(g))));
        // Дети стоят в списке после родителя, поэтому с конца каждый успевает передать своё наверх.
        let mut path: Vec<usize> = vec![];
        for i in 0..all.len() {
            while path.last().is_some_and(|p| all[*p].0 <= all[i].0) { path.pop(); }
            if all[i].2 { for p in &path { all[*p].2 = true } }
            path.push(i);
        }
        let mut o = vec![0u8; self.len()];
        all.iter().enumerate().filter(|x| x.1.2).for_each(|(i, _)| o[i / 8] |= 1 << (i % 8));
        o
    }
    /// Видимые плитки записи: размер и угол. `None` — запись другого размера.
    pub fn read(self, d: &[u8]) -> Option<Vec<(i32, Grid)>> {
        if d.len() != self.len() { return None }
        let mut v = vec![];
        self.walk(&mut |i, l, g| if d[i / 8] >> (i % 8) & 1 == 1 { v.push((l, g)) });
        Some(v)
    }
    fn leaf(self, g: Grid) -> Option<usize> {
        let (n, x, y) = (self.size / 4, (g.0 - self.corner.0).div_euclid(4), (g.1 - self.corner.1).div_euclid(4));
        ((0..n).contains(&x) && (0..n).contains(&y)).then(|| (y * n + x) as usize)
    }
}

/// Высоты мира квадратами: чем закрывает взгляд и до какой высоты видно.
struct Hills {
    lo: Grid,
    wide: i32,
    tall: i32,
    /// Самое высокое место вместе с предметами и преграда: самое низкое место хребта, который взгляд всё равно должен
    /// пересечь.
    parts: Vec<[f32; 2]>,
    /// Самое высокое место земли.
    soil: Vec<f32>,
    /// Номер маленькой плитки, в которой лежит квадрат; вне дерева — последний, лишний.
    leaf: Vec<u32>,
    /// Выше этого в мире нет ничего.
    top: f32,
}
impl Hills {
    fn new(s: &Session, world: Key, q: Quads, grids: &[Grid], how: &Glance, tick: &(dyn Fn() -> bool + Sync)) -> Option<Hills> {
        let (lo, hi) = grids.iter().fold(((i32::MAX, i32::MAX), (i32::MIN, i32::MIN)), |(l, h), g| ((l.0.min(g.0), l.1.min(g.1)), (h.0.max(g.0), h.1.max(g.1))));
        let (wide, tall) = ((hi.0 - lo.0 + 1) * PART, (hi.1 - lo.1 + 1) * PART);
        let n = (wide * tall) as usize;
        let none = (q.size / 4 * (q.size / 4)) as u32;
        let leaf = (0..n as i32).map(|i| q.leaf((lo.0 + i % wide / PART, lo.1 + i / wide / PART)).map_or(none, |k| k as u32)).collect();
        let mut h = Hills { lo, wide, tall, parts: vec![[f32::MIN; 2]; n], soil: vec![f32::MIN; n], leaf, top: f32::MIN };
        let wet = s.wet(world, grids);
        let sheet = s.tops_sheet(world);
        let mut ready = Lands::default();
        for part in grids.chunks(256) {
            if !tick() { return None }
            for l in s.lands(world, part, &mut ready) {
                let q = sheet.as_ref().and_then(|s| s.get(l.grid)).filter(|q| *q != [0; 4]);
                let w = wet.get(&l.grid).copied().unwrap_or(f32::MIN);
                for by in 0..PART {
                    for bx in 0..PART {
                        let k = 32 / PART as usize;
                        let z = |i: usize, j: usize| l.heights[(by as usize * k + j) * SIDE + bx as usize * k + i];
                        let top = |f: &dyn Fn(usize, usize) -> f32| (0..=k).map(|a| (0..=k).map(|b| f(a, b)).fold(f32::MIN, f32::max)).fold(f32::MAX, f32::min);
                        let wall = top(&|a, b| z(b, a)).min(top(&|a, b| z(a, b)));
                        let soil = (0..=k).flat_map(|j| (0..=k).map(move |i| (i, j))).map(|(i, j)| z(i, j)).fold(f32::MIN, f32::max);
                        let at = h.at(((l.grid.0 - lo.0) * PART + bx, (l.grid.1 - lo.1) * PART + by));
                        let things = q.map_or(soil + how.things, |q| (q[(by / 2 * 2 + bx / 2) as usize] as f32 - 64.0) * 256.0 + how.spare);
                        let peak = things.max(soil.max(w) + how.spare);
                        h.soil[at] = soil.max(w);
                        h.parts[at] = [peak, (wall + (soil - wall) * how.firm).max(w)];
                        h.top = h.top.max(peak);
                    }
                }
            }
        }
        Some(h)
    }
    fn at(&self, g: Grid) -> usize {
        (g.1 * self.wide + g.0) as usize
    }
    /// Отметить всё, что видно из середины этого квадрата. Это главный цикл расчёта: лучей тысячи, квадратов в каждом
    /// сотни, поэтому деление только там, где горизонт поднялся.
    fn look(&self, from: Grid, eyes: f32, seen: &mut [bool]) {
        const HALF: f32 = BLOCK / 2.0;
        let eye = self.soil[self.at(from)] + eyes;
        let top = self.top - eye;
        let mut ray = |to: Grid| {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let n = dx.abs().max(dy.abs());
            if n == 0 { return }
            let step = (dx as f32 / n as f32).hypot(dy as f32 / n as f32) * BLOCK;
            // Место на луче — с шестнадцатью двоичными знаками после запятой.
            let (sx, sy) = ((dx << 16) / n, (dy << 16) / n);
            let (mut x, mut y) = ((from.0 << 16) + 0x8000, (from.1 << 16) + 0x8000);
            let mut high = f32::MIN;
            for i in 1..=n {
                (x, y) = (x + sx, y + sy);
                let d = step * i as f32;
                // Горизонт выше всего, что есть в мире: дальше не видно ничего.
                if high > 0.0 && top < high * (d - HALF) { return }
                let k = ((y >> 16) * self.wide + (x >> 16)) as usize;
                let [peak, wall] = self.parts[k];
                if peak == f32::MIN { continue }
                // Ближний край квадрата ближе его середины: так видно больше, а не меньше.
                let z = peak - eye;
                if high == f32::MIN || z >= high * if z > 0.0 { d - HALF } else { d + HALF } { seen[self.leaf[k] as usize] = true }
                let w = wall - eye;
                let far = if w > 0.0 { d + HALF } else { d - HALF };
                if high == f32::MIN || w > high * far { high = w / far }
            }
        };
        for x in 0..self.wide { ray((x, 0)); ray((x, self.tall - 1)) }
        for y in 1..self.tall - 1 { ray((0, y)); ray((self.wide - 1, y)) }
    }
}

/// Что получилось.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub cells: usize,
    pub changed: usize,
    /// Какая доля маленьких плиток, где есть ячейки мира, закрыта горами.
    pub hidden: f32,
}

impl Session {
    pub fn sight(&self, cell: Key) -> Option<Vec<u8>> {
        let mut v = None;
        self.peek(cell, &mut |s, d| { if s == *b"TVDT" { v = Some(d.to_vec()) } v.is_none() });
        v
    }
    /// Посчитать видимость для этих ячеек. `None` — остановлено.
    pub fn look_around(&self, world: Key, q: Quads, cells: &[(Grid, Key)], tick: &(dyn Fn() -> bool + Sync)) -> Option<Vec<(Key, Vec<u8>)>> {
        self.look_with(world, q, cells, &Glance::default(), tick)
    }
    pub fn look_with(&self, world: Key, q: Quads, cells: &[(Grid, Key)], how: &Glance, tick: &(dyn Fn() -> bool + Sync)) -> Option<Vec<(Key, Vec<u8>)>> {
        let from = self.lender(world, 0);
        let all: Vec<Grid> = self.map().world(from).map(|w| w.grid.keys().copied().collect()).unwrap_or_default();
        if all.is_empty() { return Some(vec![]) }
        let h = Hills::new(self, world, q, &all, how, tick)?;
        cells.par_iter().map(|(g, c)| {
            if !tick() { return None }
            let mut seen = vec![false; ((q.size / 4) * (q.size / 4)) as usize + 1];
            // Плитки под ногами и вокруг видны всегда.
            for y in -1..=1 { for x in -1..=1 { if let Some(i) = q.leaf((g.0 + x, g.1 + y)) { seen[i] = true } } }
            let at = ((g.0 - h.lo.0) * PART, (g.1 - h.lo.1) * PART);
            if at.0 >= 0 && at.1 >= 0 && at.0 < h.wide && at.1 < h.tall {
                let gap = PART / how.spots.clamp(1, PART);
                for y in (gap / 2..PART).step_by(gap as usize) {
                    for x in (gap / 2..PART).step_by(gap as usize) {
                        let p = (at.0 + x, at.1 + y);
                        if h.soil[h.at(p)] > f32::MIN {
                            h.look(p, how.eyes, &mut seen);
                        }
                    }
                }
            } else { seen.fill(true) }
            Some((*c, q.write(&|t| q.leaf(t).is_some_and(|i| seen[i]))))
        }).collect()
    }
    /// Записать видимость в ячейки одной отменой.
    pub fn set_sight(&mut self, q: Quads, all: Vec<(Key, Vec<u8>)>) -> Result<Seen> {
        ensure!(q.size >= 4 && q.size <= 1024 && (q.size as u32).is_power_of_two(), t!("сторона дальней земли должна быть степенью двойки"));
        ensure!(all.iter().all(|x| x.1.len() == q.len()), t!("видимость посчитана для другого мира"));
        let mut r = Seen { cells: all.len(), ..Default::default() };
        // Плитки за краем мира не видны никогда: в счёт они не идут.
        let there: rustc_hash::FxHashSet<usize> = all.first().and_then(|x| self.world_of(x.0)).and_then(|w| self.map().world(self.lender(w, 0)).map(|m| m.grid.keys().filter_map(|g| q.leaf(*g)).collect())).unwrap_or_default();
        let on: usize = all.par_iter().map(|(_, d)| q.read(d).unwrap().iter().filter(|x| x.0 == 4 && q.leaf(x.1).is_some_and(|i| there.contains(&i))).count()).sum();
        r.hidden = 1.0 - on as f32 / (all.len() * there.len()).max(1) as f32;
        let odd: Vec<(Key, Vec<u8>)> = all.into_iter().filter(|(c, d)| self.sight(*c).as_ref() != Some(d)).collect();
        r.changed = odd.len();
        if odd.is_empty() { return Ok(r) }
        self.txn(tf!("Видимость дальней земли ({})", odd.len()), None, |s| {
            for (c, d) in odd {
                let r = s.ensure_active(c)?;
                let mut subs = r.subs()?;
                put_sub(&mut subs, b"TVDT", d, &[b"EDID", b"FULL", b"DATA", b"XCLC", b"XCLL"]);
                s.put(c, Some(r.with_subs(&subs)));
            }
            Ok(r)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relief::{Lay, Relief};
    use crate::session::ActiveSpec;
    use crate::shift::Block;
    #[test]
    fn the_tree_has_the_size_and_order_of_the_games_records() {
        let q = Quads { corner: (-96, -96), size: 256 };
        assert_eq!((q.bits(), q.len()), (5461, 684));
        // Плитка у самого угла: её цепочка занимает первые семь бит.
        let d = q.write(&|g| g == (-96, -96));
        assert_eq!(&d[..2], [0x7F, 0]);
        assert!(d[2..].iter().all(|b| *b == 0));
        // Вторая маленькая плитка — к северу от первой, третья — к востоку.
        assert_eq!(q.write(&|g| g == (-96, -92))[0], 0b1011_1111);
        assert_eq!(q.write(&|g| g == (-92, -96))[..2], [0b0011_1111, 1]);
        let far = q.write(&|g| g == (156, 156));
        assert_eq!(q.read(&far).unwrap(), [(256, (-96, -96)), (128, (32, 32)), (64, (96, 96)), (32, (128, 128)), (16, (144, 144)), (8, (152, 152)), (4, (156, 156))]);
        assert!(q.read(&far[1..]).is_none() && (5461..5472).all(|i| far[i / 8] >> (i % 8) & 1 == 0));
        assert_eq!(Quads { corner: (0, 0), size: 32 }.bits(), 1 + 4 + 16 + 64);
    }
    fn world(h: impl Fn(i32, i32) -> f32) -> (tempfile::TempDir, Session, Key) {
        let t = tempfile::tempdir().unwrap();
        let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
        let w = s.create_world("MyWorld").unwrap();
        let mut m = Relief::flat(Block::new((0, 0), (31, 7)), 0.0);
        for y in 0..m.tall { for x in 0..m.wide { m.h[y * m.wide + x] = h(x as i32, y as i32) } }
        s.lay_relief(w, &m, None, Lay { create: true, lean: true, all: true }).unwrap();
        s.seal();
        (t, s, w)
    }
    #[test]
    fn a_ridge_hides_what_is_behind_it() {
        // Хребет вдоль всего мира на x = 16 ячеек; по обе стороны ровно.
        let (_t, mut s, w) = world(|x, _| (6000.0 - (x - 16 * 32).abs() as f32 * 60.0).max(0.0));
        let q = Quads { corner: (0, 0), size: 32 };
        let cells: Vec<(Grid, Key)> = s.map().world(w).unwrap().grid.iter().map(|(g, c)| (*g, *c)).collect();
        let v = s.look_around(w, q, &cells, &|| true).unwrap();
        let of = |g: Grid| -> Vec<Grid> { let c = cells.iter().find(|c| c.0 == g).unwrap().1; q.read(&v.iter().find(|x| x.0 == c).unwrap().1).unwrap().into_iter().filter(|x| x.0 == 4).map(|x| x.1).collect() };
        let low = of((4, 4));
        assert!(low.contains(&(4, 4)) && low.contains(&(0, 0)) && low.contains(&(12, 4)), "{low:?}");
        assert!(!low.contains(&(24, 4)) && !low.contains(&(28, 0)), "за хребтом: {low:?}");
        // С гребня видно всё, где есть земля.
        assert_eq!(of((16, 4)).len(), 16);
        assert!(s.look_around(w, q, &cells, &|| false).is_none());
        let r = s.set_sight(q, v.clone()).unwrap();
        assert!(r.changed == cells.len() && r.hidden > 0.3, "{r:?}");
        assert_eq!(s.set_sight(q, v).unwrap().changed, 0);
        assert_eq!(s.sight(cells[0].1).unwrap().len(), q.len());
        s.undo().unwrap();
        assert!(s.sight(cells[0].1).is_none());
    }
    #[test]
    fn on_flat_ground_everything_is_visible() {
        let (_t, s, w) = world(|_, _| 512.0);
        let q = Quads { corner: (0, 0), size: 32 };
        let c = s.grid_cell(w, (3, 3)).unwrap();
        let v = s.look_around(w, q, &[((3, 3), c)], &|| true).unwrap();
        assert_eq!(q.read(&v[0].1).unwrap().iter().filter(|x| x.0 == 4).count(), 16);
    }
}
