//! Наибольшие высоты (`MHDT`): до какой высоты в каждом месте мира что-нибудь есть. В CK это «Generate Max Height Data».
//!
//! Правило найдено на записях, сделанных CK (`docs/CK-0.10.md`). Ячейка: число f32 и 32 × 32 байта столбцами с
//! юго-запада, квадрат 128 × 128; верх квадрата округлён вверх до 128, число — самый низкий из верхов, байт — сколько
//! шагов по 128 над ним. Мир: углы в ячейках и по четыре байта на ячейку, столбцами с юго-запада; байт — 64 и верх
//! четверти, округлённый вверх до 256 и делённый на 256; четверти идут ЮЗ, ЮВ, СЗ, СВ.
use crate::land::{Soil, SIDE, STEP};
use crate::plugin::Sub;
use crate::session::{Key, Session};
use crate::world::CELL;
use anyhow::{ensure, Result};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;

pub const SQUARES: usize = 32;
const HIGH: f32 = 256.0;
/// На столько квадрат шире для предметов, в долях стороны.
const EDGE: f32 = 1.0 / 128.0;
type V3 = [f32; 3];
type Grid = (i32, i32);

/// Верх каждого квадрата ячейки; `f32::MIN` — в квадрате ничего нет.
#[derive(Clone, PartialEq, Debug)]
pub struct Tops {
    pub grid: Grid,
    pub up: Vec<f32>,
}
impl Tops {
    pub fn new(grid: Grid) -> Tops {
        Tops { grid, up: vec![f32::MIN; SQUARES * SQUARES] }
    }
    fn lift(&mut self, x: usize, y: usize, z: f32) {
        let u = &mut self.up[x * SQUARES + y];
        *u = u.max(z);
    }
    pub fn soil(&mut self, s: &Soil) {
        for x in 0..SQUARES {
            for y in 0..SQUARES {
                let at = |i: usize, j: usize| s.heights[(y + j) * SIDE + x + i];
                self.lift(x, y, at(0, 0).max(at(1, 0)).max(at(0, 1)).max(at(1, 1)));
            }
        }
    }
    pub fn water(&mut self, z: f32) {
        self.up.iter_mut().for_each(|u| *u = u.max(z));
    }
    /// Треугольник предмета: в каждом квадрате считается только та его часть, что лежит над ним. Край предмета точно на
    /// границе относится к обоим квадратам: так записывает CK, поэтому квадрат на единицу шире с каждой стороны.
    pub fn tri(&mut self, c: [V3; 3]) {
        if c.iter().flatten().any(|x| !x.is_finite()) { return }
        let home = [self.grid.0 as f32 * CELL, self.grid.1 as f32 * CELL];
        let p = c.map(|p| [(p[0] - home[0]) / STEP, (p[1] - home[1]) / STEP, p[2]]);
        let span = |i: usize| {
            let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q[i]), a.1.max(q[i])));
            let (lo, hi) = (lo - EDGE, hi + EDGE);
            (lo.floor().max(0.0) as usize, ((hi.ceil() - 1.0).max(lo.floor()).min(SQUARES as f32 - 1.0)) as isize, hi < 0.0 || lo >= SQUARES as f32)
        };
        let ((x0, x1, nx), (y0, y1, ny)) = (span(0), span(1));
        if nx || ny || x1 < x0 as isize || y1 < y0 as isize { return }
        if x0 as isize == x1 && y0 as isize == y1 {
            return self.lift(x0, y0, p[0][2].max(p[1][2]).max(p[2][2]));
        }
        for x in x0..=x1 as usize {
            let col = between(&p, 0, x as f32 - EDGE, x as f32 + 1.0 + EDGE);
            for y in y0..=y1 as usize {
                let part = between(&col, 1, y as f32 - EDGE, y as f32 + 1.0 + EDGE);
                if let Some(z) = part.iter().map(|q| q[2]).reduce(f32::max) { self.lift(x, y, z) }
            }
        }
    }
    pub fn mesh(&mut self, v: &[V3], t: &[[u32; 3]]) {
        t.iter().for_each(|k| self.tri(k.map(|i| v[i as usize])));
    }
    /// Верхи в шагах по 128: пустой квадрат стоит на самом низком.
    fn steps(&self) -> Option<(i32, Vec<u8>)> {
        let n: Vec<Option<i32>> = self.up.iter().map(|u| (*u > -1e9).then(|| (u / STEP).ceil() as i32)).collect();
        let low = n.iter().flatten().min().copied()?;
        Some((low, n.iter().map(|x| x.map_or(0, |x| (x - low).clamp(0, 255) as u8)).collect()))
    }
    /// Поле `MHDT` ячейки; `None` — в ней нет ни земли, ни воды, ни предметов.
    pub fn write(&self) -> Option<Vec<u8>> {
        let (low, b) = self.steps()?;
        Some([&(low as f32 * STEP).to_le_bytes()[..], &b].concat())
    }
}
/// Часть многоугольника между двумя прямыми поперёк оси.
fn between(p: &[V3], axis: usize, lo: f32, hi: f32) -> Vec<V3> {
    let mut v = p.to_vec();
    for (at, s) in [(lo, 1.0f32), (hi, -1.0)] {
        let side = |q: &V3| (q[axis] - at) * s;
        let mut out = Vec::with_capacity(v.len() + 1);
        for i in 0..v.len() {
            let (a, b) = (v[i], v[(i + 1) % v.len()]);
            let (x, y) = (side(&a), side(&b));
            if x >= 0.0 { out.push(a) }
            if (x < 0.0) != (y < 0.0) {
                let k = x / (x - y);
                out.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k));
            }
        }
        v = out;
    }
    v
}
/// Четыре байта ячейки в сводке мира — по её полю `MHDT`.
pub fn quarters(cell: &[u8]) -> Option<[u8; 4]> {
    let low = f32::from_le_bytes(cell.get(..4)?.try_into().ok()?);
    let b = cell.get(4..4 + SQUARES * SQUARES)?;
    Some(std::array::from_fn(|q| {
        let (x, y) = (q % 2 * 16, q / 2 * 16);
        let top = (x..x + 16).flat_map(|x| (y..y + 16).map(move |y| b[x * SQUARES + y])).max().unwrap();
        (64.0 + ((low + top as f32 * STEP) / HIGH).ceil()).clamp(0.0, 255.0) as u8
    }))
}
/// Сводка мира: углы в ячейках и байты столбцами.
#[derive(Clone, PartialEq, Debug)]
pub struct Sheet {
    pub lo: Grid,
    pub hi: Grid,
    pub b: Vec<u8>,
}
impl Sheet {
    pub fn new(lo: Grid, hi: Grid) -> Sheet {
        Sheet { lo, hi, b: vec![0; ((hi.0 - lo.0 + 1).max(0) as usize) * ((hi.1 - lo.1 + 1).max(0) as usize) * 4] }
    }
    pub fn read(d: &[u8]) -> Option<Sheet> {
        let g = |i: usize| Some(i16::from_le_bytes(d.get(i * 2..i * 2 + 2)?.try_into().unwrap()) as i32);
        let mut s = Sheet::new((g(0)?, g(1)?), (g(2)?, g(3)?));
        (d.len() == 8 + s.b.len()).then(|| { s.b.copy_from_slice(&d[8..]); s })
    }
    pub fn write(&self) -> Vec<u8> {
        let mut o: Vec<u8> = [self.lo.0, self.lo.1, self.hi.0, self.hi.1].iter().flat_map(|x| (*x as i16).to_le_bytes()).collect();
        o.extend(&self.b);
        o
    }
    fn at(&self, g: Grid) -> Option<usize> {
        let tall = self.hi.1 - self.lo.1 + 1;
        (g.0 >= self.lo.0 && g.0 <= self.hi.0 && g.1 >= self.lo.1 && g.1 <= self.hi.1).then(|| (((g.0 - self.lo.0) * tall + g.1 - self.lo.1) * 4) as usize)
    }
    pub fn get(&self, g: Grid) -> Option<[u8; 4]> {
        self.at(g).map(|i| self.b[i..i + 4].try_into().unwrap())
    }
    pub fn set(&mut self, g: Grid, q: [u8; 4]) {
        if let Some(i) = self.at(g) { self.b[i..i + 4].copy_from_slice(&q) }
    }
    /// Та же сводка на большем прямоугольнике.
    pub fn grown(&self, lo: Grid, hi: Grid) -> Sheet {
        let mut n = Sheet::new((self.lo.0.min(lo.0), self.lo.1.min(lo.1)), (self.hi.0.max(hi.0), self.hi.1.max(hi.1)));
        for x in self.lo.0..=self.hi.0 { for y in self.lo.1..=self.hi.1 { n.set((x, y), self.get((x, y)).unwrap()) } }
        n
    }
}
/// Заменить подзапись или вставить её после последней из `after`.
pub(crate) fn put_sub(subs: &mut Vec<Sub>, sig: &[u8; 4], data: Vec<u8>, after: &[&[u8; 4]]) {
    match subs.iter_mut().find(|x| x.sig == *sig) {
        Some(x) => x.data = data,
        None => {
            let i = subs.iter().rposition(|x| after.iter().any(|a| x.sig == **a)).map_or(0, |i| i + 1);
            subs.insert(i, Sub { sig: *sig, data });
        }
    }
}

