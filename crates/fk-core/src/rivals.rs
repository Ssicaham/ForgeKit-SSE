//! Комнаты, из которых в игре появится одна: башня, крыльцо и зал на одном и том же месте дома. Какую построят, решает
//! игрок, поэтому ходить должно быть можно по каждой. Навмеш игры так и сделан: он накрывает их все разом.
//! То же со стенами: глухая и с проёмом стоят на одном месте, и для прохода нужна та, что с проёмом.
use rustc_hash::{FxHashMap, FxHashSet};

type V3 = [f32; 3];
/// Предмет, который может появиться или исчезнуть, либо стоит на одном месте с таким: вместе с кем он включается, где
/// стоит и его поверхности в мире.
pub struct Body<'a> {
    pub parent: Option<u64>,
    pub spot: V3,
    pub verts: &'a [V3],
    pub tris: &'a [[u32; 3]],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Стоит всегда.
    Stay,
    /// Повтор, лишний вариант или вещь внутри комнаты, которой может и не быть: проходу не мешает.
    Drop,
    /// Есть только в этом варианте.
    Only(u8),
}

/// Сторона клетки, по которой сравниваются полы; сколько клеток пола вдали от краёв должно быть у комнаты и какой она
/// высоты. Так отсеиваются ковры, балки и стены: у них тоже есть ровный верх.
const STEP: f32 = 32.0;
const ROOM: usize = 36;
const HIGH: f32 = 128.0;
type Floor = FxHashMap<(i32, i32), f32>;

