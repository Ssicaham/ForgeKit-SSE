//! Самопроверка навмеша: битые номера, оборванные связи, щели между треугольниками, несостыковки на границах ячеек.
//!
//! Три уровня. [`Nav::faults`] смотрит на числа в файле, [`Draft::gaps`] — на геометрию, `Session::nav_flaws` — на связи с
//! соседями и дверями. Разрывы при построении ищет [`torn`]: там видно, где проход был на самом деле.
use crate::grow::Columns;
use crate::nav::{flag, height, turn, Draft, Home, Nav};
use crate::world::CELL;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

type V3 = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Номер указывает в никуда.
    Index,
    /// Связь есть у одной стороны и нет у другой.
    Link,
    /// Стороны лежат вплотную, но не соединены.
    Gap,
    /// Проход был, а в навмеше его нет.
    Tear,
    /// Навмеши соседних ячеек не сходятся.
    Border,
    /// Плохой треугольник.
    Shape,
    Door,
    /// Навмеш из нескольких частей: само по себе не ошибка.
    Parts,
}
impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Index => t!("битый номер"),
            Kind::Link => t!("оборванная связь"),
            Kind::Gap => t!("щель"),
            Kind::Tear => t!("разрыв"),
            Kind::Border => t!("граница ячейки"),
            Kind::Shape => t!("форма"),
            Kind::Door => t!("дверь"),
            Kind::Parts => t!("части"),
        }
    }
}
/// Найденная ошибка: где она, у какого треугольника и какая сторона виновата.
#[derive(Clone, Debug, PartialEq)]
pub struct Flaw {
    pub kind: Kind,
    pub tri: Option<usize>,
    /// Второй треугольник, если ошибка между двумя.
    pub other: Option<usize>,
    pub edge: Option<[V3; 2]>,
    pub at: V3,
    pub text: String,
}
impl Flaw {
    pub fn new(kind: Kind, tri: usize, edge: Option<[V3; 2]>, at: V3, text: impl Into<String>) -> Flaw {
        let at = edge.map_or(at, |e| std::array::from_fn(|i| (e[0][i] + e[1][i]) / 2.0));
        Flaw { kind, tri: Some(tri), other: None, edge, at, text: text.into() }
    }
    pub fn with(mut self, other: usize) -> Flaw {
        self.other = Some(other);
        self
    }
    /// Строка для журнала и консоли: вид, номера треугольников, место, причина.
    pub fn line(&self) -> String {
        let t = match (self.tri, self.other) { (Some(a), Some(b)) => tf!(" №{a} и №{b}"), (Some(a), None) => format!(" №{a}"), _ => String::new() };
        let p = |p: V3| format!("({:.0}, {:.0}, {:.0})", p[0], p[1], p[2]);
        let e = self.edge.map_or(String::new(), |e| tf!(", сторона {}–{}", p(e[0]), p(e[1])));
        tf!("[{}]{t} в {}{e}: {}", self.kind.title(), p(self.at), self.text)
    }
}
fn side(a: u16, b: u16) -> (u16, u16) {
    (a.min(b), a.max(b))
}

/// Записать найденное в журнал и вывести в консоль. Длинный список обрезается: в журнале важнее первые места.
pub fn report(name: &str, flaws: &[Flaw]) {
    use std::io::Write;
    const MOST: usize = 200;
    if flaws.is_empty() { return }
    let mut count: std::collections::BTreeMap<Kind, usize> = Default::default();
    flaws.iter().for_each(|f| *count.entry(f.kind).or_default() += 1);
    let sum: Vec<String> = count.iter().map(|(k, n)| format!("{} {n}", k.title())).collect();
    let say = |t: String| {
        crate::log::warn(&t);
        // Окно без консоли сюда не пишет: это не ошибка.
        let _ = writeln!(std::io::stderr(), "{t}");
    };
    say(tf!("Навмеш {name}: {}", sum.join(", ")));
    flaws.iter().take(MOST).for_each(|f| say(tf!("Навмеш {name} {}", f.line())));
    if flaws.len() > MOST { say(tf!("Навмеш {name}: и ещё {}", flaws.len() - MOST)) }
}

