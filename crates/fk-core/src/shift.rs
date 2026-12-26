//! Перенос и удаление прямоугольника внешних ячеек. В CK это «Adjust Exterior Cells».
use crate::ground::Dot;
use crate::land::{Soil, SIDE};
use crate::nav::{flag, Draft, Out};
use crate::place::Erased;
use crate::plugin::Sub;
use crate::session::{key_plugin, Key, Session};
use crate::tops::put_sub;
use crate::world::{Placed, Spot, CELL, TEMPORARY};
use anyhow::{ensure, Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

type Grid = (i32, i32);

/// Прямоугольник ячеек: юго-западная и северо-восточная, обе входят.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Block {
    pub lo: Grid,
    pub hi: Grid,
}
impl Block {
    pub fn new(a: Grid, b: Grid) -> Block {
        Block { lo: (a.0.min(b.0), a.1.min(b.1)), hi: (a.0.max(b.0), a.1.max(b.1)) }
    }
    pub fn holds(&self, g: Grid) -> bool {
        g.0 >= self.lo.0 && g.0 <= self.hi.0 && g.1 >= self.lo.1 && g.1 <= self.hi.1
    }
    pub fn grids(&self) -> impl Iterator<Item = Grid> + '_ {
        (self.lo.1..=self.hi.1).flat_map(|y| (self.lo.0..=self.hi.0).map(move |x| (x, y)))
    }
    pub fn moved(&self, by: Grid) -> Block {
        Block { lo: (self.lo.0 + by.0, self.lo.1 + by.1), hi: (self.hi.0 + by.0, self.hi.1 + by.1) }
    }
    pub fn size(&self) -> (i32, i32) {
        (self.hi.0 - self.lo.0 + 1, self.hi.1 - self.lo.1 + 1)
    }
}
/// Что переносить или удалять.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Parts {
    pub refs: bool,
    pub navs: bool,
    pub land: bool,
    /// Вода, погода, локация, имя и остальные свойства самих ячеек. В окне CK этого нет.
    pub cell: bool,
}
impl Default for Parts {
    fn default() -> Parts {
        Parts { refs: true, navs: true, land: true, cell: true }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shift {
    pub world: Key,
    pub from: Block,
    pub by: Grid,
    pub z: f32,
    pub what: Parts,
    /// Сгладить кромку там, где перенесённая земля встречается с прежней.
    pub seam: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Moved {
    pub refs: usize,
    pub navs: usize,
    pub lands: usize,
    pub cells: usize,
    /// Земля других плагинов, на месте которой осталась ровная: удалить её нельзя.
    pub flat: usize,
}

impl Session {
    /// Объекты этих ячеек вместе с постоянными, которые в них стоят.
    fn placed_over(&self, world: Key, b: &Block, cells: &BTreeMap<Grid, Key>) -> Vec<Placed> {
        let mut v: Vec<Placed> = cells.values().flat_map(|c| self.placed_in(*c)).collect();
        if let Some(h) = self.home_cell(world) {
            v.extend(self.placed_in(h).into_iter().filter(|p| b.holds(p.spot.grid())));
        }
        v.retain(|p| !p.deleted());
        v
    }
    fn block_cells(&self, world: Key, b: &Block) -> Result<BTreeMap<Grid, Key>> {
        ensure!(self.sig_of(world) == Some(*b"WRLD"), t!("это не мир"));
        ensure!((b.size().0 as i64) * (b.size().1 as i64) <= 65_536, t!("прямоугольник больше 65 536 ячеек"));
        Ok(b.grids().filter_map(|g| Some((g, self.grid_cell(world, g)?))).collect())
    }
    /// Перенести прямоугольник ячеек. Что уже стоит на новом месте, остаётся; земля там заменяется.
    pub fn shift_cells(&mut self, s: &Shift) -> Result<Moved> {
        ensure!(s.by != (0, 0) || s.z != 0.0, t!("сдвиг нулевой"));
        ensure!(s.z.is_finite() && s.z.abs() <= 100_000.0, t!("сдвиг по высоте слишком большой"));
        let far = s.from.moved(s.by);
        ensure!([far.lo, far.hi].iter().all(|g| g.0.abs() < 0x4000 && g.1.abs() < 0x4000), t!("объект слишком далеко от начала координат"));
        ensure!(!s.what.land || self.lender(s.world, 0) == s.world, t!("этот мир берёт землю у родителя: правьте её там"));
        let cells = self.block_cells(s.world, &s.from)?;
        ensure!(!cells.is_empty(), t!("в этом прямоугольнике нет ни одной ячейки"));
        // Земля хранит высоту шагами по 8: предметы едут ровно на столько же.
        let z = if s.what.land { (s.z / 8.0).round() * 8.0 } else { s.z };
        let what = tf!("Перенести ячейки ({})", cells.len());
        self.txn(what, None, |me| me.nav_batch(|me| me.shift_in(s, z, &cells)))
    }
    fn shift_in(&mut self, s: &Shift, z: f32, cells: &BTreeMap<Grid, Key>) -> Result<Moved> {
        let mut done = Moved { cells: cells.len(), ..Default::default() };
        let by = [s.by.0 as f32 * CELL, s.by.1 as f32 * CELL, z];
        let there = |g: Grid| (g.0 + s.by.0, g.1 + s.by.1);
        // Сначала всё читается: прямоугольники могут накладываться.
        let refs = if s.what.refs { self.placed_over(s.world, &s.from, cells) } else { vec![] };
        let navs: Vec<(Grid, Key, Draft)> = if s.what.navs { cells.iter().flat_map(|(g, c)| self.navs_in(*c).into_iter().map(move |k| (*g, k))).filter_map(|(g, k)| Some((g, k, self.draft(k).ok()?))).collect() } else { vec![] };
        let lands: Vec<(Grid, Key, Soil, u8)> = if s.what.land { cells.iter().filter_map(|(g, c)| { let k = self.land_of(*c)?; Some((*g, k, self.soil(k)?, self.hidden_quads(*c))) }).collect() } else { vec![] };
        let mut props: Vec<(Grid, Vec<Sub>)> = vec![];
        if s.what.cell {
            for (g, c) in cells { props.push((*g, self.cell_props(*c)?)); }
        }
        let going: FxHashSet<Key> = refs.iter().map(|p| p.key).collect();

        for (g, p) in &props {
            let to = self.cell_there(s.world, there(*g))?;
            self.put_props(to, p, z)?;
        }
        let with_land: FxHashSet<Grid> = lands.iter().map(|l| l.0).collect();
        for (g, k, _, _) in &lands {
            // Там, куда ничего не приедет, земля исчезает.
            if !with_land.contains(&(g.0 - s.by.0, g.1 - s.by.1)) {
                done.flat += self.drop_land(s.world, *k)? as usize;
            }
        }
        for (g, _, soil, hide) in &lands {
            let to = self.cell_there(s.world, there(*g))?;
            let mut soil = soil.clone();
            soil.heights.iter_mut().for_each(|h| *h += z);
            let k = match self.land_of(to) { Some(k) => k, None => self.blank_land(to)? };
            self.write_soil(k, &soil)?;
            self.set_hidden(to, *hide)?;
            done.lands += 1;
        }
        if s.seam && !lands.is_empty() {
            let now: FxHashSet<Grid> = lands.iter().map(|l| there(l.0)).collect();
            self.soften_seam(s.world, &now)?;
        }

        self.shift_doors(&refs, by)?;
        for p in &refs {
            let spot = Spot { pos: std::array::from_fn(|i| p.spot.pos[i] + by[i]), ..p.spot };
            // Масштаб чужого объекта бывает любым: его не трогаем.
            self.put_spot(p.key, &Spot { scale: p.spot.scale.clamp(0.01, 10.0), ..spot })?;
            if !p.persistent() {
                let to = self.cell_there(s.world, spot.grid())?;
                self.set_parent(p.key, Some((to, TEMPORARY)));
            }
            done.refs += 1;
        }

        self.shift_navs(s, &navs, by, &going, there)?;
        done.navs = navs.len();
        let left: Vec<Key> = cells.values().copied().collect();
        if s.what.cell {
            let me = self.active.idx;
            for c in left.iter().copied().filter(|c| key_plugin(*c) == me) {
                // Своя ячейка, откуда всё уехало, больше ничем не отличается от пустой.
                let g = self.cell_at(c).and_then(|x| x.0).unwrap_or_default();
                if props.iter().any(|p| there(p.0) == g) || !self.own_children(c).is_empty() { continue }
                let r = self.ensure_active(c)?;
                let name = r.subs()?.into_iter().find(|x| x.sig == *b"EDID");
                self.put(c, Some(r.with_subs(&crate::place::blank_cell(g))));
                // Имя едет вместе с ячейкой, если на новом месте своего нет.
                let to = self.cell_there(s.world, there(g))?;
                let r = self.ensure_active(to)?;
                let mut subs = r.subs()?;
                if let (Some(n), false) = (name, subs.iter().any(|x| x.sig == *b"EDID")) {
                    subs.insert(0, n);
                    self.put(to, Some(r.with_subs(&subs)));
                }
            }
        }
        self.tidy(&left)?;
        Ok(done)
    }
    fn cell_there(&mut self, world: Key, g: Grid) -> Result<Key> {
        let c = match self.grid_cell(world, g) { Some(c) => c, None => self.new_cell(world, Some(g))? };
        self.ensure_active(c)?;
        Ok(c)
    }
    /// Свойства ячейки, которые едут вместе с ней, — в нумерации активного плагина.
    fn cell_props(&mut self, c: Key) -> Result<Vec<Sub>> {
        let p = self.versions(c).last().copied().context(t!("запись не найдена"))?;
        let r = if p == self.active.idx { (*self.active.records[&c]).clone() } else { self.import(c, p)? };
        Ok(r.subs()?.into_iter().filter(|x| !matches!(&x.sig, b"XCLC" | b"TVDT" | b"MHDT")).collect())
    }
    fn put_props(&mut self, to: Key, props: &[Sub], z: f32) -> Result<()> {
        let r = self.ensure_active(to)?;
        let old = r.subs()?;
        let edid = old.iter().find(|x| x.sig == *b"EDID").cloned();
        let mut subs: Vec<Sub> = vec![];
        for x in props {
            let mut x = x.clone();
            if x.sig == *b"EDID" { continue }
            if x.sig == *b"XCLW" && x.data.len() >= 4 {
                let h = f32::from_le_bytes(x.data[..4].try_into().unwrap());
                // Огромные числа означают «как у мира» и «воды нет».
                if h.is_finite() && h.abs() < 1e8 { x.data = (h + z).to_le_bytes().to_vec() }
            }
            subs.push(x);
        }
        let grid = old.iter().find(|x| x.sig == *b"XCLC").context(t!("у ячейки нет места в мире"))?.data.clone();
        put_sub(&mut subs, b"XCLC", grid, &[b"FULL", b"DATA"]);
        // Имя редактора у записи своё: двух одинаковых быть не может.
        if let Some(e) = edid { subs.insert(0, e) }
        self.put(to, Some(r.with_subs(&subs)));
        Ok(())
    }
    /// Своя земля удаляется, чужая становится ровной: удалённая запись земли роняет игру. `true` — чужая.
    fn drop_land(&mut self, world: Key, k: Key) -> Result<bool> {
        if key_plugin(k) == self.active.idx {
            self.put(k, None);
            self.set_parent(k, None);
            return Ok(false);
        }
        let h = (self.bare_height(world) / 8.0).round() * 8.0;
        self.write_soil(k, &Soil { heights: vec![h; SIDE * SIDE], normals: vec![[0, 0, 127]; SIDE * SIDE], colors: None, quads: Default::default() })?;
        Ok(true)
    }
    /// Кромка между перенесённой и прежней землёй: перенесённая плавно подходит к соседу.
    fn soften_seam(&mut self, world: Key, now: &FxHashSet<Grid>) -> Result<()> {
        let mut near: Vec<Grid> = now.iter().flat_map(|g| (-1..=1).flat_map(move |y| (-1..=1).map(move |x| (g.0 + x, g.1 + y)))).collect();
        near.sort_unstable();
        near.dedup();
        let mut g = self.open_ground(world, &near);
        let wide = SIDE as i32 - 1;
        // На общей точке у каждой ячейки записана своя высота: верной считается прежняя.
        let mut edge: FxHashMap<Dot, f32> = FxHashMap::default();
        for c in near.iter().filter(|c| !now.contains(c)) {
            let Some(old) = g.tiles.get(c) else { continue };
            for i in 0..SIDE * SIDE {
                let (x, y) = ((i % SIDE) as i32, (i / SIDE) as i32);
                if x != 0 && y != 0 && x != wide && y != wide { continue }
                let d = (c.0 * wide + x, c.1 * wide + y);
                if crate::ground::homes(d).iter().any(|(c, _)| now.contains(c) && g.tiles.contains_key(c)) { edge.insert(d, old.soil.heights[i]); }
            }
        }
        if edge.is_empty() { return Ok(()) }
        g.lean(now, &edge);
        self.write_ground(&g)
    }
    /// Двери за пределами прямоугольника помнят, где появляется вошедший: это место едет вместе с парной дверью.
    fn shift_doors(&mut self, refs: &[Placed], by: [f32; 3]) -> Result<()> {
        for p in refs {
            let Some((far, _)) = p.door else { continue };
            let Some((back, at)) = self.placed(far).and_then(|q| q.door) else { continue };
            // Пара, которая едет сама, поправит место у этой двери, когда очередь дойдёт до неё.
            if back != p.key { continue }
            self.ensure_active(far)?;
            let to = Spot { pos: std::array::from_fn(|i| at.pos[i] + by[i]), ..at };
            self.apply_ops(far, &crate::place::spot_ops("TeleportDestination.PositionRotation", &to))?;
        }
        Ok(())
    }
    fn shift_navs(&mut self, s: &Shift, navs: &[(Grid, Key, Draft)], by: [f32; 3], going: &FxHashSet<Key>, there: impl Fn(Grid) -> Grid) -> Result<()> {
        let me = self.active.idx;
        // Чужой навмеш остаётся спрятанным на месте, а на новом появляется свой.
        let mut new: FxHashMap<Key, Key> = FxHashMap::default();
        for (g, k, _) in navs {
            let to = self.cell_there(s.world, there(*g))?;
            if key_plugin(*k) == me {
                self.set_parent(*k, Some((to, TEMPORARY)));
                new.insert(*k, *k);
            } else {
                new.insert(*k, self.blank_navm(to)?);
            }
        }
        let ready: Vec<(Key, Key, Draft)> = navs.iter().map(|(_, k, d)| {
            let mut d = d.clone();
            d.verts.iter_mut().for_each(|v| (0..3).for_each(|i| v[i] += by[i]));
            for f in &mut d.faces {
                for o in &mut f.out {
                    if let Some(x) = o.filter(|x| !x.own) { *o = x.mesh.and_then(|m| new.get(&m)).map(|m| Out { mesh: Some(*m), ..x }) }
                }
                f.doors.retain(|x| x.door.is_some_and(|d| going.contains(&d)));
                if f.doors.is_empty() { f.flags &= !flag::DOOR }
            }
            (*k, new[k], d)
        }).collect();
        for (k, _, _) in ready.iter().filter(|x| x.0 != x.1) {
            let was = std::mem::replace(&mut self.rules.bury, true);
            let r = self.drop_nav(*k);
            self.rules.bury = was;
            r?;
        }
        for (k, nk, d) in ready {
            let home = self.parent(nk).map(|p| self.blank_nav(p.0)).context(t!("у навмеша нет ячейки"))?;
            let d = d.at_home(home.home());
            if k == nk { self.store_nav(k, &d)? } else { self.write_new_nav(nk, &d)? }
        }
        Ok(())
    }
    /// Удалить содержимое прямоугольника ячеек. Чужое исчезает по тем же правилам, что и при удалении по одному.
    pub fn clear_cells(&mut self, world: Key, b: &Block, what: Parts) -> Result<(Moved, Erased)> {
        let cells = self.block_cells(world, b)?;
        ensure!(!cells.is_empty(), t!("в этом прямоугольнике нет ни одной ячейки"));
        ensure!(!what.land || self.lender(world, 0) == world, t!("этот мир берёт землю у родителя: правьте её там"));
        self.txn(tf!("Очистить ячейки ({})", cells.len()), None, |s| s.nav_batch(|s| {
            let (mut done, mut gone) = (Moved { cells: cells.len(), ..Default::default() }, Erased { gone: 0, off: 0 });
            if what.navs {
                for k in cells.values().flat_map(|c| s.navs_in(*c)).collect::<Vec<_>>() {
                    s.drop_nav(k)?;
                    done.navs += 1;
                }
            }
            if what.refs {
                let keys: Vec<Key> = s.placed_over(world, b, &cells).into_iter().map(|p| p.key).collect();
                done.refs = keys.len();
                gone = s.erase_in(&keys)?;
            }
            if what.land {
                for k in cells.values().filter_map(|c| s.land_of(*c)).collect::<Vec<_>>() {
                    done.flat += s.drop_land(world, k)? as usize;
                    done.lands += 1;
                }
            }
            let own: Vec<Key> = cells.values().copied().filter(|c| key_plugin(*c) == s.active.idx).collect();
            if what.cell {
                for c in own.iter().filter(|c| s.own_children(**c).is_empty()).copied().collect::<Vec<_>>() {
                    s.put(c, None);
                    s.set_parent(c, None);
                }
            }
            s.tidy(&cells.values().copied().filter(|c| s.active.records.contains_key(c)).collect::<Vec<_>>())?;
            Ok((done, gone))
        }))
    }
}
