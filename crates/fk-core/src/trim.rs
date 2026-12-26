//! Правка сетки целиком: убрать лишние треугольники, вырезать место под предмет, подогнать край под соседнюю ячейку.
use crate::nav::{flag, turn, Draft, Face};
use crate::world::CELL;
use anyhow::Result;
use rustc_hash::FxHashSet;

type V3 = [f32; 3];

/// Насколько упрощённая сетка может отойти от прежней: поверхность по высоте, край — вбок.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slack {
    pub level: f32,
    pub drift: f32,
}
impl Default for Slack {
    fn default() -> Slack {
        Slack { level: 12.0, drift: 8.0 }
    }
}
fn across(a: V3, b: V3, p: V3) -> f32 {
    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
    if l < 1e-3 { (p[0] - a[0]).hypot(p[1] - a[1]) } else { turn(a, b, p).abs() / l }
}
/// Наименьший угол треугольника сверху, в градусах.
fn sharp(c: [V3; 3]) -> f32 {
    (0..3).map(|i| {
        let (u, v) = ([c[(i + 1) % 3][0] - c[i][0], c[(i + 1) % 3][1] - c[i][1]], [c[(i + 2) % 3][0] - c[i][0], c[(i + 2) % 3][1] - c[i][1]]);
        ((u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1])).max(1e-6)).clamp(-1.0, 1.0).acos().to_degrees()
    }).fold(180.0, f32::min)
}
fn lift(c: [V3; 3], p: V3) -> f32 {
    let all = turn(c[0], c[1], c[2]);
    let w = [turn(c[1], c[2], p) / all, turn(c[2], c[0], p) / all, turn(c[0], c[1], p) / all];
    (0..3).map(|i| w[i] * c[i][2]).sum()
}