fn floor(b: &Body) -> Floor {
    let mut out = Floor::default();
    for t in b.tris {
        let p = t.map(|i| b.verts[i as usize]);
        let (u, v): (V3, V3) = (std::array::from_fn(|k| p[1][k] - p[0][k]), std::array::from_fn(|k| p[2][k] - p[0][k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        if n[2].abs() < 0.8 * n.iter().map(|x| x * x).sum::<f32>().sqrt() { continue }
        let end = |k: usize, f: fn(f32, f32) -> f32| (p.iter().map(|q| q[k]).reduce(f).unwrap() / STEP).floor() as i32;
        if (0..2).any(|k| end(k, f32::max) - end(k, f32::min) > 4096) { continue }
        for y in end(1, f32::min)..=end(1, f32::max) {
            for x in end(0, f32::min)..=end(0, f32::max) {
                let at = [(x as f32 + 0.5) * STEP, (y as f32 + 0.5) * STEP, 0.0];
                // Пол — самая низкая из поверхностей: выше лежат крыша и чердак.
                if let Some(z) = crate::nav::height(p, at) { out.entry((x, y)).and_modify(|h| *h = h.min(z)).or_insert(z); }
            }
        }
    }
    out
}
/// Сколько клеток пола лежит вдали от краёв.
fn inner(f: &Floor) -> usize {
    f.iter().filter(|(c, h)| (-1..=1).all(|y| (-1..=1).all(|x| f.get(&(c.0 + x, c.1 + y)).is_some_and(|z| (z - **h).abs() < 16.0)))).count()
}
/// Есть ли у предмета пол, на котором можно развернуться, и стены вокруг.
fn room(b: &Body, f: &Floor) -> bool {
    let z = |g: fn(f32, f32) -> f32| b.verts.iter().map(|v| v[2]).reduce(g).unwrap_or(0.0);
    z(f32::max) - z(f32::min) >= HIGH && inner(f) >= ROOM
}
/// Ходят ли по предмету: есть ли на нём место хотя бы 96 на 96. Доски, балки и решётки только перегораживают.
pub fn holds(b: &Body) -> bool {
    inner(&floor(b)) > 0
}
fn bounds(b: &Body) -> [V3; 2] {
    b.verts.iter().fold([[f32::MAX; 3], [f32::MIN; 3]], |[a, b], v| [std::array::from_fn(|k| a[k].min(v[k])), std::array::from_fn(|k| b[k].max(v[k]))])
}
/// Длина стен в сечении на этой высоте: проём её укорачивает.
fn slice(b: &Body, z: f32) -> f32 {
    b.tris.iter().map(|t| {
        let p = t.map(|i| b.verts[i as usize]);
        let mut cut = (0..3).filter_map(|k| {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            ((a[2] < z) != (b[2] < z)).then(|| { let u = (z - a[2]) / (b[2] - a[2]); [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u] })
        });
        cut.next().zip(cut.next()).map_or(0.0, |(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
    }).sum()
}
/// Что делать с каждым из предметов.
pub fn fates(all: &[Body]) -> Vec<Fate> {
    let floors: Vec<Floor> = all.iter().map(floor).collect();
    let mut out = vec![Fate::Stay; all.len()];
    // Одна и та же деталь на одном месте, записанная по разу на каждый вариант дома, — это одна деталь.
    let mut seen: FxHashMap<(usize, [i32; 3]), Vec<usize>> = FxHashMap::default();
    for i in (0..all.len()).filter(|i| !all[*i].verts.is_empty()) {
        let v = seen.entry((all[i].verts.len(), all[i].verts[0].map(|x| (x / 4.0).round() as i32))).or_default();
        let same = |j: &usize| all[*j].tris == all[i].tris && all[*j].verts.iter().zip(all[i].verts).all(|(p, q)| (0..3).all(|k| (p[k] - q[k]).abs() < 1.0));
        if v.iter().any(same) { out[i] = Fate::Drop } else { v.push(i) }
    }
    // Не вместе: родители разные, и хотя бы у одного он есть — вторую скрипт может убрать и сам.
    let differ = |a: usize, b: usize| all[a].parent != all[b].parent;
    let mut rooms: Vec<usize> = (0..all.len()).filter(|i| out[*i] == Fate::Stay && room(&all[*i], &floors[*i])).collect();
    rooms.sort_by_key(|i| (std::cmp::Reverse(floors[*i].len()), *i));
    // Полы на одной высоте и на одном месте хотя бы на половину меньшего — двум таким комнатам вместе не стоять.
    let clash = |a: usize, b: usize| {
        let (a, b) = if floors[a].len() < floors[b].len() { (a, b) } else { (b, a) };
        differ(a, b) && floors[a].iter().filter(|(c, z)| floors[b].get(c).is_some_and(|h| (h - **z).abs() < 16.0)).count() * 2 >= floors[a].len()
    };
    let mut turn: Vec<(usize, u8)> = vec![];
    let mut fight: FxHashSet<usize> = FxHashSet::default();
    for &i in &rooms {
        let foes: Vec<(usize, u8)> = turn.iter().copied().filter(|x| clash(i, x.0)).collect();
        let n = (0..=u8::MAX).find(|n| foes.iter().all(|x| x.1 != *n)).unwrap_or(0);
        fight.extend(foes.iter().map(|x| x.0));
        if !foes.is_empty() { fight.insert(i); }
        turn.push((i, n));
    }
    turn.iter().filter(|x| fight.contains(&x.0)).for_each(|x| out[x.0] = Fate::Only(x.1));
    // Стены и прочее на одном месте и одного размера: остаётся та, что меньше перегораживает на уровне груди.
    let mut same: std::collections::BTreeMap<[i32; 3], Vec<(usize, [V3; 2])>> = Default::default();
    for i in (0..all.len()).filter(|i| out[*i] == Fate::Stay && !rooms.contains(i) && !all[*i].verts.is_empty()) { same.entry(all[i].spot.map(|x| (x / 4.0).round() as i32)).or_default().push((i, bounds(&all[i]))) }
    for mut left in same.into_values() {
        while let Some((a, p)) = left.pop() {
            let mut group = vec![(a, p)];
            left.retain(|(b, q)| {
                let size = (0..3).all(|k| { let w = (p[1][k] - p[0][k]).max(q[1][k] - q[0][k]); w - (p[1][k].min(q[1][k]) - p[0][k].max(q[0][k])) < (w * 0.2).max(24.0) });
                let foe = size && differ(a, *b);
                if foe { group.push((*b, *q)) }
                !foe
            });
            if group.len() < 2 { continue }
            let chest = group.iter().map(|x| x.1[0][2]).fold(f32::MIN, f32::max) + 60.0;
            group.sort_by(|a, b| slice(&all[a.0], chest).total_cmp(&slice(&all[b.0], chest)).then(a.0.cmp(&b.0)));
            group[1..].iter().for_each(|x| out[x.0] = Fate::Drop);
        }
    }
    if fight.is_empty() {
        return out;
    }
    for i in 0..all.len() {
        if out[i] != Fate::Stay || rooms.contains(&i) || all[i].verts.is_empty() || all[i].parent.is_none() { continue }
        let end = |k: usize, f: fn(f32, f32) -> f32| all[i].verts.iter().map(|q| q[k]).reduce(f).unwrap();
        let c = [0, 1].map(|k| ((end(k, f32::min) + end(k, f32::max)) / 2.0 / STEP).floor() as i32);
        let low = end(2, f32::min);
        if fight.iter().any(|r| floors[*r].get(&(c[0], c[1])).is_some_and(|z| low > z - 32.0 && low < z + 256.0)) { out[i] = Fate::Drop }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Пол и одна стена высотой 200.
    fn slab(x: [f32; 2], y: [f32; 2], z: f32) -> (Vec<V3>, Vec<[u32; 3]>) {
        (vec![[x[0], y[0], z], [x[1], y[0], z], [x[1], y[1], z], [x[0], y[1], z], [x[0], y[0], z + 200.0], [x[1], y[0], z + 200.0]], vec![[0, 1, 2], [0, 2, 3], [0, 1, 5], [0, 5, 4]])
    }
    #[test]
    fn rooms_on_one_place_take_turns() {
        let (porch, hall, tower) = (slab([0.0, 600.0], [0.0, 1000.0], 0.0), slab([0.0, 500.0], [-100.0, 1100.0], 0.0), slab([0.0, 400.0], [300.0, 700.0], 0.0));
        // Другая сторона дома, второй этаж, мебель в крыле и мебель снаружи.
        let (east, up, sack, far) = (slab([-600.0, -10.0], [0.0, 1000.0], 0.0), slab([0.0, 600.0], [0.0, 1000.0], 260.0), slab([100.0, 150.0], [400.0, 450.0], 40.0), slab([-300.0, -250.0], [400.0, 450.0], 40.0));
        let all = [(&porch, 1), (&hall, 2), (&tower, 3), (&east, 4), (&up, 5), (&sack, 6), (&far, 7)];
        let b: Vec<Body> = all.iter().map(|(m, p)| Body { parent: Some(*p), spot: [*p as f32 * 100.0, 0.0, 0.0], verts: &m.0, tris: &m.1 }).collect();
        let f = fates(&b);
        let turns: FxHashSet<u8> = f[..3].iter().map(|f| if let Fate::Only(n) = f { *n } else { panic!("{f:?}") }).collect();
        assert_eq!(turns, [0, 1, 2].into_iter().collect());
        assert_eq!(f[3..], [Fate::Stay, Fate::Stay, Fate::Drop, Fate::Stay]);
        // Ковёр во весь пол и длинная стена — не комнаты.
        let (mut rug, beam) = (slab([0.0, 600.0], [0.0, 1000.0], 2.0), slab([0.0, 50.0], [0.0, 1600.0], 0.0));
        rug.1.truncate(2);
        rug.0.truncate(4);
        let parts = [(&porch, 1), (&rug, 2), (&beam, 3)].map(|(m, p)| Body { parent: Some(p), spot: [0.0; 3], verts: &m.0, tris: &m.1 });
        assert_eq!(fates(&parts), [Fate::Stay; 3]);
        assert_eq!([&porch, &rug, &beam].map(|m| holds(&Body { parent: Some(1), spot: [0.0; 3], verts: &m.0, tris: &m.1 })), [true, true, false]);
        // Один родитель — одна комната из двух частей.
        let same: Vec<Body> = all.iter().map(|(m, _)| Body { parent: Some(1), spot: [0.0; 3], verts: &m.0, tris: &m.1 }).collect();
        assert!(fates(&same).iter().all(|f| *f == Fate::Stay));
        // Повтор той же детали под другим родителем.
        let twice = [(&porch, 1), (&porch, 2)].map(|(m, p)| Body { parent: Some(p), spot: [0.0; 3], verts: &m.0, tris: &m.1 });
        assert_eq!(fates(&twice), [Fate::Stay, Fate::Drop]);
    }
    /// Стены вдоль X: от `x[0]` до `x[1]`, высотой 200; каждая — отдельным отрезком.
    fn walls(v: &[[f32; 2]]) -> (Vec<V3>, Vec<[u32; 3]>) {
        let (mut p, mut t) = (vec![], vec![]);
        for x in v { let n = p.len() as u32; for y in [0.0, 10.0] { p.extend([[x[0], y, 0.0], [x[1], y, 0.0], [x[1], y, 200.0], [x[0], y, 200.0]]) } for n in [n, n + 4] { t.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]) } }
        (p, t)
    }
    #[test]
    fn of_two_walls_in_one_place_the_open_one_stays() {
        let (whole, open) = (walls(&[[-100.0, 100.0]]), walls(&[[-100.0, -40.0], [40.0, 100.0]]));
        let body = |m: &'static (Vec<V3>, Vec<[u32; 3]>), parent, x: f32| Body { parent, spot: [x, 0.0, 0.0], verts: &m.0, tris: &m.1 };
        let (whole, open): (&'static _, &'static _) = (Box::leak(Box::new(whole)), Box::leak(Box::new(open)));
        assert_eq!(fates(&[body(whole, Some(1), 0.0), body(open, Some(2), 0.0)]), [Fate::Drop, Fate::Stay]);
        // Глухая стоит всегда, а та, что с проёмом, появится.
        assert_eq!(fates(&[body(open, Some(2), 0.0), body(whole, None, 0.0)]), [Fate::Stay, Fate::Drop]);
        // Общий родитель, обе без родителя, другое место — это не варианты.
        assert_eq!(fates(&[body(whole, Some(1), 0.0), body(open, Some(1), 0.0)]), [Fate::Stay; 2]);
        assert_eq!(fates(&[body(whole, None, 0.0), body(open, None, 0.0)]), [Fate::Stay; 2]);
        assert_eq!(fates(&[body(whole, Some(1), 0.0), body(open, Some(2), 50.0)]), [Fate::Stay; 2]);
    }
}
