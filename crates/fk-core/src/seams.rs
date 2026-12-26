//! Проверки там, где одно должно точно прилегать к другому: порталы к стенам комнат и вода соседних ячеек друг к другу.
//! В CK это «Validate room/portal alignment» и «Validate water geometry». Что именно проверяет CK, неизвестно: здесь то,
//! из-за чего в игре пропадают комнаты и видны ступени воды.
use crate::land::{Lands, SIDE};
use crate::place::builtin::{PORTAL, ROOM};
use crate::place::matrix;
use crate::reports::{Line, Report, Scope};
use crate::session::{Key, Session};
use crate::world::{Placed, Spot};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

type V3 = [f32; 3];
type Grid = (i32, i32);
/// Столько единиц между порталом и стеной ещё не ошибка: у Bethesda каждый четвёртый неточный портал ближе этого.
const GAP: f32 = 16.0;

/// Точка в осях объекта.
fn local(at: &Spot, p: V3) -> V3 {
    let m = matrix(at.rot);
    std::array::from_fn(|j| (0..3).map(|i| m[i][j] * (p[i] - at.pos[i])).sum())
}
fn outer(at: &Spot, p: V3) -> V3 {
    let m = matrix(at.rot);
    std::array::from_fn(|i| at.pos[i] + (0..3).map(|j| m[i][j] * p[j]).sum::<f32>())
}
/// Расстояние от точки до стены комнаты: больше нуля — снаружи, меньше — внутри.
fn from_wall(room: &Placed, half: V3, p: V3) -> f32 {
    let q = local(&room.spot, p);
    let d: V3 = std::array::from_fn(|i| q[i].abs() - half[i]);
    let far = d.iter().map(|x| x.max(0.0).powi(2)).sum::<f32>().sqrt();
    if far > 0.0 { far } else { d.iter().copied().fold(f32::MIN, f32::max) }
}
impl Session {
    fn refs_in(&self, k: Key, sig: &[u8; 4]) -> Vec<Option<Key>> {
        let mut raw: Vec<u32> = vec![];
        let Some((p, _)) = self.peek(k, &mut |s, d| { if s == *sig { raw.extend(d.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()))) } true }) else { return vec![] };
        raw.into_iter().map(|f| if f == 0 { None } else { self.global(p, f) }).collect()
    }
    /// Комнаты и порталы: прилегает ли портал к стенам обеих комнат, существуют ли они и не входят ли комнаты друг в друга.
    pub fn room_faults(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Объект"), t!("Что не так"), t!("Величина")]);
        let mut cells: Vec<Key> = self.all_placed(scope).into_iter().filter(|p| matches!(p.base, Some(ROOM | PORTAL))).map(|p| p.cell).collect();
        cells.sort_unstable();
        cells.dedup();
        r.lines = cells.into_par_iter().flat_map_iter(|c| self.rooms_of(c, scope)).collect();
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    fn rooms_of(&self, cell: Key, scope: Scope) -> Vec<Line> {
        let all: Vec<Placed> = self.placed_in(cell).into_iter().filter(|p| !p.deleted() && !p.disabled()).collect();
        let half = |p: &Placed| p.volume.as_ref().map(|v| v.half.map(|x| x * p.spot.scale));
        let rooms: Vec<(&Placed, V3)> = all.iter().filter(|p| p.base == Some(ROOM)).filter_map(|p| Some((p, half(p)?))).collect();
        let place = self.describe_nested(cell);
        let mut out = vec![];
        let mut say = |p: &Placed, t: String, by: f32| if self.in_scope(p.key, scope) { out.push(Line { key: Some(p.key), cells: vec![place.clone(), if p.edid.is_empty() { self.form_id(p.key) } else { p.edid.clone() }, t, if by > 0.0 { format!("{by:.0}") } else { String::new() }] }) };
        for p in all.iter().filter(|p| p.base == Some(ROOM)) {
            match (half(p), p.bound) {
                (None, _) => say(p, t!("у комнаты нет размера").into(), 0.0),
                // Размер комнаты лежит в записи дважды: рисуют один, а игра пользуется другим.
                (Some(h), Some(b)) if (0..3).any(|i| (h[i] - b[i]).abs() > 1.0) => say(p, t!("размер комнаты записан дважды по-разному").into(), (0..3).map(|i| (h[i] - b[i]).abs()).fold(0.0, f32::max)),
                _ => {}
            }
        }
        for (i, a) in rooms.iter().enumerate() {
            for b in &rooms[i + 1..] {
                // Комнаты игры заходят одна в другую постоянно. Ошибка — когда одна целиком внутри другой.
                let (small, big) = if (0..3).map(|i| a.1[i]).product::<f32>() < (0..3).map(|i| b.1[i]).product() { (a, b) } else { (b, a) };
                let inside = (0..8).all(|c| from_wall(big.0, big.1, outer(&small.0.spot, std::array::from_fn(|i| if c >> i & 1 == 0 { -small.1[i] } else { small.1[i] }))) <= 1.0);
                if inside { say(small.0, tf!("комната целиком внутри комнаты {}", self.form_id(big.0.key)), 0.0) }
            }
        }
        let mut led: FxHashSet<Key> = FxHashSet::default();
        for p in all.iter().filter(|p| p.base == Some(PORTAL)) {
            // Пары «откуда — куда». Пустой конец — это улица или остальная ячейка.
            let ends = self.refs_in(p.key, b"XPOD");
            if ends.iter().flatten().next().is_none() { say(p, t!("портал не соединяет комнаты").into(), 0.0) }
            if ends.chunks_exact(2).any(|e| e[0].is_some() && e[0] == e[1]) { say(p, t!("портал ведёт в ту же комнату").into(), 0.0) }
            let Some(h) = half(p) else { say(p, t!("у портала нет размера").into(), 0.0); continue };
            // Портал — плоскость поперёк самой тонкой своей стороны.
            let thin = (0..3).min_by(|a, b| h[*a].total_cmp(&h[*b])).unwrap();
            let (u, v) = ((thin + 1) % 3, (thin + 2) % 3);
            let corners: Vec<V3> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|(x, y)| { let mut q = [0.0; 3]; q[u] = x * h[u]; q[v] = y * h[v]; outer(&p.spot, q) }).collect();
            for end in ends.into_iter().flatten().collect::<std::collections::BTreeSet<_>>() {
                led.insert(end);
                let Some((room, half)) = rooms.iter().find(|r| r.0.key == end) else { say(p, tf!("комнаты {} нет в ячейке", self.form_id(end)), 0.0); continue };
                let name = self.form_id(end);
                let off = corners.iter().map(|c| from_wall(room, *half, *c)).fold(f32::MIN, f32::max);
                let deep = -from_wall(room, *half, p.spot.pos);
                if off > GAP { say(p, tf!("портал выходит за стены комнаты {name}"), off) } else if deep > GAP { say(p, tf!("портал стоит внутри комнаты {name}, а не на её стене"), deep) }
            }
        }
        for (a, _) in &rooms {
            for l in self.refs_in(a.key, b"XLRM").into_iter().flatten() {
                led.insert(l);
                led.insert(a.key);
                if !rooms.iter().any(|r| r.0.key == l) { say(a, tf!("комнаты {} нет в ячейке", self.form_id(l)), 0.0) }
            }
        }
        if rooms.len() > 1 { for (a, _) in rooms.iter().filter(|r| !led.contains(&r.0.key)) { say(a, t!("в комнату не ведёт ни один портал").into(), 0.0) } }
        out
    }

    /// Какая вода в ячейке: своя или воды мира.
    pub fn water_kind(&self, world: Key, cell: Key) -> Option<Key> {
        let own = |k: Key, sig: &[u8; 4]| self.refs_in(k, sig).into_iter().flatten().next();
        own(cell, b"XCWT").or_else(|| own(self.lender(world, 3), b"NAM2"))
    }
    /// Вода: ступени и обрывы на границах ячеек, наклонённые и совпавшие плоскости воды.
    pub fn water_faults(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("Место"), t!("Объект"), t!("Что не так"), t!("Величина")]);
        for w in &self.map().worlds {
            let mut near: Vec<Grid> = match scope { Scope::All => w.grid.keys().copied().collect(), Scope::Mine => self.touched_cells(w.key).into_iter().map(|c| c.0).collect() };
            if near.is_empty() { continue }
            let name = self.row(w.key).map_or(String::new(), |r| r.edid.to_string());
            let mine: FxHashSet<Grid> = near.iter().copied().collect();
            near.extend(mine.iter().flat_map(|g| [(g.0 + 1, g.1), (g.0 - 1, g.1), (g.0, g.1 + 1), (g.0, g.1 - 1)]).filter(|g| !mine.contains(g)));
            near.sort_unstable();
            near.dedup();
            let wet = self.wet(w.key, &near);
            let mut ready = Lands::default();
            let mut land: FxHashMap<Grid, [[f32; SIDE]; 4]> = FxHashMap::default();
            for part in near.chunks(256) {
                for l in self.lands(w.key, part, &mut ready) {
                    let at = |i: usize, j: usize| l.heights[j * SIDE + i];
                    // Юг, север, запад, восток.
                    land.insert(l.grid, [std::array::from_fn(|i| at(i, 0)), std::array::from_fn(|i| at(i, SIDE - 1)), std::array::from_fn(|i| at(0, i)), std::array::from_fn(|i| at(SIDE - 1, i))]);
                }
            }
            for g in &near {
                for (o, side, back, word) in [((g.0, g.1 + 1), 1, 0, t!("северная")), ((g.0 + 1, g.1), 3, 2, t!("восточная"))] {
                    if !mine.contains(g) && !mine.contains(&o) { continue }
                    let (Some(la), Some(lb)) = (land.get(g), land.get(&o)) else { continue };
                    let low = la[side].iter().zip(&lb[back]).map(|(a, b)| a.min(*b)).fold(f32::MAX, f32::min);
                    let (a, b) = (wet.get(g).copied(), wet.get(&o).copied());
                    // Вода видна у границы, только если она выше земли.
                    let seen = |z: Option<f32>| z.is_some_and(|z| z > low + 1.0);
                    let key = self.grid_cell(w.key, *g);
                    let mut say = |t: String, by: f32| r.lines.push(Line { key, cells: vec![format!("{name} {},{}", g.0, g.1), tf!("{word} граница, сосед {},{}", o.0, o.1), t, if by > 0.0 { format!("{by:.0}") } else { String::new() }] });
                    match (a, b) {
                        (Some(x), Some(y)) if (x - y).abs() > 1.0 && (seen(a) || seen(b)) => say(t!("вода стоит ступенью").into(), (x - y).abs()),
                        (Some(x), None) | (None, Some(x)) if seen(Some(x)) => say(t!("вода обрывается: у соседней ячейки её нет").into(), x - low),
                        (Some(_), Some(_)) if seen(a) => {
                            let kind = |g: Grid| self.grid_cell(w.key, g).and_then(|c| self.water_kind(w.key, c));
                            if kind(*g) != kind(o) { say(t!("разная вода по обе стороны границы").into(), 0.0) }
                        }
                        _ => {}
                    }
                }
            }
        }
        // Плоскости воды, поставленные как предметы.
        let mut kinds: FxHashMap<Key, bool> = FxHashMap::default();
        let mut flat: FxHashMap<Key, Vec<Placed>> = FxHashMap::default();
        for p in self.all_placed(scope) {
            if p.deleted() || p.disabled() { continue }
            let Some(b) = p.base else { continue };
            if *kinds.entry(b).or_insert_with(|| self.sig_of(b) == Some(*b"ACTI") && self.look(b).water.is_some()) { flat.entry(p.cell).or_default().push(p) }
        }
        for v in flat.into_values() {
            for (i, p) in v.iter().enumerate() {
                let m = matrix(p.spot.rot);
                let mut say = |t: String, by: f32| r.lines.push(Line { key: Some(p.key), cells: vec![self.place_name(p), self.thing_name(p), t, if by > 0.0 { format!("{by:.0}") } else { String::new() }] });
                if m[2][2] < 0.9998 { say(t!("плоскость воды наклонена: игра считает её ровной").into(), m[2][2].clamp(-1.0, 1.0).acos().to_degrees()) }
                let size = |p: &Placed| { let b = p.base.map(|b| self.look(b).bounds).unwrap_or_default(); [0, 1].map(|i| (b[1][i] - b[0][i]).abs() / 2.0 * p.spot.scale) };
                let a = size(p);
                for o in &v[i + 1..] {
                    let b = size(o);
                    let dz = (p.spot.pos[2] - o.spot.pos[2]).abs();
                    if dz < 4.0 && (0..2).all(|i| (p.spot.pos[i] - o.spot.pos[i]).abs() < (a[i] + b[i]) * 0.9) { say(tf!("мерцает: на той же высоте лежит вода {}", self.form_id(o.key)), 0.0) }
                }
                if let Some(w) = self.world_of(p.cell) {
                    let g = p.spot.grid();
                    if let Some(z) = self.wet(w, &[g]).get(&g) { if (z - p.spot.pos[2]).abs() < 4.0 { say(t!("мерцает: на той же высоте вода ячейки").into(), 0.0) } }
                }
            }
        }
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::ActiveSpec;
    fn mine() -> (tempfile::TempDir, Session) {
        let t = tempfile::tempdir().unwrap();
        let s = Session::load(t.path(), &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
        (t, s)
    }
    fn raw(s: &mut Session, k: Key, sig: &[u8; 4], d: Vec<u8>) {
        s.txn("проба".into(), None, |s| {
            let r = s.ensure_active(k)?;
            let mut v = r.subs()?;
            crate::tops::put_sub(&mut v, sig, d, &[b"NAME", b"DATA", b"XCLC"]);
            s.put(k, Some(r.with_subs(&v)));
            Ok(())
        }).unwrap()
    }
    fn said(r: &Report) -> Vec<(String, String)> { r.lines.iter().map(|l| (l.cells[2].clone(), l.cells[3].clone())).collect() }
    #[test]
    fn distance_to_a_wall_has_a_sign() {
        let room = |r: f32| Placed { spot: Spot { rot: [0.0, 0.0, r], ..Default::default() }, ..Default::default() };
        let h = [100.0, 100.0, 100.0];
        assert!((from_wall(&room(0.0), h, [130.0, 0.0, 0.0]) - 30.0).abs() < 0.01 && (from_wall(&room(0.0), h, [90.0, 0.0, 0.0]) + 10.0).abs() < 0.01);
        // Повёрнутая на 45° достаёт углом: половина диагонали — 141.
        assert!(from_wall(&room(std::f32::consts::FRAC_PI_4), h, [130.0, 0.0, 0.0]) < 0.0 && from_wall(&room(std::f32::consts::FRAC_PI_4), h, [150.0, 0.0, 0.0]) > 5.0);
    }
    #[test]
    fn water_must_meet_at_the_border() {
        use crate::relief::{Lay, Relief};
        use crate::shift::Block;
        let (_t, mut s) = mine();
        let w = s.create_world("MyIsland").unwrap();
        let mut m = Relief::flat(Block::new((0, 0), (2, 0)), -500.0);
        // Вторая граница закрыта хребтом: там ступень не видна.
        for y in 0..m.tall { for x in 60..69 { m.h[y * m.wide + x] = 900.0 } }
        s.lay_relief(w, &m, None, Lay { create: true, lean: false, all: true }).unwrap();
        let level = |s: &mut Session, g: Grid, z: f64| { let c = s.grid_cell(w, g).unwrap(); raw(s, c, b"XCLW", (z as f32).to_le_bytes().to_vec()); raw(s, c, b"DATA", vec![2, 0]); };
        for (g, z) in [((0, 0), 0.0), ((1, 0), 0.0), ((2, 0), 0.0)] { level(&mut s, g, z) }
        let v = said(&s.water_faults(Scope::Mine));
        assert!(v.is_empty(), "{v:?}");
        level(&mut s, (0, 0), 100.0);
        level(&mut s, (2, 0), 300.0);
        let v = said(&s.water_faults(Scope::Mine));
        assert_eq!(v, [("вода стоит ступенью".to_string(), "100".to_string())]);
    }
}