impl Session {
    /// Помещения, в которых активный плагин что-то менял.
    pub fn touched_rooms(&self) -> Vec<Key> {
        let mut v: Vec<Key> = self.active.records.keys().filter_map(|k| if self.sig_of(*k) == Some(*b"CELL") { Some(*k) } else { self.parent(*k).map(|p| p.0) }).filter(|c| self.sig_of(*c) == Some(*b"CELL") && self.world_of(*c).is_none()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Верхи ячейки по земле и воде. Предметы добавляет тот, кто умеет читать их столкновения.
    pub fn bare_tops(&self, world: Key, cells: &[(Grid, Key)]) -> Vec<Tops> {
        let wet = self.wet(world, &cells.iter().map(|c| c.0).collect::<Vec<_>>());
        let (from, bare) = (self.lender(world, 0), self.bare_height(world));
        cells.par_iter().map(|(g, c)| {
            let mut t = Tops::new(*g);
            let land = if from == world { Some(*c) } else { self.grid_cell(from, *g) };
            // Без своей земли под ячейкой лежит земля мира по умолчанию.
            match land.and_then(|c| self.land_of(c)).and_then(|k| self.soil(k)) { Some(s) => t.soil(&s), None => t.water(bare) }
            if let Some(z) = wet.get(g) { t.water(*z) }
            t
        }).collect()
    }
    /// Наибольшие высоты, записанные у ячейки.
    pub fn tops_field(&self, cell: Key) -> Option<Vec<u8>> {
        let mut v = None;
        self.peek(cell, &mut |s, d| { if s == *b"MHDT" { v = Some(d.to_vec()) } v.is_none() });
        v
    }
    pub fn tops_sheet(&self, world: Key) -> Option<Sheet> {
        let mut v = None;
        self.peek(world, &mut |s, d| { if s == *b"MHDT" { v = Sheet::read(d) } v.is_none() });
        v
    }
    /// Внешние ячейки мира, где активный плагин менял землю или объекты.
    pub fn touched_cells(&self, world: Key) -> Vec<(Grid, Key)> {
        let mut out: BTreeMap<Grid, Key> = BTreeMap::new();
        let home = self.home_cell(world);
        let near: Vec<(Grid, Key)> = self.active.records.par_iter().filter_map(|(k, r)| {
            let cell = match &r.h.sig { b"LAND" | b"REFR" | b"ACHR" | b"NAVM" => self.parent(*k)?.0, _ => return None };
            if Some(cell) == home {
                let g = self.placed(*k)?.spot.grid();
                return Some((g, self.grid_cell(world, g)?));
            }
            (self.world_of(cell) == Some(world)).then_some(())?;
            Some((self.cell_at(cell)?.0?, cell))
        }).collect();
        out.extend(near);
        out.into_iter().collect()
    }
    /// Записать верхи ячеек и сводку их мира одной отменой. Возвращает, у скольких ячеек они были другими.
    pub fn set_tops(&mut self, world: Key, tops: &[Tops]) -> Result<usize> {
        ensure!(self.sig_of(world) == Some(*b"WRLD"), t!("это не мир"));
        let cells: Vec<(Key, Grid, Vec<u8>)> = tops.par_iter().filter_map(|t| Some((self.grid_cell(world, t.grid)?, t.grid, t.write()?))).collect();
        let odd: Vec<bool> = cells.par_iter().map(|c| self.tops_field(c.0).as_ref() != Some(&c.2)).collect();
        // Мир без сводки получает её на все свои ячейки: пустых мест в ней быть не должно.
        let old = self.tops_sheet(world);
        let mut all: FxHashMap<Grid, [u8; 4]> = cells.iter().filter_map(|c| Some((c.1, quarters(&c.2)?))).collect();
        if old.is_none() {
            for w in self.map().worlds.iter().filter(|w| w.key == world) {
                for (g, c) in &w.grid {
                    if let (false, Some(q)) = (all.contains_key(g), self.tops_field(*c).and_then(|d| quarters(&d))) { all.insert(*g, q); }
                }
            }
        }
        let Some((lo, hi)) = all.keys().fold(None, |a: Option<(Grid, Grid)>, g| Some(a.map_or((*g, *g), |(l, h)| ((l.0.min(g.0), l.1.min(g.1)), (h.0.max(g.0), h.1.max(g.1)))))) else { return Ok(0) };
        let mut sheet = old.as_ref().map_or_else(|| Sheet::new(lo, hi), |s| s.grown(lo, hi));
        all.iter().for_each(|(g, q)| sheet.set(*g, *q));
        let n = odd.iter().filter(|x| **x).count();
        if n == 0 && old.as_ref() == Some(&sheet) { return Ok(0) }
        self.txn(tf!("Наибольшие высоты ({n})"), None, |s| {
            for ((c, _, b), _) in cells.into_iter().zip(&odd).filter(|x| *x.1) {
                let r = s.ensure_active(c)?;
                let mut subs = r.subs()?;
                put_sub(&mut subs, b"MHDT", b, &[b"EDID", b"FULL", b"DATA", b"XCLC", b"XCLL", b"TVDT"]);
                s.put(c, Some(r.with_subs(&subs)));
            }
            if old.as_ref() != Some(&sheet) {
                let r = s.ensure_active(world)?;
                let mut subs = r.subs()?;
                put_sub(&mut subs, b"MHDT", sheet.write(), &[b"EDID", b"RNAM"]);
                s.put(world, Some(r.with_subs(&subs)));
            }
            Ok(n)
        })
    }
    /// «Recalc Land Normals»: пересчитать нормали земли этих клеток. Возвращает, у скольких ячеек они были другими.
    pub fn renew_normals(&mut self, world: Key, grids: &[Grid]) -> Result<usize> {
        // Кромка общая с соседями: без них её нормали получились бы другими.
        let mut near: Vec<Grid> = grids.iter().flat_map(|g| (-1..=1).flat_map(move |y| (-1..=1).map(move |x| (g.0 + x, g.1 + y)))).collect();
        near.sort_unstable();
        near.dedup();
        let mut g = self.open_ground(world, &near);
        let n = g.renew_normals(grids);
        if n > 0 { self.save_ground(&g, t!("пересчитать нормали"))? }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn soil(f: impl Fn(usize, usize) -> f32) -> Soil {
        Soil { heights: (0..SIDE * SIDE).map(|i| f(i % SIDE, i / SIDE)).collect(), normals: vec![[0, 0, 127]; SIDE * SIDE], colors: None, quads: Default::default() }
    }
    #[test]
    fn heights_are_rounded_up_and_counted_from_the_lowest() {
        let mut t = Tops::new((2, -1));
        assert_eq!(t.write(), None);
        // Склон на восток: 8 единиц на точку. Углы квадрата общие, поэтому верх квадрата x — точка x + 1.
        t.soil(&soil(|x, _| 1000.0 + x as f32 * 8.0));
        let b = t.write().unwrap();
        assert_eq!((b.len(), f32::from_le_bytes(b[..4].try_into().unwrap())), (1028, 1024.0));
        assert_eq!((b[4], b[4 + 3 * 32], b[4 + 31 * 32 + 31]), (0, 1, 2), "1008 → 1024, 1032 → 1152, 1256 → 1280");
        // Вода поднимает всё, что ниже.
        t.water(1100.0);
        assert_eq!(f32::from_le_bytes(t.write().unwrap()[..4].try_into().unwrap()), 1152.0);
        assert_eq!(quarters(&t.write().unwrap()), Some([64 + 5, 64 + 5, 64 + 5, 64 + 5]));
    }
    #[test]
    fn a_roof_counts_only_above_its_squares() {
        let mut t = Tops::new((2, -1));
        t.water(0.0);
        let at = |x: f32, y: f32, z: f32| [2.0 * CELL + x, -CELL + y, z];
        // Скат от 0 до 1280 на протяжении десяти квадратов, шириной ровно в один.
        let v = [at(128.0, 256.0, 0.0), at(128.0, 384.0, 0.0), at(1408.0, 256.0, 1280.0), at(1408.0, 384.0, 1280.0)];
        t.mesh(&v, &[[0, 1, 2], [1, 3, 2]]);
        let col = |y: usize| (0..13).map(|x| t.up[x * 32 + y]).collect::<Vec<_>>();
        assert_eq!(col(2).iter().map(|z| z.round()).collect::<Vec<_>>(), [1.0, 129.0, 257.0, 385.0, 513.0, 641.0, 769.0, 897.0, 1025.0, 1153.0, 1280.0, 1280.0, 0.0]);
        // Край ровно на границе виден и соседнему ряду, а дальше — уже нет.
        assert_eq!((col(1)[5].round(), col(3)[5].round()), (641.0, 641.0));
        assert!(col(0).iter().chain(&col(4)).all(|z| *z == 0.0), "через ряд крыши не видно");
        // То, что стоит в другой ячейке, сюда не попадает.
        let was = t.clone();
        t.tri([[0.0, 0.0, 9000.0], [100.0, 0.0, 9000.0], [0.0, 100.0, 9000.0]]);
        t.tri([[f32::NAN; 3]; 3]);
        assert_eq!(t, was);
    }
    #[test]
    fn without_land_the_ground_of_the_world_counts() {
        let t = tempfile::tempdir().unwrap();
        let mut s = Session::load(t.path(), &[], crate::session::ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
        let w = s.create_world("MyWorld").unwrap();
        let k = s.create(*b"STAT", "Thing").unwrap();
        s.place(k, crate::place::Site::World(w), crate::world::Spot { pos: [100.0, 100.0, 0.0], ..Default::default() }).unwrap();
        let c = s.grid_cell(w, (0, 0)).unwrap();
        assert!(s.land_of(c).is_none());
        let want = s.bare_height(w).max(s.wet(w, &[(0, 0)]).get(&(0, 0)).copied().unwrap_or(f32::MIN));
        assert!(s.bare_tops(w, &[((0, 0), c)])[0].up.iter().all(|z| *z == want) && want > -1e6);
    }
    #[test]
    fn the_sheet_of_a_world_is_kept_when_it_grows() {
        let mut s = Sheet::new((-1, 2), (1, 3));
        s.set((0, 3), [1, 2, 3, 4]);
        s.set((9, 9), [9; 4]);
        assert_eq!(Sheet::read(&s.write()), Some(s.clone()));
        assert_eq!((s.b.len(), &s.b[12..16]), (24, &[1u8, 2, 3, 4][..]), "столбцами с юго-запада");
        let n = s.grown((-3, 0), (0, 0));
        assert_eq!((n.lo, n.hi, n.get((0, 3)), n.get((-3, 0)), n.get((5, 0))), ((-3, 0), (1, 3), Some([1, 2, 3, 4]), Some([0; 4]), None));
        assert!(Sheet::read(&s.write()[..20]).is_none());
    }
}