impl Nav {
    /// Ошибки в самих числах: их видно до того, как навмеш станет черновиком.
    pub fn faults(&self) -> Vec<Flaw> {
        let (nv, nt) = (self.verts.len(), self.tris.len());
        let mut out = vec![];
        let p = |v: u16| self.verts.get(v as usize).copied();
        let place = |t: usize| self.corners(t).map_or([0.0; 3], |c| std::array::from_fn(|i| (c[0][i] + c[1][i] + c[2][i]) / 3.0));
        for (i, v) in self.verts.iter().enumerate().filter(|v| !v.1.iter().all(|x| x.is_finite())) {
            out.push(Flaw { kind: Kind::Index, tri: None, other: None, edge: None, at: [0.0; 3], text: tf!("у точки {i} испорчены координаты {v:?}") });
        }
        let mut by: FxHashMap<(u16, u16), Vec<usize>> = FxHashMap::default();
        for (i, t) in self.tris.iter().enumerate() { (0..3).for_each(|e| by.entry(side(t.v[e], t.v[(e + 1) % 3])).or_default().push(i)) }
        for (i, t) in self.tris.iter().enumerate() {
            let at = place(i);
            if let Some(v) = t.v.iter().find(|v| **v as usize >= nv) {
                out.push(Flaw::new(Kind::Index, i, None, at, tf!("угол ссылается на точку {v}, а точек {nv}")));
                continue;
            }
            for e in 0..3 {
                let (a, b) = (t.v[e], t.v[(e + 1) % 3]);
                let line = p(a).zip(p(b)).map(|(a, b)| [a, b]);
                let to = t.edge[e];
                if t.flags & flag::LINK[e] != 0 {
                    if to < 0 || to as usize >= self.links.len() {
                        out.push(Flaw::new(Kind::Index, i, line, at, tf!("переход {to}, а переходов {}", self.links.len())));
                    }
                    continue;
                }
                if to < -1 || to >= 0 && to as usize >= nt {
                    out.push(Flaw::new(Kind::Index, i, line, at, tf!("сосед {to}, а треугольников {nt}")));
                    continue;
                }
                let all = &by[&side(a, b)];
                if to < 0 {
                    // Точки общие, а соседа нет: NPC здесь остановится.
                    if let [x, y] = all[..] {
                        let o = if x == i { y } else { x };
                        if o != i && !(0..3).any(|k| side(self.tris[o].v[k], self.tris[o].v[(k + 1) % 3]) == side(a, b) && self.tris[o].flags & flag::LINK[k] != 0) {
                            out.push(Flaw::new(Kind::Link, i, line, at, t!("сторона общая с соседом, а связи нет")).with(o));
                        }
                    }
                    continue;
                }
                let o = &self.tris[to as usize];
                match (0..3).find(|k| side(o.v[*k], o.v[(k + 1) % 3]) == side(a, b)) {
                    None => out.push(Flaw::new(Kind::Link, i, line, at, t!("сосед не касается этой стороны")).with(to as usize)),
                    Some(k) if o.flags & flag::LINK[k] == 0 && o.edge[k] as i64 != i as i64 => out.push(Flaw::new(Kind::Link, i, line, at, tf!("сосед ведёт обратно не сюда, а к {}", o.edge[k])).with(to as usize)),
                    _ => {}
                }
            }
        }
        for d in &self.doors { if d.tri < 0 || d.tri as usize >= nt { out.push(Flaw { kind: Kind::Index, tri: None, other: None, edge: None, at: [0.0; 3], text: tf!("дверь у треугольника {}, а треугольников {nt}", d.tri) }) } }
        for c in &self.cover { if *c as usize >= nt { out.push(Flaw { kind: Kind::Index, tri: None, other: None, edge: None, at: [0.0; 3], text: tf!("укрытие у треугольника {c}, а треугольников {nt}") }) } }
        if let Some(c) = self.cells.iter().flatten().find(|c| **c < 0 || **c as usize >= nt) {
            out.push(Flaw { kind: Kind::Index, tri: None, other: None, edge: None, at: [0.0; 3], text: tf!("решётка ссылается на треугольник {c}, а треугольников {nt}") });
        }
        out
    }
}

/// Сторона на краю навмеша.
struct Rim { f: usize, a: V3, b: V3, part: usize }
/// Ближе этого два края разных кусков не бывают случайно: стена с отступом для NPC толще.
const CLOSE: f32 = 12.0;
/// Ступень, на которую ещё поднимаются.
const STEP: f32 = 36.0;