/// Сетка, в которой быстро находятся треугольники вокруг точки.
struct Web {
    d: Draft,
    dead: Vec<bool>,
    around: Vec<Vec<usize>>,
    /// Точки прежней поверхности, на которых лежит этот треугольник: по ним видно, насколько он от неё ушёл.
    lost: Vec<Vec<V3>>,
}
impl Web {
    fn new(d: Draft) -> Web {
        let mut around = vec![vec![]; d.verts.len()];
        d.faces.iter().enumerate().for_each(|(i, f)| f.v.iter().for_each(|v| around[*v as usize].push(i)));
        /// Чаще этого поверхность не проверяется.
        const STEP: f32 = 96.0;
        let lost = (0..d.faces.len()).map(|f| {
            let c = d.corners(f);
            let long = (0..3).map(|e| (c[(e + 1) % 3][0] - c[e][0]).hypot(c[(e + 1) % 3][1] - c[e][1])).fold(0.0, f32::max);
            let n = ((long / STEP).ceil() as usize).clamp(2, 12);
            let all = (0..=n).flat_map(|i| (0..=n - i).map(move |j| (i, j))).filter(|(i, j)| ![(0, 0), (n, 0), (0, n)].contains(&(*i, *j)));
            all.map(|(i, j)| { let (u, v) = (i as f32 / n as f32, j as f32 / n as f32); std::array::from_fn(|k| c[0][k] + (c[1][k] - c[0][k]) * u + (c[2][k] - c[0][k]) * v) }).collect()
        }).collect();
        Web { dead: vec![false; d.faces.len()], lost, around, d }
    }
    fn p(&self, v: u16) -> V3 {
        self.d.verts[v as usize]
    }
    /// Соседние точки и те из них, к которым идёт край навмеша.
    fn ring(&self, v: u16) -> (Vec<u16>, Vec<u16>) {
        let mut n: Vec<(u16, u8)> = vec![];
        for f in &self.around[v as usize] {
            for x in self.d.faces[*f].v.into_iter().filter(|x| *x != v) {
                match n.iter_mut().find(|y| y.0 == x) { Some(y) => y.1 += 1, None => n.push((x, 1)) }
            }
        }
        (n.iter().map(|x| x.0).collect(), n.iter().filter(|x| x.1 == 1).map(|x| x.0).collect())
    }
    /// Можно ли увести точку `v` в соседнюю `u`. Возвращает новые треугольники и ошибку, которую это внесёт.
    /// `keen` — самый острый угол, до которого можно дойти.
    fn merge(&self, v: u16, u: u16, s: &Slack, keen: f32, edge: &dyn Fn(V3) -> bool) -> Option<(f32, Vec<(usize, [u16; 3])>)> {
        let (all, rim) = self.ring(v);
        let (at, to) = (self.p(v), self.p(u));
        if rim.len() > 2 {
            return None;
        }
        let mut cost = 0.0f32;
        if rim.len() == 2 {
            if !rim.contains(&u) {
                return None;
            }
            let far = self.p(if rim[0] == u { rim[1] } else { rim[0] });
            // Точка на границе внешней ячейки может двигаться только вдоль неё.
            if edge(at) && !(edge(far) && edge(to) && across(far, to, at) < 0.5) {
                return None;
            }
            let off = across(far, to, at);
            // Обратно край не пойдёт: точка должна лежать между соседями.
            let (a, b) = ([at[0] - far[0], at[1] - far[1]], [to[0] - at[0], to[1] - at[1]]);
            if off > s.drift || a[0] * b[0] + a[1] * b[1] <= 0.0 {
                return None;
            }
            cost += off / s.drift.max(0.1);
        }
        let near = &self.around[v as usize];
        let kind = |f: &Face| (f.flags, f.doors.is_empty() && f.cover == 0 && f.out.iter().all(|o| o.is_none()));
        let one = kind(&self.d.faces[near[0]]);
        if !one.1 || near.iter().any(|f| kind(&self.d.faces[*f]) != one) {
            return None;
        }
        // Общих соседей у двух точек — не больше, чем треугольников на их стороне, иначе сетка схлопнется сама на себя.
        let shared = near.iter().filter(|f| self.d.faces[**f].v.contains(&u)).count();
        let (others, _) = self.ring(u);
        if others.iter().filter(|x| all.contains(x)).count() != shared {
            return None;
        }
        let mut new = vec![];
        for f in near.iter().filter(|f| !self.d.faces[**f].v.contains(&u)) {
            let t = self.d.faces[*f].v.map(|x| if x == v { u } else { x });
            let (c, was) = (t.map(|x| self.p(x)), self.d.corners(*f));
            if turn(c[0], c[1], c[2]) < 8.0 || sharp(c) < sharp(was).min(keen) {
                return None;
            }
            new.push((*f, t));
        }
        // Каждая убранная точка должна лечь на новую поверхность.
        let mut check = vec![at];
        near.iter().for_each(|f| check.extend(&self.lost[*f]));
        for q in check {
            let mut best = f32::MAX;
            for (_, t) in &new {
                let c = t.map(|x| self.p(x));
                let out = (0..3).map(|e| -turn(c[e], c[(e + 1) % 3], q) / (c[(e + 1) % 3][0] - c[e][0]).hypot(c[(e + 1) % 3][1] - c[e][1]).max(1e-3)).fold(0.0, f32::max);
                if out < s.drift + 0.5 {
                    best = best.min((lift(c, q) - q[2]).abs() + out * 0.01);
                }
            }
            // От треугольников у самого края могло ничего не остаться.
            if new.is_empty() || best > s.level {
                return None;
            }
            cost = cost.max(best / s.level.max(0.1));
        }
        Some((cost + (at[0] - to[0]).hypot(at[1] - to[1]) * 1e-5, new))
    }
    fn apply(&mut self, v: u16, u: u16, new: Vec<(usize, [u16; 3])>) {
        let old = std::mem::take(&mut self.around[v as usize]);
        let mut lost = vec![self.p(v)];
        for f in &old {
            lost.append(&mut self.lost[*f]);
            if !new.iter().any(|n| n.0 == *f) {
                self.dead[*f] = true;
                for x in self.d.faces[*f].v.into_iter().filter(|x| *x != v) {
                    self.around[x as usize].retain(|y| y != f);
                }
            }
        }
        for (f, t) in &new {
            self.d.faces[*f].v = *t;
            self.around[u as usize].push(*f);
        }
        // Память о точке хранит ближайший из новых треугольников.
        for q in lost {
            let c = |f: usize| { let c = self.d.corners(f); (0..3).map(|e| -turn(c[e], c[(e + 1) % 3], q)).fold(f32::MIN, f32::max) };
            if let Some((f, _)) = new.iter().min_by(|a, b| c(a.0).total_cmp(&c(b.0))) { self.lost[*f].push(q) }
        }
    }
    /// Вынуть точку с прямого края и заново разбить место вокруг неё. В отличие от слияния, получается почти всегда:
    /// соседи точки образуют многоугольник, а его можно разбить на треугольники, как бы они ни лежали.
    fn pluck(&mut self, v: u16) -> bool {
        let near = self.around[v as usize].clone();
        if near.iter().any(|f| { let f = &self.d.faces[*f]; !f.doors.is_empty() || f.cover != 0 || f.out.iter().any(|o| o.is_some()) }) { return false }
        // Соседи по порядку: у каждого треугольника сторона напротив точки ведёт от одного к следующему.
        let mut next: Vec<(u16, u16)> = near.iter().map(|f| { let t = self.d.faces[*f].v; let i = t.iter().position(|x| *x == v).unwrap(); (t[(i + 1) % 3], t[(i + 2) % 3]) }).collect();
        let Some(first) = next.iter().map(|x| x.0).find(|a| next.iter().all(|x| x.1 != *a)) else { return false };
        let mut ring = vec![first];
        while let Some(i) = next.iter().position(|x| x.0 == *ring.last().unwrap()) { ring.push(next.swap_remove(i).1) }
        if !next.is_empty() || ring.len() < 3 { return false }
        let joined = |a: u16, b: u16| self.around[a as usize].iter().any(|f| !near.contains(f) && self.d.faces[*f].v.contains(&b));
        if joined(ring[0], *ring.last().unwrap()) { return false }
        let mut new: Vec<[u16; 3]> = vec![];
        let mut left = ring;
        while left.len() > 3 {
            let n = left.len();
            let ear = (0..n).filter_map(|i| {
                let t = [left[(i + n - 1) % n], left[i], left[(i + 1) % n]];
                let c = t.map(|x| self.p(x));
                let clear = left.iter().filter(|x| !t.contains(x)).all(|x| { let q = self.p(*x); (0..3).any(|e| turn(c[e], c[(e + 1) % 3], q) < 0.0) });
                (turn(c[0], c[1], c[2]) >= 8.0 && clear && !joined(t[0], t[2])).then(|| (sharp(c), i, t))
            }).max_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, i, t)) = ear else { return false };
            new.push(t);
            left.remove(i);
        }
        let c = [0, 1, 2].map(|i| self.p(left[i]));
        if turn(c[0], c[1], c[2]) < 8.0 { return false }
        new.push([left[0], left[1], left[2]]);
        // Свойства — у того из прежних треугольников, в котором лежит середина нового.
        let mid = |c: [V3; 3]| -> V3 { std::array::from_fn(|i| (c[0][i] + c[1][i] + c[2][i]) / 3.0) };
        let was: Vec<(Face, [V3; 3])> = near.iter().map(|f| (self.d.faces[*f].clone(), self.d.corners(*f))).collect();
        let mut lost = vec![self.p(v)];
        for f in &near {
            lost.append(&mut self.lost[*f]);
            for x in self.d.faces[*f].v { self.around[x as usize].retain(|y| y != f) }
        }
        for (i, f) in near.iter().enumerate() {
            let Some(t) = new.get(i) else { self.dead[*f] = true; continue };
            let m = mid(t.map(|x| self.p(x)));
            let from = was.iter().max_by(|a, b| { let k = |c: &[V3; 3]| (0..3).map(|e| turn(c[e], c[(e + 1) % 3], m)).fold(f32::MAX, f32::min); k(&a.1).total_cmp(&k(&b.1)) }).unwrap();
            self.d.faces[*f] = Face { v: *t, was: None, ..from.0.clone() };
            t.iter().for_each(|x| self.around[*x as usize].push(*f));
        }
        self.lost[near[0]].append(&mut lost);
        true
    }
    /// Повернуть общую сторону, если от этого треугольники станут менее острыми, а поверхность не уйдёт.
    fn balance(&mut self, s: &Slack, may: &dyn Fn(usize) -> bool) {
        for _ in 0..4 {
            let mut any = false;
            for f in 0..self.d.faces.len() {
                if self.dead[f] || !may(f) { continue }
                for e in 0..3 {
                    let v = self.d.faces[f].v;
                    let (a, b, c) = (v[e], v[(e + 1) % 3], v[(e + 2) % 3]);
                    let pair: Vec<usize> = self.around[a as usize].iter().copied().filter(|x| *x != f && self.d.faces[*x].v.contains(&b)).collect();
                    let [g] = pair[..] else { continue };
                    let plain = |x: &Face| x.doors.is_empty() && x.cover == 0 && x.out.iter().all(|o| o.is_none());
                    let (x, y) = (&self.d.faces[f], &self.d.faces[g]);
                    if !may(g) || !plain(x) || !plain(y) || x.flags != y.flags { continue }
                    let Some(h) = y.v.into_iter().find(|v| *v != a && *v != b) else { continue };
                    // Такая сторона уже есть у других треугольников.
                    if self.around[c as usize].iter().any(|x| self.d.faces[*x].v.contains(&h)) { continue }
                    let (one, two) = ([c, a, h], [h, b, c]);
                    let at = |t: [u16; 3]| t.map(|v| self.p(v));
                    let (p, q) = (at(one), at(two));
                    if turn(p[0], p[1], p[2]) < 8.0 || turn(q[0], q[1], q[2]) < 8.0 { continue }
                    let (now, new) = (sharp(at(v)).min(sharp(self.d.corners(g))), sharp(p).min(sharp(q)));
                    if new < now + 1.0 { continue }
                    let mid = |v: u16, w: u16| -> V3 { let (a, b) = (self.p(v), self.p(w)); std::array::from_fn(|i| (a[i] + b[i]) / 2.0) };
                    let m = mid(a, b);
                    let ok = |z: V3| { let c = if turn(p[2], p[0], z) >= 0.0 { p } else { q }; (lift(c, z) - z[2]).abs() <= s.level };
                    if !ok(m) || !self.lost[f].iter().chain(&self.lost[g]).all(|z| ok(*z)) { continue }
                    let mut lost = std::mem::take(&mut self.lost[f]);
                    lost.append(&mut self.lost[g]);
                    lost.push(m);
                    for z in lost { let i = if turn(p[2], p[0], z) >= 0.0 { f } else { g }; self.lost[i].push(z) }
                    self.d.faces[f].v = one;
                    self.d.faces[g].v = two;
                    self.around[b as usize].retain(|x| *x != f);
                    self.around[a as usize].retain(|x| *x != g);
                    self.around[h as usize].push(f);
                    self.around[c as usize].push(g);
                    any = true;
                    break;
                }
            }
            if !any { break }
        }
    }
    fn close(mut self) -> Draft {
        let gone: Vec<usize> = (0..self.dead.len()).filter(|i| self.dead[*i]).collect();
        self.d.remove_faces(&gone);
        self.d
    }
}
/// Острее этого упрощение треугольники не делает.
const KEEN: f32 = 12.0;
/// Лежит ли точка на границе внешних ячеек.
fn on_border(home: crate::nav::Home) -> impl Fn(V3) -> bool {
    move |p| matches!(home, crate::nav::Home::World(..)) && (0..2).any(|i| (p[i] / CELL - (p[i] / CELL).round()).abs() * CELL < 0.02)
}

