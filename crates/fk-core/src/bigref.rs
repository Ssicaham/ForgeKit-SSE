//! Крупные объекты мира (`RNAM`): Skyrim SE показывает их целиком дальше обычных ячеек. Обычный CK такого меню не имеет,
//! список делает ключ запуска `-LargeRef`, и только у плагинов-мастеров.
//!
//! Устройство записи: ячейка, число, ссылки и ячейка каждой; на ячейку у плагина один список любой длины. Правило отбора
//! сверено с файлами игры: радиус объекта больше 512 (`docs/CK-0.10.md`).
use crate::plugin::Sub;
use crate::session::{Key, Session};
use crate::world::{Placed, CELL};
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, HashMap};

type Grid = (i32, i32);
/// Ячейка → крупные объекты, которые в неё заходят, и ячейка, где стоит каждый.
pub type Large = BTreeMap<Grid, Vec<(Key, Grid)>>;
/// Объект крупный, если половина диагонали его границ с учётом масштаба больше этого.
pub const LEAST: f32 = 512.0;
/// Половина диагонали границ.
pub fn radius(b: &[[f32; 3]; 2]) -> f32 {
    (0..3).map(|i| (b[1][i] - b[0][i]).powi(2)).sum::<f32>().sqrt() / 2.0
}

/// Списки, записанные в мире.
pub fn read(d: &[u8]) -> Option<(Grid, Vec<(u32, Grid)>)> {
    let i = |o: usize| d.get(o..o + 2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32);
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let n = u(4)? as usize;
    if d.len() != 8 + n * 8 { return None }
    Some(((i(2)?, i(0)?), (0..n).map(|k| Some((u(8 + k * 8)?, (i(14 + k * 8)?, i(12 + k * 8)?)))).collect::<Option<_>>()?))
}

