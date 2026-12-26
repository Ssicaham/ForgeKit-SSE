//! Проверка пути: дойдёт ли NPC по навмешам от одного места до другого и где он остановится.
use crate::nav::{flag, link, Nav};
use crate::session::{Key, Session};
use anyhow::{Context, Result};
use rustc_hash::FxHashMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::rc::Rc;

type V3 = [f32; 3];

/// Место на навмеше.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub nav: Key,
    pub tri: usize,
    pub at: V3,
}
/// Как NPC попадает из одного куска пути в следующий.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hop {
    JumpUp,
    JumpDown,
    /// Дверь с переходом.
    Door(Key),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// Точки пути; у каждого куска свои. Между кусками — прыжок или дверь.
    pub legs: Vec<Vec<V3>>,
    pub hops: Vec<Hop>,
    pub tris: Vec<(Key, usize)>,
    pub length: f32,
    /// Дошёл ли до конца. Если нет, путь ведёт к ближайшему месту, до которого можно дойти.
    pub whole: bool,
    /// Сколько осталось до цели.
    pub gap: f32,
    /// Сколько треугольников осмотрено: по нему видно размер доступного куска.
    pub seen: usize,
    /// Осмотренные треугольники: сколько уже пройдено и сколько по прямой осталось. Их сумма решает, что смотреть дальше.
    pub looked: Vec<(Key, usize, [f32; 2])>,
    /// Стороны, сквозь которые натянута нить пути.
    pub gates: Vec<(V3, V3)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Walker {
    /// Крупное существо: места с запретом для крупных ему закрыты.
    pub large: bool,
    /// Не лезет в воду.
    pub dry: bool,
    pub no_doors: bool,
    pub no_jumps: bool,
}

fn dist(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
fn mix(a: V3, b: V3, k: f32) -> V3 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}
fn center(c: [V3; 3]) -> V3 {
    std::array::from_fn(|i| (c[0][i] + c[1][i] + c[2][i]) / 3.0)
}
/// Ближайшая к `p` точка отрезка сверху.
fn onto(a: V3, b: V3, p: V3) -> V3 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0] * d[0] + d[1] * d[1];
    mix(a, b, if l < 1e-6 { 0.0 } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0) })
}

/// Через что прошли, чтобы попасть в треугольник.
#[derive(Clone, Copy)]
enum Way {
    Edge(V3, V3),
    Leap(Hop, V3),
}
type Spot = (Key, usize);
struct Node {
    cost: f32,
    from: Option<(Spot, Way)>,
    at: V3,
    done: bool,
}

impl Session {
    /// Треугольник под этой точкой среди навмешей ячейки.
    pub fn stop_at(&self, cell: Key, p: V3) -> Option<Stop> {
        self.navs_in(cell).into_iter().filter_map(|k| { let n = self.nav(k).ok()?; let t = n.find(p)?; Some(Stop { nav: k, tri: t, at: p }) }).min_by(|a, b| {
            let z = |s: &Stop| self.nav(s.nav).ok().and_then(|n| crate::nav::height(n.corners(s.tri)?, p)).map_or(f32::MAX, |z| (z - p[2]).abs());
            z(a).total_cmp(&z(b))
        })
    }

