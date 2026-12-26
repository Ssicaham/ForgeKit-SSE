//! Навмеш многих ячеек одной командой: записать построенное, связать, проверить, удалить, убрать острова и укрытия.
//! В CK это «Auto Generate WorldSpace», «Finalize …», «Check Worldspace Cells for Finalize», «Remove …», «Clear …».
use crate::nav::{seams, Draft};
use crate::navmap::Joined;
use crate::reports::{Line, Report, Scope};
use crate::session::{Key, Session};
use anyhow::{ensure, Result};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

/// Пометка «построен автоматически» в заголовке навмеша.
pub const AUTO: u32 = 1 << 26;

/// Что в ячейке ещё не связано.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Loose {
    /// Сторон, которые совпали с соседскими, но переход между ними не записан.
    pub seams: usize,
    /// Переходов, на которые та сторона не отвечает.
    pub dead: usize,
    /// Дверей с переходом без треугольника.
    pub doors: usize,
}
impl Loose {
    pub fn any(&self) -> bool {
        self.seams + self.dead + self.doors > 0
    }
}

impl Session {
    pub fn nav_auto(&self, k: Key) -> bool {
        let mut on = false;
        self.peek(k, &mut |_, _| false).inspect(|x| on = x.1.flags & AUTO != 0);
        on
    }
    /// Навмеши этих ячеек; `auto` — только построенные автоматически.
    pub fn navs_over(&self, cells: &[Key], auto: bool) -> Vec<Key> {
        let mut v: Vec<Key> = cells.par_iter().flat_map_iter(|c| self.navs_in(*c)).filter(|k| !auto || self.nav_auto(*k)).collect();
        v.par_sort_unstable();
        v.dedup();
        v
    }
    /// Пометить навмеши построенными автоматически или снять пометку: по ней перестройка мира отличает их от сделанных
    /// вручную.
    pub fn mark_auto(&mut self, cells: &[Key], on: bool) -> Result<usize> {
        let keys: Vec<Key> = self.navs_over(cells, false).into_iter().filter(|k| self.nav_auto(*k) != on).collect();
        if keys.is_empty() { return Ok(0) }
        self.txn(tf!("Навмеш: пометка «построен автоматически» ({})", keys.len()), None, |s| {
            keys.iter().try_for_each(|k| s.set_auto(*k, on))?;
            Ok(keys.len())
        })
    }
    fn set_auto(&mut self, k: Key, on: bool) -> Result<()> {
        let mut r = (*self.grab(k)?).clone();
        r.h.flags = if on { r.h.flags | AUTO } else { r.h.flags & !AUTO };
        self.put(k, Some(r));
        Ok(())
    }
    /// Ячейки, которые построение мира вправе заменить: пустые и, по желанию, построенные автоматически или все.
    pub fn to_grow(&self, cells: &[Key], auto: bool, all: bool) -> Vec<Key> {
        cells.par_iter().copied().filter(|c| { let v = self.navs_in(*c); all || v.is_empty() || auto && v.iter().all(|k| self.nav_auto(*k)) }).collect()
    }
    /// Записать построенные навмеши и связать их с соседями одной отменой.
    pub fn lay_navs(&mut self, new: &[(Key, Draft)], tick: &mut dyn FnMut(usize) -> bool) -> Result<Joined> {
        ensure!(!new.is_empty(), t!("записывать нечего: ни одного навмеша не построено"));
        self.txn(tf!("Навмеш: построить ({})", new.len()), None, |s| s.nav_batch(|s| {
            for (i, (c, d)) in new.iter().enumerate() {
                if i % 64 == 0 && !tick(i) { anyhow::bail!(t!("Остановлено")) }
                let k = s.renew_nav(*c, d)?;
                s.set_auto(k, true)?;
            }
            s.join_wide(&new.iter().map(|x| x.0).collect::<Vec<_>>(), tick)
        }))
    }
    /// «Finalize»: связать навмеши этих ячеек с соседями и дверями. Без `force` — только там, где что-то не связано.
    pub fn finalize(&mut self, cells: &[Key], force: bool, tick: &mut dyn FnMut(usize) -> bool) -> Result<(usize, Joined)> {
        let need: Vec<Key> = if force { cells.par_iter().copied().filter(|c| !self.navs_in(*c).is_empty()).collect() } else { cells.par_iter().copied().filter(|c| self.loose(*c).any()).collect() };
        if need.is_empty() { return Ok((0, Joined::default())) }
        let n = need.len();
        self.txn(tf!("Навмеш: связать ({n})"), None, |s| s.nav_batch(|s| Ok((n, s.join_wide(&need, tick)?))))
    }
    /// Что в ячейке не связано. Соседи только читаются.
    pub fn loose(&self, cell: Key) -> Loose {
        let mut l = Loose::default();
        let own: Vec<(Key, Draft)> = self.navs_in(cell).into_iter().filter_map(|k| Some((k, self.draft(k).ok()?))).collect();
        let near: Vec<(Key, Draft)> = if own.is_empty() { vec![] } else { self.navs_around(cell).into_iter().filter_map(|k| Some((k, self.draft(k).ok()?))).collect() };
        let find = |k: Key| own.iter().chain(&near).find(|x| x.0 == k).map(|x| &x.1);
        for (i, (k, d)) in own.iter().enumerate() {
            for (_, o) in own[i + 1..].iter().chain(&near) { l.seams += seams(d, o).len() }
            for (t, f) in d.faces.iter().enumerate() {
                for o in f.out.iter().flatten().filter(|o| !o.own) {
                    let back = |d: &Draft| d.faces.get(o.tri as usize).is_some_and(|f| f.out.iter().flatten().any(|b| b.mesh == Some(*k) && b.tri as usize == t));
                    l.dead += !o.mesh.is_some_and(|m| match find(m) { Some(d) => back(d), None => self.draft(m).is_ok_and(|d| back(&d)) }) as usize;
                }
            }
        }
        // Дверь связывается с навмешем, на котором появляется вошедший.
        if !own.is_empty() {
            let held: FxHashSet<Key> = own.iter().flat_map(|(_, d)| d.faces.iter().flat_map(|f| f.doors.iter().filter_map(|x| x.door))).collect();
            l.doors = self.doors_of(cell).into_iter().filter(|d| !held.contains(d)).filter(|d| self.door_landing(*d).is_some_and(|(c, at)| c == cell && own.iter().any(|(_, d)| d.under(at).is_some()))).count();
        }
        l
    }
    /// Таблица несвязанного: «Check Worldspace Cells for Finalize».
    pub fn loose_report(&self, cells: &[Key]) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Сторон не связано"), t!("Переходов в никуда"), t!("Дверей без навмеша")]);
        r.lines = cells.par_iter().filter_map(|c| { let l = self.loose(*c); l.any().then(|| Line { key: Some(*c), cells: vec![self.describe_nested(*c), l.seams.to_string(), l.dead.to_string(), l.doors.to_string()] }) }).collect();
        r.lines.sort_by(|a, b| a.cells[0].cmp(&b.cells[0]));
        r
    }
    /// «Audit Navmesh Report»: по строке на навмеш.
    pub fn nav_audit(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Навмеш"), t!("Треугольников"), t!("Кусков"), t!("Соседей"), t!("Дверей"), t!("Укрытий"), t!("Ошибок"), t!("Автоматический")]);
        let keys: Vec<Key> = match scope {
            Scope::Mine => self.active.records.iter().filter(|(_, r)| r.h.sig == *b"NAVM").map(|x| *x.0).collect(),
            Scope::All => { let mut v: Vec<Key> = self.base.entries.iter().filter(|e| e.sig == *b"NAVM").map(|e| e.key).chain(self.active.records.iter().filter(|(_, r)| r.h.sig == *b"NAVM").map(|x| *x.0)).collect(); v.sort_unstable(); v.dedup(); v }
        };
        r.lines = keys.into_par_iter().filter(|k| !self.nav_buried(*k)).filter_map(|k| {
            let n = self.nav(k).ok()?;
            let d = Draft::of(&n, k);
            let place = self.parent(k).map_or(String::new(), |p| self.describe_nested(p.0));
            let bad = self.nav_flaws(k).into_iter().filter(|f| f.kind != crate::navcheck::Kind::Parts).count();
            Some(Line { key: self.parent(k).map(|p| p.0), cells: vec![place, self.form_id(k), n.tris.len().to_string(), d.parts().len().to_string(), n.neighbours().len().to_string(), n.doors.len().to_string(), n.cover.len().to_string(), bad.to_string(), if self.nav_auto(k) { t!("да").into() } else { String::new() }] })
        }).collect();
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    /// Удалить навмеши ячеек. Чужие прячутся под землю или помечаются — по тем же правилам, что и по одному.
    pub fn clear_navs(&mut self, cells: &[Key], auto: bool) -> Result<usize> {
        let keys = self.navs_over(cells, auto);
        if keys.is_empty() { return Ok(0) }
        self.txn(tf!("Навмеш: удалить ({})", keys.len()), None, |s| s.nav_batch(|s| {
            keys.iter().try_for_each(|k| s.drop_nav(*k))?;
            Ok(keys.len())
        }))
    }
    /// Убрать укрытия. Возвращает, у скольких навмешей они были.
    pub fn clear_covers(&mut self, cells: &[Key], auto: bool) -> Result<usize> {
        let keys: Vec<Key> = self.navs_over(cells, auto).into_iter().filter(|k| self.nav(*k).is_ok_and(|n| n.tris.iter().any(|t| t.cover != 0))).collect();
        self.mass(&keys, t!("убрать укрытия"), |_, d| {
            d.faces.iter_mut().for_each(|f| f.cover = 0);
            Ok(())
        })?;
        Ok(keys.len())
    }
    /// Убрать острова: куски, с которых не уйти ни в другой навмеш, ни в дверь. Самый большой кусок ячейки остаётся всегда.
    /// Возвращает, сколько навмешей изменилось и сколько кусков убрано.
    pub fn drop_islands(&mut self, cells: &[Key], auto: bool) -> Result<(usize, usize)> {
        // Отдельный кусок обычно лежит в своей записи, поэтому сравниваются куски всей ячейки, а не одного навмеша.
        let found: Vec<(Key, Vec<usize>, usize)> = cells.par_iter().flat_map_iter(|c| {
            let navs: Vec<(Key, Draft)> = self.navs_in(*c).into_iter().filter_map(|k| Some((k, self.draft(k).ok()?))).collect();
            let mut all: Vec<(f32, usize, Vec<usize>)> = navs.iter().enumerate().flat_map(|(i, (_, d))| d.parts().into_iter().map(move |p| (p.iter().map(|f| crate::grow::area(d, *f)).sum(), i, p))).collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0));
            let lone = |d: &Draft, p: &[usize]| !p.iter().any(|f| { let f = &d.faces[*f]; !f.doors.is_empty() || f.out.iter().flatten().any(|o| !o.own) });
            let mut out: Vec<(Key, Vec<usize>, usize)> = navs.iter().map(|n| (n.0, vec![], 0)).collect();
            for (_, i, p) in all.into_iter().skip(1) {
                if lone(&navs[i].1, &p) && (!auto || self.nav_auto(navs[i].0)) { out[i].1.extend(p); out[i].2 += 1; }
            }
            out.retain(|x| x.2 > 0);
            out
        }).collect();
        let keys: Vec<Key> = found.iter().map(|x| x.0).collect();
        let by: FxHashMap<Key, &Vec<usize>> = found.iter().map(|x| (x.0, &x.1)).collect();
        self.mass(&keys, t!("убрать острова"), |k, d| { d.remove_faces(by[&k]); Ok(()) })?;
        Ok((keys.len(), found.iter().map(|x| x.2).sum()))
    }
    fn mass(&mut self, keys: &[Key], what: &str, mut f: impl FnMut(Key, &mut Draft) -> Result<()>) -> Result<()> {
        if keys.is_empty() { return Ok(()) }
        self.txn(tf!("Навмеш: {what} ({})", keys.len()), None, |s| s.nav_batch(|s| {
            for &k in keys {
                let mut d = s.draft(k)?;
                f(k, &mut d)?;
                if d.faces.is_empty() { s.drop_nav(k)? } else { s.store_nav(k, &d)? }
            }
            Ok(())
        }))
    }
    /// «Move Selection To Separate NavMesh»: выбранные треугольники становятся отдельным навмешем той же ячейки. Стороны
    /// на разрезе остаются связанными переходами.
    pub fn part_nav(&mut self, k: Key, faces: &[usize]) -> Result<Key> {
        let d = self.draft(k)?;
        let set: FxHashSet<usize> = faces.iter().copied().filter(|f| *f < d.faces.len()).collect();
        ensure!(!set.is_empty(), t!("выберите треугольники"));
        ensure!(set.len() < d.faces.len(), t!("выбран весь навмеш: отделять нечего"));
        let (cell, _) = self.parent(k).ok_or_else(|| anyhow::anyhow!(t!("у навмеша нет ячейки")))?;
        self.txn(t!("Навмеш: отделить выбранное").into(), None, |s| s.nav_batch(|s| {
            let rest: Vec<usize> = (0..d.faces.len()).filter(|f| !set.contains(f)).collect();
            let mut cut: Vec<usize> = set.into_iter().collect();
            cut.sort_unstable();
            let new = s.split_by(k, &d, &[rest, cut])?[0];
            // Стороны разреза совпадают, и связывание само проведёт по ним переходы.
            s.join_in(&[cell])?;
            Ok(new)
        }))
    }
}