/// Упростить сетку: «Balance for Optimization» из CK. `only` — трогать лишь эти треугольники. Двери, укрытия, переходы
/// и границы участков с разными свойствами остаются на месте. Возвращает, сколько треугольников ушло.
pub fn simplify(d: &mut Draft, only: Option<&FxHashSet<usize>>, s: &Slack) -> usize {
    let was = d.faces.len();
    let edge = on_border(d.home);
    let mut w = Web::new(d.clone());
    let may = |f: usize| only.is_none_or(|o| o.contains(&f));
    w.balance(s, &may);
    for _ in 0..40 {
        let mut plan: Vec<(f32, u16, u16)> = (0..w.d.verts.len() as u16).filter(|v| !w.around[*v as usize].is_empty() && w.around[*v as usize].iter().all(|f| may(*f))).filter_map(|v| {
            w.ring(v).0.into_iter().filter_map(|u| w.merge(v, u, s, KEEN, &edge).map(|m| (m.0, v, u))).min_by(|a, b| a.0.total_cmp(&b.0))
        }).collect();
        if plan.is_empty() {
            break;
        }
        // Сначала то, что почти ничего не меняет.
        plan.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let few = (plan.len() / 3).max(16);
        let mut n = 0;
        for (_, v, u) in plan.into_iter().take(few) {
            if let Some((_, new)) = w.merge(v, u, s, KEEN, &edge) {
                w.apply(v, u, new);
                n += 1;
            }
        }
        if n == 0 { break }
        w.balance(s, &may);
    }
    *d = w.close();
    was - d.faces.len()
}