impl Draft {
    fn edges_of_rim(&self) -> Vec<Rim> {
        let mut part = vec![0; self.faces.len()];
        self.parts().into_iter().enumerate().for_each(|(i, p)| p.into_iter().for_each(|f| part[f] = i));
        self.rim().into_iter().filter(|(f, e)| self.faces[*f].out[*e].is_none()).map(|(f, e)| {
            let v = self.faces[f].v;
            Rim { f, a: self.verts[v[e] as usize], b: self.verts[v[(e + 1) % 3] as usize], part: part[f] }
        }).collect()
    }
    /// Ошибки в геометрии: стороны вплотную без общих точек, вывернутые и вырожденные треугольники, лишние соседи.
    pub fn gaps(&self) -> Vec<Flaw> {
        let mut out = vec![];
        let mut by: FxHashMap<(u16, u16), usize> = FxHashMap::default();
        self.faces.iter().for_each(|f| (0..3).for_each(|e| *by.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default() += 1));
        for (i, f) in self.faces.iter().enumerate() {
            let c = self.corners(i);
            let a = turn(c[0], c[1], c[2]);
            if a.abs() < 2.0 {
                out.push(Flaw::new(Kind::Shape, i, None, self.middle(i), t!("треугольник вырожден: у него почти нет площади")));
            } else if a < 0.0 {
                out.push(Flaw::new(Kind::Shape, i, None, self.middle(i), t!("треугольник смотрит вниз")));
            }
            for e in (0..3).filter(|e| by[&side(f.v[*e], f.v[(e + 1) % 3])] > 2) {
                out.push(Flaw::new(Kind::Link, i, Some([c[e], c[(e + 1) % 3]]), c[e], t!("у одной стороны больше двух треугольников")));
            }
        }
        let rim = self.edges_of_rim();
        const TILE: f32 = 128.0;
        let tile = |x: f32| (x / TILE).floor() as i32;
        let mut at: FxHashMap<(i32, i32), Vec<usize>> = FxHashMap::default();
        for (i, r) in rim.iter().enumerate() {
            for y in tile(r.a[1].min(r.b[1]) - CLOSE)..=tile(r.a[1].max(r.b[1]) + CLOSE) { for x in tile(r.a[0].min(r.b[0]) - CLOSE)..=tile(r.a[0].max(r.b[0]) + CLOSE) { at.entry((x, y)).or_default().push(i) } }
        }
        let mut seen: FxHashSet<(usize, usize)> = FxHashSet::default();
        for v in at.values() {
            for (n, i) in v.iter().enumerate() {
                for j in &v[n + 1..] {
                    let (i, j) = (*i.min(j), *i.max(j));
                    let (p, q) = (&rim[i], &rim[j]);
                    if p.f == q.f || seen.contains(&(i, j)) { continue }
                    let Some((wide, high, long)) = facing(p, q) else { continue };
                    seen.insert((i, j));
                    if high > STEP { continue }
                    let line = Some([p.a, p.b]);
                    if wide < 1.0 && long > 2.0 {
                        out.push(Flaw::new(Kind::Gap, p.f, line, p.a, tf!("стороны лежат вместе на {long:.0}, но не соединены, перепад {high:.0}")).with(q.f));
                    } else if p.part != q.part && wide < CLOSE && long > 16.0 {
                        out.push(Flaw::new(Kind::Gap, p.f, line, p.a, tf!("щель {wide:.0} между двумя кусками навмеша, перепад {high:.0}")).with(q.f));
                    }
                }
            }
        }
        out.sort_by_key(|f| (f.kind, f.tri, f.other));
        out
    }
    /// Стороны на границе внешней ячейки, у которых есть продолжение у соседа, но нет перехода к нему.
    pub fn loose_border(&self, near: &[Draft]) -> Vec<Flaw> {
        let Home::World(_, (x, y)) = self.home() else { return vec![] };
        let others: Vec<Rim> = near.iter().flat_map(|d| d.edges_of_rim()).collect();
        let mut out = vec![];
        // Навмеши игры за свою ячейку не выходят: там уже чужое место.
        for i in 0..self.faces.len() {
            let c = self.corners(i);
            let over = |p: V3| [x, y].into_iter().enumerate().map(|(k, g)| (g as f32 * CELL - p[k]).max(p[k] - (g + 1) as f32 * CELL)).fold(f32::MIN, f32::max);
            if let Some(e) = (0..3).max_by(|a, b| over(c[*a]).total_cmp(&over(c[*b]))).filter(|e| over(c[*e]) > 2.0) {
                out.push(Flaw::new(Kind::Border, i, None, c[e], tf!("выходит за границу своей ячейки на {:.0}", over(c[e]))));
            }
        }
        for r in self.edges_of_rim() {
            let on = [x, y].into_iter().enumerate().any(|(i, g)| [g as f32 * CELL, (g + 1) as f32 * CELL].iter().any(|b| (r.a[i] - b).abs() < 2.0 && (r.b[i] - b).abs() < 2.0));
            if !on { continue }
            if let Some((wide, high, long)) = others.iter().filter_map(|o| facing(&r, o)).filter(|w| w.0 < 52.0 && w.1 < 52.0 && w.2 > 16.0).min_by(|a, b| a.0.total_cmp(&b.0)) {
                out.push(Flaw::new(Kind::Border, r.f, Some([r.a, r.b]), r.a, tf!("у соседней ячейки здесь есть продолжение на {long:.0}, а перехода нет; зазор {wide:.0}, перепад {high:.0}")));
            }
        }
        out
    }
}
/// Идут ли две стороны навстречу рядом: зазор, перепад высот и сколько тянется общий участок.
fn facing(p: &Rim, q: &Rim) -> Option<(f32, f32, f32)> {
    let d = [p.b[0] - p.a[0], p.b[1] - p.a[1]];
    let l = d[0].hypot(d[1]);
    if l < 1.0 { return None }
    let u = [d[0] / l, d[1] / l];
    let on = |v: V3| { let w = [v[0] - p.a[0], v[1] - p.a[1]]; (w[0] * u[0] + w[1] * u[1], w[0] * u[1] - w[1] * u[0]) };
    // Обход у обоих против часовой стрелки, поэтому сосед идёт обратно; наружу — вправо от стороны.
    let (s, e) = (on(q.b), on(q.a));
    if e.0 - s.0 < 1.0 || (e.1 - s.1).abs() > (e.0 - s.0) * 0.5 { return None }
    let (lo, hi) = (s.0.max(0.0), e.0.min(l));
    if hi - lo < 1.0 { return None }
    let k = |x: f32| (x - s.0) / (e.0 - s.0);
    let gap = |x: f32| s.1 + (e.1 - s.1) * k(x);
    let wide = gap(lo).min(gap(hi));
    if wide < -1.0 { return None }
    let m = (lo + hi) / 2.0;
    let high = (p.a[2] + (p.b[2] - p.a[2]) * m / l - (q.b[2] + (q.a[2] - q.b[2]) * k(m))).abs();
    Some((gap(lo).max(gap(hi)).max(0.0), high, hi - lo))
}