    /// Найти путь. Соседние навмеши и ячейки за дверями читаются по мере надобности.
    pub fn find_path(&self, a: Stop, b: Stop, w: Walker) -> Result<Path> {
        /// Больше не осматриваем: путь через весь мир проверять поячеечно.
        const MOST: usize = 250_000;
        let mut navs: FxHashMap<Key, Option<Rc<Nav>>> = FxHashMap::default();
        let mut open = |k: Key| navs.entry(k).or_insert_with(|| self.nav(k).ok().map(Rc::new)).clone();
        let goal: Spot = (b.nav, b.tri);
        open(a.nav).and_then(|n| n.corners(a.tri)).context(t!("начало пути не на навмеше"))?;
        open(b.nav).and_then(|n| n.corners(b.tri)).context(t!("конец пути не на навмеше"))?;
        // По другую сторону двери расстояние по прямой ничего не значит.
        let far = |k: Key, p: V3, s: &Session| if s.zone(k) == s.zone(b.nav) { dist(p, b.at) } else { 0.0 };
        let mut nodes: FxHashMap<Spot, Node> = FxHashMap::default();
        let mut todo: BinaryHeap<Reverse<(u64, Spot)>> = BinaryHeap::new();
        let rank = |c: f32| (c.max(0.0) * 16.0) as u64;
        nodes.insert((a.nav, a.tri), Node { cost: 0.0, from: None, at: a.at, done: false });
        todo.push(Reverse((0, (a.nav, a.tri))));
        let mut near = ((a.nav, a.tri), f32::MAX);
        let mut seen = 0;
        while let Some(Reverse((_, me))) = todo.pop() {
            let x = nodes.get_mut(&me).unwrap();
            if std::mem::replace(&mut x.done, true) {
                continue;
            }
            let (cost, at) = (x.cost, x.at);
            seen += 1;
            if me == goal || seen > MOST {
                break;
            }
            let Some(n) = open(me.0) else { continue };
            let t = n.tris[me.1];
            if self.zone(me.0) == self.zone(b.nav) {
                let l = dist(center(n.corners(me.1).unwrap()), b.at);
                if l < near.1 {
                    near = (me, l);
                }
            }
            let mut next: Vec<(Spot, Way, V3)> = vec![];
            for e in 0..3 {
                let v = t.edge[e];
                let (Some(p), Some(q)) = (n.verts.get(t.v[e] as usize), n.verts.get(t.v[(e + 1) % 3] as usize)) else { continue };
                let (p, q) = (*p, *q);
                if t.flags & flag::LINK[e] == 0 {
                    if v >= 0 && (v as usize) < n.tris.len() {
                        next.push(((me.0, v as usize), Way::Edge(p, q), onto(p, q, at)));
                    }
                    continue;
                }
                let Some(l) = n.links.get(v as usize) else { continue };
                let Some(m) = l.mesh else { continue };
                let to = (m, l.tri as usize);
                let Some(c) = open(m).and_then(|o| (l.tri >= 0).then(|| o.corners(to.1))?) else { continue };
                match l.kind {
                    link::PORTAL => next.push((to, Way::Edge(p, q), onto(p, q, at))),
                    k if !w.no_jumps => {
                        let lands = (0..3).map(|i| onto(c[i], c[(i + 1) % 3], mix(p, q, 0.5))).min_by(|x, y| dist(*x, mix(p, q, 0.5)).total_cmp(&dist(*y, mix(p, q, 0.5)))).unwrap();
                        next.push((to, Way::Leap(if k == link::DOWN { Hop::JumpDown } else { Hop::JumpUp }, onto(p, q, at)), lands));
                    }
                    _ => {}
                }
            }
            if !w.no_doors {
                for d in n.doors.iter().filter(|d| d.tri as usize == me.1) {
                    let Some(r) = d.door else { continue };
                    let Some((far, spot)) = self.placed(r).and_then(|p| p.door) else { continue };
                    if let Some((m, t)) = self.door_nav(far) {
                        next.push(((m, t), Way::Leap(Hop::Door(r), at), spot.pos));
                    }
                }
            }
            for (to, way, p) in next {
                let Some(o) = open(to.0) else { continue };
                let Some(f) = o.tris.get(to.1).map(|t| t.flags) else { continue };
                if w.large && f & flag::NO_LARGE != 0 || w.dry && f & flag::WATER != 0 {
                    continue;
                }
                let step = match way { Way::Edge(..) => dist(at, p), Way::Leap(Hop::Door(_), _) => 0.0, Way::Leap(_, from) => dist(at, from) + dist(from, p) };
                let c = cost + step;
                if nodes.get(&to).is_none_or(|x| !x.done && c < x.cost - 0.01) {
                    nodes.insert(to, Node { cost: c, from: Some((me, way)), at: p, done: false });
                    todo.push(Reverse((rank(c + far(to.0, p, self)), to)));
                }
            }
        }
        let whole = nodes.get(&goal).is_some_and(|x| x.done);
        let end = if whole { goal } else { near.0 };
        let last = if whole { b.at } else { open(end.0).and_then(|n| n.corners(end.1)).map_or(a.at, |c| if near.0 == (a.nav, a.tri) { a.at } else { center(c) }) };
        // Обратно к началу.
        let (mut back, mut at) = (vec![], end);
        let mut tris = vec![end];
        while let Some((from, way)) = nodes.get(&at).and_then(|x| x.from) {
            back.push((way, nodes[&at].at));
            at = from;
            tris.push(at);
        }
        back.reverse();
        tris.reverse();
        let mut looked: Vec<(Key, usize, [f32; 2])> = nodes.iter().filter(|x| x.1.done).map(|(k, x)| (k.0, k.1, [x.cost, far(k.0, x.at, self)])).collect();
        looked.sort_by_key(|x| (x.0, x.1));
        let mut r = Path { tris, whole, seen, looked, gap: if whole { 0.0 } else { near.1 }, ..Default::default() };
        let (mut start, mut gates) = (a.at, vec![]);
        for (way, lands) in back {
            match way {
                Way::Edge(p, q) => { gates.push((p, q)); r.gates.push((p, q)) }
                Way::Leap(h, from) => {
                    let to = if let Hop::Door(d) = h { self.placed(d).map_or(from, |p| p.spot.pos) } else { from };
                    r.legs.push(pull(start, to, &gates));
                    r.hops.push(h);
                    gates.clear();
                    start = lands;
                }
            }
        }
        r.legs.push(pull(start, last, &gates));
        r.length = r.legs.iter().flat_map(|l| l.windows(2)).map(|w| dist(w[0], w[1])).sum();
        Ok(r)
    }
    /// Общее пространство: мир или внутренняя ячейка.
    fn zone(&self, nav: Key) -> Option<Key> {
        let c = self.parent(nav)?.0;
        Some(self.world_of(c).unwrap_or(c))
    }
    /// К какому треугольнику привязана дверь.
    pub fn door_nav(&self, door: Key) -> Option<(Key, usize)> {
        let p = self.versions(door).last().copied()?;
        let mut r = None;
        self.peek(door, &mut |s, d| {
            if s == *b"XNDP" && d.len() >= 6 {
                r = self.global(p, crate::plugin::u32at(d, 0)).map(|k| (k, u16::from_le_bytes([d[4], d[5]]) as usize));
            }
            r.is_none()
        });
        r
    }
}