/// Выпуклая оболочка точек сверху, против часовой стрелки.
pub fn outline(p: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut p: Vec<[f32; 2]> = p.iter().copied().filter(|p| p[0].is_finite() && p[1].is_finite()).collect();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return vec![];
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let half = |it: &mut dyn Iterator<Item = &[f32; 2]>| {
        let mut h: Vec<[f32; 2]> = vec![];
        for q in it {
            while h.len() > 1 && cross(h[h.len() - 2], h[h.len() - 1], *q) <= 1e-3 { h.pop(); }
            h.push(*q);
        }
        h.pop();
        h
    };
    let mut v = half(&mut p.iter());
    v.extend(half(&mut p.iter().rev()));
    if v.len() < 3 { vec![] } else { v }
}
/// Раздвинуть выпуклый контур на столько во все стороны; острые углы срезаются.
pub fn widen(v: &[[f32; 2]], by: f32) -> Vec<[f32; 2]> {
    let round = 8;
    let all: Vec<[f32; 2]> = v.iter().flat_map(|p| (0..round).map(move |i| { let a = (i as f32 + 0.5) / round as f32 * std::f32::consts::TAU; let r = by / (std::f32::consts::PI / round as f32).cos(); [p[0] + a.cos() * r, p[1] + a.sin() * r] })).collect();
    let mut h = outline(&all);
    // Лишние углы дали бы лишние треугольники.
    let mut i = 0;
    while h.len() > 4 && i < h.len() {
        let n = h.len();
        let (a, b, c) = (h[(i + n - 1) % n], h[i], h[(i + 1) % n]);
        if across([a[0], a[1], 0.0], [c[0], c[1], 0.0], [b[0], b[1], 0.0]) < by * 0.08 { h.remove(i); } else { i += 1 }
    }
    h
}
/// Следы предмета на полу: то, что стоит между этими высотами, каждая отдельная часть — своим контуром с отступом `by`.
/// Поэтому под аркой остаётся проход: её ноги внизу друг с другом не связаны.
pub fn footprint(v: &[V3], t: &[[u32; 3]], low: f32, high: f32, by: f32) -> Vec<Vec<[f32; 2]>> {
    let mut parts: Vec<Vec<V3>> = vec![];
    for k in t {
        let mut p: Vec<V3> = k.iter().filter_map(|i| v.get(*i as usize).copied()).collect();
        for (at, sign) in [(low, 1.0f32), (high, -1.0)] {
            let mut out = vec![];
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                let (x, y) = ((a[2] - at) * sign, (b[2] - at) * sign);
                if x >= 0.0 { out.push(a) }
                if (x < 0.0) != (y < 0.0) { let k = x / (x - y); out.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)) }
            }
            p = out;
        }
        if !p.is_empty() && p.iter().flatten().all(|x| x.is_finite()) { parts.push(p) }
    }
    // Части, у которых есть общая точка, — одно целое.
    let mut who: Vec<usize> = (0..parts.len()).collect();
    fn root(w: &mut [usize], mut i: usize) -> usize { while w[i] != i { w[i] = w[w[i]]; i = w[i] } i }
    let mut seen: rustc_hash::FxHashMap<[i32; 3], usize> = Default::default();
    for (i, p) in parts.iter().enumerate() {
        for q in p {
            let j = *seen.entry(q.map(|x| (x * 2.0).round() as i32)).or_insert(i);
            let (a, b) = (root(&mut who, i), root(&mut who, j));
            who[a] = b;
        }
    }
    let mut all: std::collections::BTreeMap<usize, Vec<[f32; 2]>> = Default::default();
    for (i, p) in parts.iter().enumerate() { all.entry(root(&mut who, i)).or_default().extend(p.iter().map(|q| [q[0], q[1]])) }
    // Плоская часть не даёт контура, пока её не раздвинуть.
    all.into_values().map(|p| widen(&p, by.max(1.0))).filter(|r| r.len() > 2).collect()
}
/// Что вырезать: выпуклый контур и высоты, между которыми навмеш мешает.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub ring: Vec<[f32; 2]>,
    pub low: f32,
    pub high: f32,
}
/// Вырезать место под предмет: «Cut Selected Object» из CK. Остаток вокруг сразу упрощается. `false` — навмеш не задет.
pub fn cut(d: &mut Draft, holes: &[Hole], s: &Slack) -> Result<bool> {
    let any = carve(d, holes)?;
    if any { settle(d, s) }
    Ok(any)
}
/// Временная пометка треугольников, появившихся при вырезании.
pub(crate) const NEW: u16 = 0x8000;
/// Вырезать, не упрощая: новые треугольники помечены `NEW`.
pub(crate) fn carve(d: &mut Draft, holes: &[Hole]) -> Result<bool> {
    let mut any = false;
    // Предмет может задеть навмеш в нескольких местах; каждое вырезается отдельно.
    for h in holes.iter().filter(|h| h.ring.len() > 2) {
        let mut gone = vec![];
        let mut made: Vec<(usize, Vec<V3>)> = vec![];
        for f in 0..d.faces.len() {
            let c = d.corners(f);
            let inside = clip(&c, &h.ring);
            if inside.len() < 3 { continue }
            let (lo, hi) = inside.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[2]), b.max(p[2])));
            if hi < h.low || lo > h.high { continue }
            let size: f32 = (1..inside.len() - 1).map(|i| turn(inside[0], inside[i], inside[i + 1]).abs() / 2.0).sum();
            if size < 0.5 { continue }
            gone.push(f);
            made.extend(outside(&c, &h.ring).into_iter().map(|p| (f, p)));
        }
        if gone.is_empty() { continue }
        any = true;
        for (f, poly) in made {
            let from = d.faces[f].clone();
            let c = d.corners(f);
            let ids: Vec<u16> = poly.iter().map(|p| place(d, *p)).collect::<Result<_>>()?;
            for i in 1..ids.len() - 1 {
                let v = [ids[0], ids[i], ids[i + 1]];
                let p = v.map(|x| d.verts[x as usize]);
                if v[0] == v[1] || v[1] == v[2] || v[2] == v[0] || turn(p[0], p[1], p[2]) < 0.5 { continue }
                // Переход в другой навмеш остаётся у того куска стороны, который лежит на прежней стороне.
                let mut out = [None; 3];
                for e in 0..3 {
                    if let Some(k) = (0..3).find(|k| from.out[*k].is_some() && across(c[*k], c[(k + 1) % 3], p[e]) < 0.5 && across(c[*k], c[(k + 1) % 3], p[(e + 1) % 3]) < 0.5) { out[e] = from.out[k] }
                }
                d.faces.push(Face { v, flags: from.flags & !flag::DOOR | NEW, cover: 0, out, doors: vec![], was: None });
            }
        }
        d.remove_faces(&gone);
        crate::grow::heal(d, 8.0, NEW)?;
    }
    Ok(any)
}
/// Снять пометки и упростить помеченное.
pub(crate) fn settle(d: &mut Draft, s: &Slack) {
    let mut fresh: FxHashSet<u32> = FxHashSet::default();
    single_links(d);
    for (i, f) in d.faces.iter_mut().enumerate() {
        if f.flags & NEW != 0 {
            f.flags &= !NEW;
            fresh.insert(i as u32);
        }
    }
    let only: FxHashSet<usize> = fresh.into_iter().map(|x| x as usize).collect();
    simplify(d, Some(&only), &Slack { level: s.level.min(6.0), drift: s.drift.min(2.0) });
}
/// У перехода один ответ с той стороны, поэтому из нескольких кусков его сохраняет самый длинный.
fn single_links(d: &mut Draft) {
    let mut best: rustc_hash::FxHashMap<(u32, Option<u64>, i16), (f32, usize, usize)> = Default::default();
    let all: Vec<(usize, usize)> = (0..d.faces.len()).flat_map(|f| (0..3).map(move |e| (f, e))).filter(|(f, e)| d.faces[*f].out[*e].is_some()).collect();
    for (f, e) in all {
        let o = d.faces[f].out[e].unwrap();
        let c = d.corners(f);
        let l = (c[(e + 1) % 3][0] - c[e][0]).hypot(c[(e + 1) % 3][1] - c[e][1]);
        let k = (o.kind, o.mesh, o.tri);
        match best.get(&k).copied() {
            // Два разных прежних треугольника могли вести в один и тот же: их не трогаем.
            Some(_) if d.faces[f].was.is_some() => {}
            Some((x, g, h)) if d.faces[g].was.is_none() => {
                let (lose, keep) = if l > x { ((g, h), (l, f, e)) } else { ((f, e), (x, g, h)) };
                d.faces[lose.0].out[lose.1] = None;
                best.insert(k, keep);
            }
            Some(_) => d.faces[f].out[e] = None,
            None => drop(best.insert(k, (l, f, e))),
        }
    }
}
/// Точка с этим местом: прежняя или новая.
pub(crate) fn place(d: &mut Draft, p: V3) -> Result<u16> {
    match d.verts.iter().position(|q| (q[0] - p[0]).abs() < 0.3 && (q[1] - p[1]).abs() < 0.3 && (q[2] - p[2]).abs() < 8.0) {
        Some(i) => Ok(i as u16),
        None => d.add_vertex(p),
    }
}
/// Разделить выпуклый многоугольник прямой: слева от a→b и справа.
fn halve(p: &[V3], a: [f32; 2], b: [f32; 2]) -> (Vec<V3>, Vec<V3>) {
    let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6);
    let at = |q: &V3| ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])) / l;
    let (mut left, mut right) = (vec![], vec![]);
    for i in 0..p.len() {
        let (u, v) = (p[i], p[(i + 1) % p.len()]);
        let (x, y) = (at(&u), at(&v));
        if x >= -0.01 { left.push(u) }
        if x <= 0.01 { right.push(u) }
        if (x > 0.01 && y < -0.01) || (x < -0.01 && y > 0.01) {
            let k = x / (x - y);
            let m: V3 = std::array::from_fn(|i| u[i] + (v[i] - u[i]) * k);
            left.push(m);
            right.push(m);
        }
    }
    (left, right)
}
fn clip(c: &[V3; 3], ring: &[[f32; 2]]) -> Vec<V3> {
    (0..ring.len()).fold(c.to_vec(), |p, i| if p.len() < 3 { vec![] } else { halve(&p, ring[i], ring[(i + 1) % ring.len()]).0 })
}
fn outside(c: &[V3; 3], ring: &[[f32; 2]]) -> Vec<Vec<V3>> {
    let (mut rest, mut out) = (c.to_vec(), vec![]);
    for i in 0..ring.len() {
        if rest.len() < 3 { break }
        let (l, r) = halve(&rest, ring[i], ring[(i + 1) % ring.len()]);
        if r.len() > 2 { out.push(r) }
        rest = l;
    }
    out
}