/// Клетки, по которым можно пройти, и треугольник под каждой.
pub struct Cover {
    /// Место каждой клетки.
    pub at: Vec<(u16, u16)>,
    /// Ближайший треугольник, если идти по клеткам, и сколько до него шагов.
    pub owner: Vec<u32>,
    pub far: Vec<u16>,
}
pub const NONE: u32 = u32::MAX;
impl Columns {
    /// Середина клетки в мире.
    pub fn spot(&self, at: (u16, u16), i: usize) -> V3 {
        [self.lo[0] + (at.0 as f32 + 0.5) * self.cell, self.hi[1] - (at.1 as f32 + 0.5) * self.cell, self.lo[2] + self.open.spans[i].y as f32 * self.tall]
    }
    pub fn places(&self) -> Vec<(u16, u16)> {
        let mut at = vec![(0, 0); self.open.spans.len()];
        for z in 0..self.open.height { for x in 0..self.open.width { for i in self.open.cell_at(x, z).index_range() { at[i] = (x, z) } } }
        at
    }
    /// Соседние клетки, в которые отсюда можно шагнуть.
    pub fn steps(&self, at: (u16, u16), i: usize) -> impl Iterator<Item = usize> + '_ {
        (0..4u8).filter_map(move |d| { let k = self.open.spans[i].con(d)?; let j = self.open.con_indices(at.0 as i32, at.1 as i32, d, k).2; self.open.areas[j].is_walkable().then_some(j) })
    }
    /// Клетка внутри квадрата внешней ячейки: полоса вокруг него нужна только для отступов.
    pub fn inner(&self, at: (u16, u16)) -> bool {
        let b = self.border;
        at.0 >= b && at.1 >= b && at.0 < self.open.width - b && at.1 < self.open.height - b
    }
    /// Разложить навмеш по клеткам.
    pub fn cover(&self, d: &Draft, climb: f32) -> Cover {
        let at = self.places();
        let n = at.len();
        let (mut owner, mut far, mut off) = (vec![NONE; n], vec![u16::MAX; n], vec![f32::MAX; n]);
        let reach = climb.max(self.tall * 4.0);
        let near: Vec<(usize, f32, u32)> = (0..d.faces.len()).into_par_iter().flat_map_iter(|f| {
            let mut out = vec![];
            let c = d.corners(f);
            let e = |k: usize, m: fn(f32, f32) -> f32| c.iter().map(|p| p[k]).reduce(m).unwrap();
            let col = |x: f32| ((x - self.lo[0]) / self.cell - 0.5).clamp(0.0, self.open.width as f32 - 1.0);
            let row = |y: f32| ((self.hi[1] - y) / self.cell - 0.5).clamp(0.0, self.open.height as f32 - 1.0);
            for z in row(e(1, f32::max)).floor() as u16..=row(e(1, f32::min)).ceil() as u16 {
                for x in col(e(0, f32::min)).floor() as u16..=col(e(0, f32::max)).ceil() as u16 {
                    let r = self.open.cell_at(x, z).index_range();
                    if r.is_empty() { continue }
                    let p = self.spot((x, z), r.start);
                    let Some(h) = height(c, p) else { continue };
                    let best = r.filter(|i| self.open.areas[*i].is_walkable()).map(|i| ((self.lo[2] + self.open.spans[i].y as f32 * self.tall - h).abs(), i)).min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((o, i)) = best.filter(|b| b.0 <= reach) { out.push((i, o, f as u32)) }
                }
            }
            out
        }).collect();
        for (i, o, f) in near { if o < off[i] { (off[i], owner[i], far[i]) = (o, f, 0) } }
        let mut todo: std::collections::VecDeque<usize> = (0..n).filter(|i| far[*i] == 0).collect();
        while let Some(i) = todo.pop_front() {
            for j in self.steps(at[i], i) {
                if far[j] == u16::MAX { (owner[j], far[j]) = (owner[i], far[i].saturating_add(1)); todo.push_back(j) }
            }
        }
        Cover { at, owner, far }
    }
}
/// Разрывы: по клеткам пройти можно, а куски навмеша не соединены, или навмеша на проходе нет вовсе.
pub fn torn(c: &Columns, d: &Draft, climb: f32, seeds: &[V3]) -> Vec<Flaw> {
    lost(c, d, climb, seeds).into_iter().map(|x| x.0).collect()
}
/// То же и клетки, на которых это случилось: по ним место строится заново.
pub(crate) fn lost(c: &Columns, d: &Draft, climb: f32, seeds: &[V3]) -> Vec<(Flaw, Vec<usize>)> {
    let v = c.cover(d, climb);
    let mut part = vec![0u32; d.faces.len()];
    d.parts().into_iter().enumerate().for_each(|(i, p)| p.into_iter().for_each(|f| part[f] = i as u32));
    let ok = |i: usize| c.open.areas[i].is_walkable() && c.inner(v.at[i]);
    // Места встречи двух кусков; из соседних оставляем самое узкое.
    let mut meet: FxHashMap<(u32, u32, i32, i32), (u32, usize, usize)> = FxHashMap::default();
    for i in (0..v.at.len()).filter(|i| ok(*i) && v.owner[*i] != NONE) {
        for j in c.steps(v.at[i], i).filter(|j| *j > i && ok(*j)) {
            let (a, b) = (part[v.owner[i] as usize], part[v.owner[j] as usize]);
            if a == b { continue }
            let w = v.far[i] as u32 + v.far[j] as u32;
            let k = (a.min(b), a.max(b), v.at[i].0 as i32 / 32, v.at[i].1 as i32 / 32);
            let e = meet.entry(k).or_insert((w, i, j));
            if w < e.0 { *e = (w, i, j) }
        }
    }
    let line = |f: usize, p: V3| {
        let q = d.corners(f);
        (0..3).map(|e| [q[e], q[(e + 1) % 3]]).min_by(|a, b| apart(p, *a).total_cmp(&apart(p, *b)))
    };
    let mut out: Vec<(Flaw, Vec<usize>)> = meet.values().map(|(w, i, j)| {
        let (a, b, at) = (v.owner[*i] as usize, v.owner[*j] as usize, c.spot(v.at[*i], *i));
        (Flaw { kind: Kind::Tear, tri: Some(a), other: Some(b), edge: line(a, at), at, text: tf!("пройти можно, а куски навмеша не соединены; между ними {:.0}", *w as f32 * c.cell) }, vec![*i, *j])
    }).collect();
    // Проход, на котором навмеша нет. Полоска у края — от сглаживания, её не считаем.
    const DEEP: u16 = 3;
    let mut seen = vec![false; v.at.len()];
    let mut start: FxHashSet<usize> = FxHashSet::default();
    for s in seeds { if let Some(i) = c.under(*s) { start.insert(i); } }
    for i in 0..v.at.len() {
        if seen[i] || !ok(i) || v.far[i] < DEEP { continue }
        seen[i] = true;
        let (mut p, mut k) = (vec![i], 0);
        while k < p.len() {
            for j in c.steps(v.at[p[k]], p[k]) { if !seen[j] && ok(j) && v.far[j] >= DEEP { seen[j] = true; p.push(j) } }
            k += 1;
        }
        let none = v.owner[i] == NONE;
        let area = p.len() as f32 * c.cell * c.cell;
        // Отдельный пятачок (сиденье, крышка стола) нужен навмешу, только если на нём есть где повернуться.
        if area < 32.0 * 64.0 || none && (area < 96.0 * 96.0 || !p.iter().any(|i| start.contains(i))) { continue }
        let deep = p.iter().copied().filter(|i| !none && v.far[*i] < u16::MAX).max_by_key(|i| v.far[*i]).unwrap_or(i);
        let at = c.spot(v.at[deep], deep);
        let f = (!none).then(|| v.owner[deep] as usize);
        out.push((Flaw { kind: Kind::Tear, tri: f, other: None, edge: f.and_then(|f| line(f, at)), at, text: tf!("пройти можно, а навмеша нет: пустое место {:.0}×{0:.0}", area.sqrt()) }, p));
    }
    out.sort_by(|(a, _), (b, _)| (a.tri, a.other).cmp(&(b.tri, b.other)).then(a.at[0].total_cmp(&b.at[0])).then(a.at[1].total_cmp(&b.at[1])));
    out
}
/// Разрыв, за которым следят после построения: места его треугольников, потому что номера меняются с каждой правкой.
#[derive(Clone, Debug, PartialEq)]
pub struct Tear {
    pub key: u64,
    pub flaw: Flaw,
    a: Option<V3>,
    b: Option<V3>,
}
/// Разрывы из итога построения.
pub fn tears(d: &Draft, flaws: &[Flaw]) -> Vec<Tear> {
    let mid = |t: Option<usize>| t.filter(|t| *t < d.faces.len()).map(|t| d.middle(t));
    flaws.iter().filter(|f| f.kind == Kind::Tear).map(|f| Tear { key: 0, flaw: f.clone(), a: mid(f.tri), b: mid(f.other) }).collect()
}
/// Какие разрывы остались в этих навмешах и какие у их треугольников номера теперь.
pub fn follow<D: std::ops::Deref<Target = Draft>>(v: Vec<Tear>, nets: &[(u64, D)]) -> Vec<Tear> {
    if v.is_empty() || nets.is_empty() { return vec![] }
    // Части всех навмешей; переход между частями их соединяет.
    let part: Vec<Vec<usize>> = nets.iter().map(|(_, d)| { let mut p = vec![0; d.faces.len()]; d.parts().into_iter().enumerate().for_each(|(i, v)| v.into_iter().for_each(|f| p[f] = i)); p }).collect();
    let mut up: FxHashMap<(usize, usize), (usize, usize)> = FxHashMap::default();
    fn top(up: &FxHashMap<(usize, usize), (usize, usize)>, mut x: (usize, usize)) -> (usize, usize) { while let Some(y) = up.get(&x) { x = *y } x }
    for (n, (_, d)) in nets.iter().enumerate() {
        for (i, o) in d.faces.iter().enumerate().flat_map(|(i, f)| f.out.iter().flatten().map(move |o| (i, o))) {
            let m = if o.own { Some(n) } else { nets.iter().position(|x| Some(x.0) == o.mesh) };
            if let Some((m, q)) = m.and_then(|m| Some((m, *part[m].get(o.tri as usize)?))) {
                let (a, b) = (top(&up, (n, part[n][i])), top(&up, (m, q)));
                if a != b { up.insert(a, b); }
            }
        }
    }
    let near = |p: V3, reach: f32| nets.iter().enumerate().filter_map(|(n, (_, d))| { let f = d.under(p)?; let z = (height(d.corners(f), p)? - p[2]).abs(); (z < reach).then_some((z, n, f)) }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| (x.1, x.2));
    v.into_iter().filter_map(|mut t| {
        let a = near(t.a?, 24.0)?;
        match t.b {
            Some(b) => {
                let b = near(b, 24.0)?;
                if top(&up, (a.0, part[a.0][a.1])) == top(&up, (b.0, part[b.0][b.1])) { return None }
                t.flaw.other = Some(b.1);
            }
            None => if near(t.flaw.at, 48.0).is_some() { return None },
        }
        (t.key, t.flaw.tri) = (nets[a.0].0, Some(a.1));
        Some(t)
    }).collect()
}
/// Расстояние сверху от точки до отрезка.
fn apart(p: V3, l: [V3; 2]) -> f32 {
    let d = [l[1][0] - l[0][0], l[1][1] - l[0][1]];
    let w = [p[0] - l[0][0], p[1] - l[0][1]];
    let k = ((w[0] * d[0] + w[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
    (w[0] - d[0] * k).hypot(w[1] - d[1] * k)
}
impl Columns {
    /// Проходимая клетка под точкой: где стоит тот, кто здесь появится.
    pub fn under(&self, p: V3) -> Option<usize> {
        let (x, z) = (((p[0] - self.lo[0]) / self.cell).floor(), ((self.hi[1] - p[1]) / self.cell).floor());
        let mut best: Option<(f32, usize)> = None;
        for dz in -4..=4 { for dx in -4..=4 {
            let (x, z) = (x as i32 + dx, z as i32 + dz);
            if x < 0 || z < 0 || x >= self.open.width as i32 || z >= self.open.height as i32 { continue }
            for i in self.open.cell_at(x as u16, z as u16).index_range().filter(|i| self.open.areas[*i].is_walkable()) {
                let q = self.spot((x as u16, z as u16), i);
                let up = (q[2] - p[2]).abs();
                let far = (q[0] - p[0]).hypot(q[1] - p[1]) + up;
                if up < 96.0 && best.is_none_or(|b| far < b.0) { best = Some((far, i)) }
            }
        } }
        best.map(|b| b.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grow::{columns, Recipe, Terrain};
    use crate::nav::{Face, Tri};
    const ME: u64 = 7;
    /// Сетка `w` × `h` квадратов со стороной 100.
    fn sheet(w: usize, h: usize, x: f32) -> Draft {
        let mut d = Draft::new(Home::Cell(Some(1)));
        for j in 0..=h { for i in 0..=w { d.add_vertex([x + i as f32 * 100.0, j as f32 * 100.0, 0.0]).unwrap(); } }
        for j in 0..h { for i in 0..w {
            let a = (j * (w + 1) + i) as u16;
            let b = a + w as u16 + 1;
            d.add_face([a, a + 1, b + 1]).unwrap();
            d.add_face([a, b + 1, b]).unwrap();
        } }
        d
    }
    fn kinds(v: &[Flaw]) -> Vec<Kind> { v.iter().map(|f| f.kind).collect() }
    #[test]
    fn a_whole_navmesh_has_nothing_to_report() {
        let d = sheet(5, 4, 0.0);
        assert_eq!(d.gaps(), []);
        assert_eq!(d.finish(ME).0.faults(), []);
    }
    #[test]
    fn broken_numbers_are_found_with_the_triangle_and_the_place() {
        let good = sheet(3, 1, 0.0).finish(ME).0;
        let far = good.tris.len() as i16;
        // Сосед за пределами списка.
        let mut n = good.clone();
        let (t, e) = (0..6).flat_map(|t| (0..3).map(move |e| (t, e))).find(|(t, e)| n.tris[*t].edge[*e] >= 0).unwrap();
        n.tris[t].edge[e] = far;
        let v = n.faults();
        assert_eq!((v[0].kind, v[0].tri), (Kind::Index, Some(t)));
        assert!(v[0].edge.is_some() && v[0].line().contains(&format!("№{t}")) && v[0].line().contains("сосед 6"), "{}", v[0].line());
        // Угол на несуществующую точку, дверь и решётка на несуществующие треугольники.
        let mut n = good.clone();
        n.tris[2] = Tri { v: [0, 1, 999], ..n.tris[2] };
        n.doors.push(crate::nav::Door { tri: 77, crc: 0, door: None });
        n.cells[0].push(-3);
        assert_eq!(n.faults().iter().filter(|f| f.kind == Kind::Index).count(), 3);
        // Переход, которого нет в списке переходов.
        let mut n = good.clone();
        n.tris[1].flags |= flag::LINK[0];
        n.tris[1].edge[0] = 4;
        assert!(n.faults().iter().any(|f| f.kind == Kind::Index && f.tri == Some(1)));
    }
    #[test]
    fn a_link_must_be_answered() {
        let good = sheet(3, 1, 0.0).finish(ME).0;
        let (t, e, o) = (0..6).flat_map(|t| (0..3).map(move |e| (t, e))).find_map(|(t, e)| (good.tris[t].edge[e] >= 0).then_some((t, e, good.tris[t].edge[e] as usize))).unwrap();
        // Одна сторона забыла о соседе.
        let mut n = good.clone();
        n.tris[t].edge[e] = -1;
        let v = n.faults();
        assert_eq!(kinds(&v), [Kind::Link, Kind::Link]);
        assert!(v.iter().any(|f| (f.tri, f.other) == (Some(t), Some(o))) && v.iter().any(|f| (f.tri, f.other) == (Some(o), Some(t))));
        // Сосед указан не тот.
        let mut n = good.clone();
        n.tris[t].edge[e] = (0..6).find(|x| *x != t && *x != o && !n.tris[*x].v.iter().filter(|v| n.tris[t].v.contains(v)).count().ge(&2)).unwrap() as i16;
        assert!(n.faults().iter().any(|f| f.tri == Some(t) && f.text.contains("не касается")));
    }
    #[test]
    fn sides_lying_together_without_common_points_are_a_gap() {
        // Два листа вплотную, но точки у каждого свои.
        let mut d = sheet(2, 2, 0.0);
        d.absorb(&sheet(2, 2, 200.0)).unwrap();
        let v = d.gaps();
        assert_eq!(kinds(&v), [Kind::Gap; 2]);
        assert!(v.iter().all(|f| (f.at[0] - 200.0).abs() < 0.1 && f.tri.unwrap() < 8 && f.other.unwrap() >= 8), "{v:?}");
        // Щель уже шага видна, а проём пошире — уже не ошибка сетки.
        for (x, n) in [(206.0, 2), (230.0, 0)] {
            let mut d = sheet(2, 2, 0.0);
            d.absorb(&sheet(2, 2, x)).unwrap();
            assert_eq!(d.gaps().len(), n, "{x}");
        }
        // Другой этаж не соединяют.
        let mut d = sheet(2, 2, 0.0);
        let mut up = sheet(2, 2, 200.0);
        up.verts.iter_mut().for_each(|v| v[2] = 90.0);
        d.absorb(&up).unwrap();
        assert_eq!(d.gaps(), []);
    }
    #[test]
    fn a_point_in_the_middle_of_a_side_is_found() {
        // Сторона одного треугольника против двух сторон соседей.
        let mut d = Draft::new(Home::Cell(None));
        for p in [[0.0, 0.0], [200.0, 0.0], [100.0, 0.0], [100.0, 90.0], [0.0, -90.0], [200.0, -90.0]] { d.add_vertex([p[0], p[1], 0.0]).unwrap(); }
        for v in [[0u16, 1, 3], [4, 2, 0], [5, 1, 2], [4, 5, 2]] { d.faces.push(Face { v, ..Default::default() }) }
        let v = d.gaps();
        assert_eq!(v.iter().filter(|f| f.kind == Kind::Gap && (f.tri == Some(0) || f.other == Some(0))).count(), 2, "{v:?}");
    }
    #[test]
    fn turned_and_flat_triangles_are_named() {
        let mut d = sheet(2, 1, 0.0);
        d.faces[1].v.swap(0, 1);
        let v = d.add_vertex([50.0, 0.0, 0.0]).unwrap();
        d.faces.push(Face { v: [0, v, 1], ..Default::default() });
        let v: Vec<Flaw> = d.gaps().into_iter().filter(|f| f.kind == Kind::Shape).collect();
        assert_eq!(v.iter().map(|f| f.tri.unwrap()).collect::<Vec<_>>(), [1, 4]);
    }
    #[test]
    fn neighbouring_cells_must_meet() {
        let at = |x: f32, g: i16| { let mut d = sheet(3, 2, x); d.home = Home::World(5, (g, 0)); d };
        let (a, b) = (at(CELL - 300.0, 0), at(CELL, 1));
        // Навмеши сходятся на границе, но переходов нет.
        let v = a.loose_border(std::slice::from_ref(&b));
        assert_eq!(kinds(&v), [Kind::Border; 2]);
        assert!(v.iter().all(|f| (f.at[0] - CELL).abs() < 0.1));
        // Соседа нет — и ошибки нет.
        assert_eq!(a.loose_border(&[]), []);
        // Навмеш залез на чужое место.
        let mut far = a.clone();
        far.verts.iter_mut().filter(|v| v[0] == CELL).for_each(|v| v[0] += 60.0);
        let v = far.loose_border(&[]);
        assert!(!v.is_empty() && v.iter().all(|f| f.kind == Kind::Border && f.tri.is_some() && f.text.contains("на 60")), "{v:?}");
        // С переходами жаловаться не на что.
        let mut a = a;
        for ((f, e), (g, _)) in crate::nav::seams(&a.clone(), &b) { a.faces[f].out[e] = Some(crate::nav::Out { kind: 0, mesh: Some(9), tri: g as i16, own: false }) }
        assert_eq!(a.loose_border(&[b]), []);
    }
    #[test]
    fn tears_are_seen_against_the_floor() {
        let mut t = Terrain::default();
        t.add(&[[0.0, 0.0, 0.0], [800.0, 0.0, 0.0], [800.0, 400.0, 0.0], [0.0, 400.0, 0.0]], &[[0, 1, 2], [0, 2, 3]]);
        t.seeds.push([50.0, 200.0, 0.0]);
        let c = columns(&t, &Recipe { ledge: false, radius: 0.0, ..Default::default() }, None).unwrap();
        assert_eq!(torn(&c, &sheet(8, 4, 0.0), 36.0, &t.seeds), []);
        // Разрезанный пополам навмеш: пол целый, значит, это разрыв.
        let mut d = sheet(4, 4, 0.0);
        d.absorb(&sheet(4, 4, 400.0)).unwrap();
        let v = torn(&c, &d, 36.0, &t.seeds);
        assert!(!v.is_empty() && v.iter().all(|f| f.kind == Kind::Tear && (f.at[0] - 400.0).abs() < 20.0 && f.other.is_some()), "{v:?}");
        // Дыра в середине.
        let mut d = sheet(8, 4, 0.0);
        let hole: Vec<usize> = (0..d.faces.len()).filter(|f| { let m = d.middle(*f); (300.0..500.0).contains(&m[0]) && (100.0..300.0).contains(&m[1]) }).collect();
        d.remove_faces(&hole);
        let v = torn(&c, &d, 36.0, &t.seeds);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].other.is_none() && (v[0].at[0] - 400.0).abs() < 60.0 && (v[0].at[1] - 200.0).abs() < 60.0, "{v:?}");
        // Дыру закрыли — жаловаться больше не на что.
        let list = tears(&d, &v);
        assert_eq!(follow(list.clone(), &[(3, &d)]).len(), 1);
        assert_eq!(follow(list, &[(3, &sheet(8, 4, 0.0))]), []);
    }
    #[test]
    fn a_tear_is_followed_until_it_is_closed() {
        let mut t = Terrain::default();
        t.add(&[[0.0, 0.0, 0.0], [800.0, 0.0, 0.0], [800.0, 400.0, 0.0], [0.0, 400.0, 0.0]], &[[0, 1, 2], [0, 2, 3]]);
        let c = columns(&t, &Recipe { ledge: false, radius: 0.0, ..Default::default() }, None).unwrap();
        let (mut one, mut two) = (sheet(4, 4, 0.0), sheet(4, 4, 400.0));
        let mut d = one.clone();
        d.absorb(&two).unwrap();
        let list = tears(&d, &torn(&c, &d, 36.0, &[]));
        assert!(!list.is_empty());
        // Половины разошлись по разным навмешам: номера новые, место прежнее.
        let v = follow(list.clone(), &[(10, &one), (11, &two)]);
        assert_eq!(v.len(), list.len());
        for x in &v {
            assert!((x.key == 10) != (x.key == 11) && x.flaw.tri.unwrap() < 32 && x.flaw.other.unwrap() < 32);
            assert!((x.flaw.at[0] - 400.0).abs() < 20.0);
        }
        // Соединили переходом.
        for ((f, e), (g, h)) in crate::nav::seams(&one.clone(), &two.clone()) {
            one.faces[f].out[e] = Some(crate::nav::Out { kind: 0, mesh: Some(11), tri: g as i16, own: false });
            two.faces[g].out[h] = Some(crate::nav::Out { kind: 0, mesh: Some(10), tri: f as i16, own: false });
        }
        assert_eq!(follow(list, &[(10, &one), (11, &two)]), []);
    }
}