/// Натянуть нить через ворота: самый короткий путь, который проходит через каждую сторону.
fn pull(a: V3, b: V3, gates: &[(V3, V3)]) -> Vec<V3> {
    let area = |a: V3, b: V3, c: V3| crate::nav::turn(a, b, c);
    let same = |a: V3, b: V3| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
    // Навмеш слева от стороны, а идём мы наружу: начало стороны справа, конец — слева... с точки зрения идущего.
    let mut g: Vec<(V3, V3)> = gates.iter().map(|(p, q)| (*q, *p)).collect();
    g.push((b, b));
    let mut out = vec![a];
    let (mut apex, mut left, mut right) = (a, a, a);
    let (mut li, mut ri) = (0usize, 0usize);
    let mut i = 0;
    while i < g.len() {
        let (l, r) = g[i];
        if area(apex, right, r) >= 0.0 {
            if same(apex, right) || area(apex, left, r) < 0.0 {
                (right, ri) = (r, i);
            } else {
                out.push(left);
                apex = left;
                i = li + 1;
                (left, right, ri) = (apex, apex, li);
                continue;
            }
        }
        if area(apex, left, l) <= 0.0 {
            if same(apex, left) || area(apex, right, l) > 0.0 {
                (left, li) = (l, i);
            } else {
                out.push(right);
                apex = right;
                i = ri + 1;
                (left, right, li) = (apex, apex, ri);
                continue;
            }
        }
        i += 1;
    }
    out.push(b);
    out.dedup_by(|a, b| same(*a, *b));
    // Нить натянута сверху; высоту берём в каждой стороне, которую она пересекает.
    let mut full = vec![out[0]];
    let mut k = 0;
    for w in out.windows(2) {
        let (p, q) = (w[0], w[1]);
        while k < gates.len() {
            let (c, d) = gates[k];
            let (s, t) = (area(p, q, c), area(p, q, d));
            if (s > 0.01) == (t > 0.01) && s.abs() > 0.01 && t.abs() > 0.01 { break }
            let x = if (s - t).abs() < 1e-3 { onto(c, d, p) } else { mix(c, d, (s / (s - t)).clamp(0.0, 1.0)) };
            // Эта сторона уже за концом отрезка нити.
            let along = |v: V3| (v[0] - p[0]) * (q[0] - p[0]) + (v[1] - p[1]) * (q[1] - p[1]);
            if along(x) > along(q) + 0.5 { break }
            if !same(x, *full.last().unwrap()) && !same(x, q) { full.push(x) }
            k += 1;
        }
        full.push(q);
    }
    full
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rope_is_pulled_tight_around_corners() {
        // Коридор буквой Г: внутренний угол в (100, 100).
        let gates = [([100.0, 0.0, 0.0], [100.0, 100.0, 0.0]), ([200.0, 100.0, 0.0], [100.0, 100.0, 0.0])];
        let p = pull([0.0, 50.0, 0.0], [150.0, 300.0, 0.0], &gates);
        assert_eq!((p[0], p[1], *p.last().unwrap()), ([0.0, 50.0, 0.0], [100.0, 100.0, 0.0], [150.0, 300.0, 0.0]), "{p:?}");
        let p = pull([0.0, 50.0, 0.0], [200.0, 50.0, 40.0], &[([100.0, 0.0, 30.0], [100.0, 100.0, 30.0])]);
        assert_eq!(p, [[0.0, 50.0, 0.0], [100.0, 50.0, 30.0], [200.0, 50.0, 40.0]], "прямо, но по высоте пола");
    }
}