fn rim_ends(w: &Web, v: u16, axis: usize, at: f32) -> bool {
    // Обе соседние точки края лежат на границе. Если только одна, навмеш здесь кончается: сосед просто длиннее.
    let (_, rim) = w.ring(v);
    rim.len() == 2 && rim.iter().all(|u| (w.p(*u)[axis] - at).abs() < 0.02)
}
/// Подогнать край нового навмеша под соседние ячейки: у общей границы стороны должны совпасть, иначе игра их не свяжет.
/// Возвращает, сколько сторон теперь совпадает и сколько точек осталось без пары.
pub fn match_border(d: &mut Draft, square: (i32, i32), near: &[&Draft]) -> Result<(usize, usize)> {
    const HIGH: f32 = 72.0;
    let on = |p: &V3, axis: usize, at: f32| (p[axis] - at).abs() < 0.02;
    let mut done = (0, 0);
    for (axis, at) in [(0, square.0 as f32 * CELL), (0, (square.0 + 1) as f32 * CELL), (1, square.1 as f32 * CELL), (1, (square.1 + 1) as f32 * CELL)] {
        let along = 1 - axis;
        // Стороны соседа, лежащие на границе. У игры они бывают сдвинуты на несколько единиц.
        let mut sides: Vec<(V3, V3)> = near.iter().flat_map(|n| n.rim().into_iter().map(|(f, e)| { let c = n.corners(f); (c[e], c[(e + 1) % 3]) }).collect::<Vec<_>>()).filter(|(a, b)| [a, b].iter().all(|p| (p[axis] - at).abs() < 40.0) && (a[along] - b[along]).abs() > 1.0).collect();
        for s in &mut sides { if s.0[along] > s.1[along] { std::mem::swap(&mut s.0, &mut s.1) } }
        if sides.is_empty() { continue }
        let mid = |a: V3, b: V3, t: f32| { let k = (t - a[along]) / (b[along] - a[along]); a[2] + (b[2] - a[2]) * k };
        let ends: Vec<V3> = sides.iter().flat_map(|s| [s.0, s.1]).collect();
        // Сначала точки соседа — в мои стороны.
        for q in &ends {
            let Some((f, e)) = d.rim().into_iter().find(|(f, e)| {
                let c = d.corners(*f);
                let (a, b) = (c[*e], c[(e + 1) % 3]);
                let (lo, hi) = (a[along].min(b[along]), a[along].max(b[along]));
                on(&a, axis, at) && on(&b, axis, at) && q[along] > lo + 2.0 && q[along] < hi - 2.0 && (mid(a, b, q[along]) - q[2]).abs() < HIGH
            }) else { continue };
            let (a, b) = (d.faces[f].v[e], d.faces[f].v[(e + 1) % 3]);
            let m = d.split(a, b)?;
            let v = &mut d.verts[m as usize];
            v[along] = q[along];
            v[2] = mid(sides_at(&sides, along, q).0, sides_at(&sides, along, q).1, q[along]);
        }
        // Потом мои лишние точки уходят в точки соседа.
        let edge = move |p: V3| (p[axis] - at).abs() < 0.02;
        let mut w = Web::new(std::mem::replace(d, Draft::new(d.home)));
        let free = Slack { level: 200.0, drift: 0.5 };
        // Уход одной точки открывает дорогу другой, поэтому проходов несколько.
        for pass in 0..4 { for v in 0..w.d.verts.len() as u16 {
            if w.around[v as usize].is_empty() || !on(&w.p(v), axis, at) { continue }
            let p = w.p(v);
            if let Some(q) = ends.iter().filter(|q| (q[2] - p[2]).abs() < HIGH).min_by(|a, b| (a[along] - p[along]).abs().total_cmp(&(b[along] - p[along]).abs())).filter(|q| (q[along] - p[along]).abs() <= 2.0) {
                (w.d.verts[v as usize][along], w.d.verts[v as usize][2]) = (q[along], q[2]);
                continue;
            }
            if !sides.iter().any(|(a, b)| p[along] > a[along] && p[along] < b[along] && (mid(*a, *b, p[along]) - p[2]).abs() < HIGH) { continue }
            let (_, rim) = w.ring(v);
            let mut to: Vec<u16> = rim.into_iter().filter(|u| on(&w.p(*u), axis, at)).collect();
            to.sort_by(|a, b| (w.p(*a)[along] - p[along]).abs().total_cmp(&(w.p(*b)[along] - p[along]).abs()));
            match to.into_iter().find_map(|u| w.merge(v, u, &free, 0.0, &edge).map(|m| (u, m.1))) {
                Some((u, new)) => w.apply(v, u, new),
                // Слить не с чем: соседние треугольники перевернулись бы. Тогда точку вынимаем совсем.
                None if pass == 3 && rim_ends(&w, v, axis, at) && !w.pluck(v) => done.1 += 1,
                None => {}
            }
        } }
        // Навмеш у препятствия кончается чуть раньше соседского: крайнюю точку дотягиваем до его точки.
        const REACH: f32 = 52.0;
        for v in 0..w.d.verts.len() as u16 {
            if w.around[v as usize].is_empty() || !on(&w.p(v), axis, at) { continue }
            let (all, rim) = w.ring(v);
            if rim.iter().filter(|u| on(&w.p(**u), axis, at)).count() != 1 { continue }
            let p = w.p(v);
            if ends.iter().any(|q| (q[along] - p[along]).abs() < 0.5 && (q[2] - p[2]).abs() < HIGH) { continue }
            let mut near: Vec<&V3> = ends.iter().filter(|q| (q[along] - p[along]).abs() <= REACH && (q[2] - p[2]).abs() < REACH).collect();
            near.sort_by(|a, b| (a[along] - p[along]).abs().total_cmp(&(b[along] - p[along]).abs()));
            for q in near {
                // Место занято другой моей точкой или треугольники вывернутся.
                if all.iter().any(|u| on(&w.p(*u), axis, at) && (w.p(*u)[along] - q[along]).abs() < 2.0) { continue }
                // Между точкой и её новым местом стоит другой кусок моего навмеша: наехать на него нельзя.
                let (lo, hi) = (p[along].min(q[along]) - 2.0, p[along].max(q[along]) + 2.0);
                if (0..w.d.verts.len() as u16).any(|u| u != v && !all.contains(&u) && !w.around[u as usize].is_empty() && { let k = w.p(u); on(&k, axis, at) && k[along] > lo && k[along] < hi && (k[2] - p[2]).abs() < HIGH }) { continue }
                let was = w.d.verts[v as usize];
                (w.d.verts[v as usize][along], w.d.verts[v as usize][2]) = (q[along], q[2]);
                if w.around[v as usize].iter().all(|f| { let c = w.d.corners(*f); turn(c[0], c[1], c[2]) >= 8.0 }) { break }
                w.d.verts[v as usize] = was;
            }
        }
        *d = w.close();
        done.0 += d.rim().into_iter().filter(|(f, e)| {
            let c = d.corners(*f);
            let (a, b) = (c[*e], c[(e + 1) % 3]);
            on(&a, axis, at) && on(&b, axis, at) && sides.iter().any(|(p, q)| (a[along].min(b[along]) - p[along]).abs() < 1.0 && (a[along].max(b[along]) - q[along]).abs() < 1.0 && ((a[2] + b[2] - p[2] - q[2]) / 2.0).abs() < HIGH)
        }).count();
    }
    Ok(done)
}
fn sides_at(s: &[(V3, V3)], along: usize, q: &V3) -> (V3, V3) {
    *s.iter().filter(|(a, b)| q[along] >= a[along] - 0.1 && q[along] <= b[along] + 0.1).min_by(|a, b| { let z = |s: &(V3, V3)| (s.0[2] - q[2]).abs().min((s.1[2] - q[2]).abs()); z(a).total_cmp(&z(b)) }).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{height, Home, Out};
    fn field(home: Home, at: [f32; 2], n: u16, m: u16, s: f32, z: &dyn Fn(f32, f32) -> f32) -> Draft {
        let mut d = Draft::new(home);
        for y in 0..=m { for x in 0..=n { let p = [at[0] + x as f32 * s, at[1] + y as f32 * s]; d.add_vertex([p[0], p[1], z(p[0], p[1])]).unwrap(); } }
        let v = |x: u16, y: u16| y * (n + 1) + x;
        for y in 0..m { for x in 0..n {
            d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)]).unwrap();
            d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)]).unwrap();
        } }
        d
    }
    fn total(d: &Draft) -> f32 { (0..d.faces.len()).map(|f| crate::grow::area(d, f)).sum() }
    fn sound(d: &Draft) {
        for f in 0..d.faces.len() { let c = d.corners(f); assert!(turn(c[0], c[1], c[2]) > 0.0, "перевёрнут") }
        let mut n: rustc_hash::FxHashMap<(u16, u16), usize> = Default::default();
        d.faces.iter().for_each(|f| (0..3).for_each(|e| *n.entry((f.v[e].min(f.v[(e + 1) % 3]), f.v[e].max(f.v[(e + 1) % 3]))).or_default() += 1));
        assert!(n.values().all(|x| *x <= 2), "сторона у трёх треугольников");
        for (f, e) in d.rim() {
            let c = d.corners(f);
            let (a, b) = (c[e], c[(e + 1) % 3]);
            let l = (b[0] - a[0]).hypot(b[1] - a[1]);
            let p = [(a[0] + b[0]) / 2.0 + (b[1] - a[1]) / l * 1.5, (a[1] + b[1]) / 2.0 - (b[0] - a[0]) / l * 1.5, (a[2] + b[2]) / 2.0];
            assert!(d.under(p).is_none(), "щель у {p:?}");
        }
    }
    const IN: Home = Home::Cell(Some(1));

    /// Лишняя точка на границе убирается и там, где слить её с соседней нельзя: её соседи стоят у самого края.
    #[test]
    fn spare_border_points_go_even_when_merging_would_turn_triangles() {
        let home = crate::nav::Home::World(5, (0, 0));
        let mut d = Draft::new(home);
        // Соседи точки (4096, 100) прижаты к границе у обоих концов: слияние в любую сторону накрыло бы их.
        for p in [[4096.0, 0.0], [4096.0, 100.0], [4096.0, 200.0], [4090.0, 10.0], [4090.0, 190.0], [3900.0, 100.0], [3900.0, 0.0], [3900.0, 200.0]] { d.add_vertex([p[0], p[1], 0.0]).unwrap(); }
        for t in [[0, 1, 3], [1, 5, 3], [1, 4, 5], [1, 2, 4], [6, 0, 3], [6, 3, 5], [4, 2, 7], [4, 7, 5]] { d.add_face(t).unwrap(); }
        let mut n = Draft::new(crate::nav::Home::World(5, (1, 0)));
        for p in [[4096.0, 0.0], [4300.0, 100.0], [4096.0, 200.0]] { n.add_vertex([p[0], p[1], 4.0]).unwrap(); }
        n.add_face([0, 1, 2]).unwrap();
        let area = |d: &Draft| (0..d.faces.len()).map(|f| { let c = d.corners(f); turn(c[0], c[1], c[2]) / 2.0 }).sum::<f32>();
        let was = area(&d);
        let (same, lone) = match_border(&mut d, (0, 0), &[&n]).unwrap();
        assert_eq!((same, lone), (1, 0));
        assert!((area(&d) - was).abs() < 1.0 && d.gaps().is_empty(), "{:?}", d.gaps());
        let rim: Vec<(f32, f32)> = d.rim().iter().map(|(f, e)| { let c = d.corners(*f); (c[*e], c[(e + 1) % 3]) }).filter(|(a, b)| a[0] == 4096.0 && b[0] == 4096.0).map(|(a, b)| (a[1], b[1])).collect();
        assert_eq!(rim, [(0.0, 200.0)]);
    }
    /// Навмеш кончается чуть раньше соседского — крайняя точка дотягивается; далеко — остаётся на месте.
    #[test]
    fn the_last_border_point_reaches_for_the_neighbours() {
        for (end, want) in [(170.0f32, 200.0f32), (100.0, 100.0)] {
            let mut d = Draft::new(crate::nav::Home::World(5, (0, 0)));
            for p in [[3900.0, 0.0], [4096.0, 0.0], [4096.0, end], [3900.0, end]] { d.add_vertex([p[0], p[1], 0.0]).unwrap(); }
            d.add_face([0, 1, 2]).unwrap();
            d.add_face([0, 2, 3]).unwrap();
            let mut n = Draft::new(crate::nav::Home::World(5, (1, 0)));
            for p in [[4096.0, 0.0], [4300.0, 100.0], [4096.0, 200.0]] { n.add_vertex([p[0], p[1], 10.0]).unwrap(); }
            n.add_face([0, 1, 2]).unwrap();
            match_border(&mut d, (0, 0), &[&n]).unwrap();
            let far = d.verts.iter().filter(|v| v[0] == 4096.0).map(|v| v[1]).fold(0.0, f32::max);
            assert_eq!(far, want, "край кончался на {end}");
        }
    }
    #[test]
    fn a_flat_floor_needs_two_triangles_and_a_hill_keeps_its_shape() {
        let mut d = field(IN, [0.0, 0.0], 12, 8, 64.0, &|_, _| 5.0);
        let (was, all) = (d.faces.len(), total(&d));
        let gone = simplify(&mut d, None, &Slack::default());
        sound(&d);
        assert_eq!((was - gone, d.faces.len(), d.verts.len()), (2, 2, 4));
        assert!((total(&d) - all).abs() < 1.0);
        let z = |x: f32, y: f32| ((x - 400.0) / 200.0).cos() * 60.0 + (y / 170.0).sin() * 40.0;
        let mut d = field(IN, [0.0, 0.0], 16, 16, 50.0, &z);
        let old = d.clone();
        let gone = simplify(&mut d, None, &Slack::default());
        sound(&d);
        assert!(gone > 200, "{gone} из 512");
        assert!((total(&d) - total(&old)).abs() < 1.0);
        for p in &old.verts {
            let f = d.under(*p).unwrap();
            assert!((height(d.corners(f), *p).unwrap() - p[2]).abs() <= 14.0);
        }
    }
    #[test]
    fn doors_water_and_links_stay_where_they_are() {
        let mut d = field(IN, [0.0, 0.0], 8, 8, 64.0, &|_, _| 0.0);
        let wet: Vec<usize> = (0..d.faces.len()).filter(|f| d.middle(*f)[0] > 256.0).collect();
        d.set_flag(&wet, flag::WATER, true);
        let door = d.under([32.0, 20.0, 0.0]).unwrap();
        d.faces[door].doors.push(crate::nav::Door { tri: 0, crc: 1, door: Some(77) });
        let (f, e) = d.rim().into_iter().find(|(f, e)| { let c = d.corners(*f); c[*e][1] == 512.0 && c[(e + 1) % 3][1] == 512.0 }).unwrap();
        d.faces[f].out[e] = Some(Out { kind: 0, mesh: Some(5), tri: 1, own: false });
        let (door_at, link_at) = (d.corners(door), d.corners(f));
        simplify(&mut d, None, &Slack::default());
        sound(&d);
        assert!(d.faces.len() < 40, "{}", d.faces.len());
        let at = d.faces.iter().position(|f| !f.doors.is_empty()).unwrap();
        assert_eq!(d.corners(at), door_at);
        let at = d.faces.iter().position(|f| f.out.iter().any(|o| o.is_some())).unwrap();
        assert_eq!(d.corners(at), link_at);
        for (i, f) in d.faces.iter().enumerate() { assert_eq!(f.flags & flag::WATER != 0, d.middle(i)[0] > 256.0) }
    }
    #[test]
    fn a_hole_is_cut_exactly_and_only_on_its_floor() {
        let mut d = field(IN, [0.0, 0.0], 6, 6, 100.0, &|_, _| 0.0);
        let up = field(IN, [0.0, 0.0], 2, 2, 300.0, &|_, _| 300.0);
        d.absorb(&up).unwrap();
        let ring = vec![[210.0, 220.0], [390.0, 220.0], [390.0, 330.0], [210.0, 330.0]];
        assert!(cut(&mut d, &[Hole { ring: ring.clone(), low: -20.0, high: 120.0 }], &Slack::default()).unwrap());
        let (a, b): (Vec<usize>, Vec<usize>) = (0..d.faces.len()).partition(|f| d.middle(*f)[2] < 100.0);
        let area = |v: &[usize]| v.iter().map(|f| crate::grow::area(&d, *f)).sum::<f32>();
        assert!((area(&a) - (360_000.0 - 180.0 * 110.0)).abs() < 2.0, "{}", area(&a));
        assert!((area(&b) - 360_000.0).abs() < 1.0, "этаж выше цел");
        let low = d.under([300.0, 280.0, 0.0]).unwrap();
        assert!(d.middle(low)[2] > 200.0);
        let mut low = d.clone();
        low.remove_faces(&b);
        sound(&low);
        assert!(low.faces.len() < 90, "{}", low.faces.len());
        assert!(!cut(&mut d, &[Hole { ring, low: 1000.0, high: 1100.0 }], &Slack::default()).unwrap());
    }
    #[test]
    fn a_box_grows_by_the_walkers_radius() {
        let o = outline(&[[0.0, 0.0], [100.0, 0.0], [50.0, 20.0], [100.0, 60.0], [0.0, 60.0]]);
        assert_eq!(o.len(), 4);
        let w = widen(&o, 20.0);
        let end = |i: usize, f: fn(f32, f32) -> f32| w.iter().map(|p| p[i]).reduce(f).unwrap();
        assert!((end(0, f32::min) + 20.0).abs() < 1.0 && (end(1, f32::max) - 80.0).abs() < 1.0 && w.len() <= 8, "{w:?}");
    }
    #[test]
    fn under_an_arch_there_is_a_passage() {
        // Две ноги 40×40 и перекладина над ними на высоте 200.
        let (mut v, mut t): (Vec<V3>, Vec<[u32; 3]>) = (vec![], vec![]);
        let mut block = |lo: V3, hi: V3| {
            let n = v.len() as u32;
            v.extend((0..8).map(|i| -> V3 { std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }) }));
            t.extend([[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]].map(|k: [u32; 3]| k.map(|i| i + n)));
        };
        block([0.0, 0.0, 0.0], [40.0, 40.0, 200.0]);
        block([300.0, 0.0, 0.0], [340.0, 40.0, 200.0]);
        block([0.0, 0.0, 200.0], [340.0, 40.0, 240.0]);
        let f = footprint(&v, &t, 16.0, 120.0, 20.0);
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f.iter().all(|r| !crate::sky::inside(r, [170.0, 20.0])));
        assert!(f.iter().any(|r| crate::sky::inside(r, [20.0, 20.0]) && crate::sky::inside(r, [-18.0, 20.0]) && !crate::sky::inside(r, [-22.0, 20.0])), "{f:?}");
        assert_eq!(footprint(&v, &t, 16.0, 230.0, 20.0).len(), 1, "великану проход закрыт");
    }
    #[test]
    fn the_new_edge_repeats_the_neighbours() {
        // Сосед разбит иначе: на границе у него точки 0, 1000, 1700, 4096 и немного другая высота.
        let mut n = Draft::new(Home::World(5, (1, 0)));
        for y in [0.0, 1000.0, 1700.0, 4096.0] { n.add_vertex([4096.0, y, 6.0]).unwrap(); }
        n.add_vertex([5000.0, 2000.0, 0.0]).unwrap();
        for i in 0..3 { n.add_face([i, i + 1, 4]).unwrap(); }
        let mut d = field(Home::World(5, (0, 0)), [0.0, 0.0], 8, 8, 512.0, &|_, _| 0.0);
        let all = total(&d);
        let (same, lone) = match_border(&mut d, (0, 0), &[&n]).unwrap();
        sound(&d);
        assert_eq!((same, lone), (3, 0));
        assert!((total(&d) - all).abs() < 2.0);
        let mut y: Vec<i32> = d.verts.iter().filter(|v| v[0] == 4096.0).map(|v| v[1] as i32).collect();
        y.sort_unstable();
        assert_eq!(y, [0, 1000, 1700, 4096]);
        assert_eq!(crate::nav::seams(&d, &n).len(), 3, "игра свяжет все три");
    }
}