impl Session {
    /// Радиус базы, если такие объекты вообще бывают крупными. Маркеры и плоские модели CK тоже берёт.
    fn far_size(&self, base: Key) -> Option<f32> {
        let sig = self.sig_of(base)?;
        if !matches!(&sig, b"STAT" | b"MSTT") { return None }
        let (mut size, mut far) = (None, sig == *b"STAT");
        self.peek(base, &mut |s, d| {
            match &s {
                b"OBND" if d.len() >= 12 => size = Some([0, 6].map(|a| std::array::from_fn(|i| i16::from_le_bytes([d[a + i * 2], d[a + i * 2 + 1]]) as f32))),
                b"DATA" => far |= d.first().is_some_and(|f| f & 4 != 0),
                _ => {}
            }
            true
        })?;
        let b: [[f32; 3]; 2] = size?;
        // У эффектов границы бывают не посчитаны: во весь диапазон чисел.
        (far && b.iter().flatten().all(|x| x.abs() < 32_000.0)).then(|| radius(&b))
    }
    /// Крупные объекты активного плагина в этом мире.
    pub fn large_refs(&self, world: Key) -> Large {
        self.large_among(world, self.active.records.keys().copied().filter(|k| self.sig_of(*k) == Some(*b"REFR")).filter(|k| self.parent(*k).and_then(|c| self.world_of(c.0)) == Some(world)))
    }
    /// Какие из этих объектов крупные и в какие ячейки они заходят.
    pub fn large_among(&self, world: Key, keys: impl Iterator<Item = Key>) -> Large {
        let mut all = Large::new();
        let mut kinds: HashMap<Key, Option<f32>> = HashMap::new();
        let mut mine: Vec<Placed> = keys.filter_map(|k| self.placed(k)).collect();
        mine.sort_by_key(|p| p.key);
        for p in mine {
            // Отключённые и зависимые CK тоже заносит.
            if p.deleted() { continue }
            let Some(b) = p.base.and_then(|b| *kinds.entry(b).or_insert_with(|| self.far_size(b))) else { continue };
            // Размер невидимой преграды или плоскости записан у неё самой.
            let own = p.volume.as_ref().map_or(0.0, |v| v.half.iter().map(|x| x * x).sum::<f32>().sqrt());
            if b.max(own) * p.spot.scale <= LEAST { continue }
            // Собственный размер решает только, крупный ли объект: в соседние ячейки CK такие не заносит.
            let r = b * p.spot.scale;
            // Квадрат вокруг начала предмета, поворот и середина границ ни при чём. Ячейки, которых в мире нет, пропускаются.
            let (lo, hi) = ([0, 1].map(|i| p.spot.pos[i] - r), [0, 1].map(|i| p.spot.pos[i] + r));
            let g = |v: f32| (v / CELL).floor() as i32;
            for y in g(lo[1])..=g(hi[1]) { for x in g(lo[0])..=g(hi[0]) { if self.grid_cell(world, (x, y)).is_some() { all.entry((x, y)).or_default().push((p.key, p.spot.grid())) } } }
        }
        all
    }
    /// Записать списки в мир. Прежние списки активного плагина заменяются. Возвращает число объектов.
    pub fn set_large(&mut self, world: Key, all: &Large) -> Result<usize> {
        ensure!(self.sig_of(world) == Some(*b"WRLD"), t!("это не мир"));
        ensure!(self.active.header.h.flags & 1 != 0, t!("списки крупных объектов бывают только у плагинов-мастеров (ESM)"));
        let n = all.values().flatten().map(|x| x.0).collect::<std::collections::BTreeSet<_>>().len();
        self.txn(tf!("Крупные объекты ({n})"), None, |s| {
            let r = s.ensure_active(world)?;
            let mut subs: Vec<Sub> = r.subs()?.into_iter().filter(|x| x.sig != *b"RNAM").collect();
            let mut at = subs.iter().position(|x| x.sig == *b"EDID").map_or(0, |i| i + 1);
            for (g, v) in all {
                let mut d = vec![];
                for x in [g.1, g.0] { d.extend((x as i16).to_le_bytes()) }
                d.extend((v.len() as u32).to_le_bytes());
                for (k, c) in v {
                    d.extend(s.local(*k).context(t!("запись не найдена"))?.to_le_bytes());
                    for x in [c.1, c.0] { d.extend((x as i16).to_le_bytes()) }
                }
                subs.insert(at, Sub { sig: *b"RNAM", data: d });
                at += 1;
            }
            s.put(world, Some(r.with_subs(&subs)));
            Ok(n)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Site;
    use crate::session::{ActiveSpec, EOp, EVal};
    use crate::tree::Val;
    use crate::world::Spot;
    #[test]
    fn only_large_statics_of_a_master_are_listed() {
        let t = tempfile::tempdir().unwrap();
        let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "My.esm".into(), light: false, version: 1.7 }, "english").unwrap();
        let w = s.create_world("MyWorld").unwrap();
        let stat = |s: &mut Session, name: &str, half: i64| {
            let k = s.create(*b"STAT", name).unwrap();
            let mut v = vec![EOp::Set("Model".into(), EVal::Val(Val::Str("a.nif".into())))];
            for (p, x) in [("X1", -half), ("Y1", -half), ("Z1", 0), ("X2", half), ("Y2", half), ("Z2", half)] { v.push(EOp::Set(format!("Bounds.{p}"), EVal::Val(Val::Int(x)))) }
            s.edit(k, &v).unwrap();
            k
        };
        let (big, small) = (stat(&mut s, "Big", 400), stat(&mut s, "Small", 100));
        let at = |x: f32, y: f32, scale: f32| Spot { pos: [x, y, 0.0], scale, ..Default::default() };
        // Посреди ячейки, у границы с соседней и увеличенный маленький. Соседняя есть, остальных вокруг в мире нет.
        s.place(small, Site::World(w), at(4200.0, 2048.0, 1.0)).unwrap();
        let a = s.place(big, Site::World(w), at(2048.0, 2048.0, 1.0)).unwrap();
        let b = s.place(big, Site::World(w), at(4000.0, 2048.0, 1.0)).unwrap();
        s.place(small, Site::World(w), at(100.0, 2048.0, 1.0)).unwrap();
        let c = s.place(small, Site::World(w), at(-600.0, 2048.0, 5.0)).unwrap();
        let l = s.large_refs(w);
        let mut flat: Vec<(Grid, Key, Grid)> = l.iter().flat_map(|(g, v)| v.iter().map(move |x| (*g, x.0, x.1))).collect();
        flat.sort_unstable();
        let mut want = vec![((-1, 0), c, (-1, 0)), ((0, 0), c, (-1, 0)), ((0, 0), a, (0, 0)), ((0, 0), b, (0, 0)), ((1, 0), b, (0, 0))];
        want.sort_unstable();
        assert_eq!(flat, want);
        s.active.header.h.flags &= !1;
        assert!(s.set_large(w, &l).is_err(), "у обычного плагина таких списков нет");
        s.active.header.h.flags |= 1;
        assert_eq!(s.set_large(w, &l).unwrap(), 3);
        let mut back = vec![];
        s.peek(w, &mut |x, d| { if x == *b"RNAM" { back.push(read(d).unwrap()) } true });
        assert_eq!(back.len(), 3);
        assert_eq!(back.iter().find(|x| x.0 == (1, 0)).unwrap().1, [(s.local(b).unwrap(), (0, 0))]);
        // Второй раз списки заменяются, а не удваиваются.
        s.set_large(w, &l).unwrap();
        let mut n = 0;
        s.peek(w, &mut |x, _| { n += (x == *b"RNAM") as usize; true });
        assert_eq!(n, 3);
        // В копии мира у другого плагина чужих списков нет.
        s.save(&t.path().join("b"), false).unwrap();
        let mut o = Session::load(t.path(), &["My.esm".into()], ActiveSpec::New { name: "Patch.esp".into(), light: false, version: 1.7 }, "english").unwrap();
        let w = o.resolve("MyWorld").unwrap();
        o.edit(w, &[EOp::Set("EditorID".into(), EVal::Val(Val::Str("MyWorld2".into())))]).unwrap();
        assert!(o.active.records[&w].subs().unwrap().iter().all(|x| x.sig != *b"RNAM"));
    }
    #[test]
    fn a_list_is_as_long_as_it_needs() {
        let v: Vec<u8> = [vec![5, 0, 0xFF, 0xFF], 321u32.to_le_bytes().to_vec(), (0..321u32).flat_map(|i| [i.to_le_bytes().to_vec(), vec![5, 0, 0xFF, 0xFF]].concat()).collect()].concat();
        let (g, l) = read(&v).unwrap();
        assert_eq!((g, l.len(), l[320]), ((-1, 5), 321, (320, (-1, 5))));
        assert!(read(&v[..100]).is_none());
        assert_eq!(radius(&[[-300.0, -400.0, 0.0], [300.0, 400.0, 0.0]]), 500.0);
    }
}
