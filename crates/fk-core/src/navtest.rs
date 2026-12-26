//! Пробы поведения NPC на навмеше: где он спрячется, куда побежит, что увидит. В CK это меню NavMesh: Cover, Flee, Hide,
//! Dodge, LOS, ClosePoint и Safe Straight Line Test.
//!
//! Cover, Flee и LOS описаны в вики CK. Остальные сделаны по смыслу названия: как их считает CK, неизвестно.
use crate::cover;
use crate::nav::{flag, height, turn, Draft};
use crate::navpath::{Path, Stop, Walker};
use crate::session::{Key, Session};
use anyhow::{Context, Result};
use rustc_hash::FxHashMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

type V3 = [f32; 3];
type Face = (Key, usize);
/// Что лежит на луче: расстояние до первой преграды не дальше указанного.
pub type Ray<'a> = dyn Fn(V3, V3, f32) -> Option<f32> + Sync + 'a;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Trial {
    #[default]
    Path,
    Cover,
    Flee,
    Hide,
    Dodge,
    Sight,
    Near,
    Straight,
}
impl Trial {
    pub const ALL: [Trial; 8] = [Trial::Path, Trial::Cover, Trial::Flee, Trial::Hide, Trial::Dodge, Trial::Sight, Trial::Near, Trial::Straight];
    pub fn title(self) -> &'static str {
        match self {
            Trial::Path => t!("Дойти"),
            Trial::Cover => t!("Укрыться"),
            Trial::Flee => t!("Убежать"),
            Trial::Hide => t!("Скрыться из виду"),
            Trial::Dodge => t!("Отскочить"),
            Trial::Sight => t!("Что видно"),
            Trial::Near => t!("Ближайшая точка"),
            Trial::Straight => t!("Пройти по прямой"),
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Trial::Path => t!("Дойдёт ли NPC от начала до конца"),
            Trial::Cover => t!("Ближайшее укрытие, стена которого стоит между NPC и врагом. Укрытия нужно сначала найти: Построить → Найти укрытия"),
            Trial::Flee => t!("Куда NPC убежит от врага на заданное расстояние, не приближаясь к нему"),
            Trial::Hide => t!("Ближайшее место, которого враг не видит"),
            Trial::Dodge => t!("Есть ли куда отскочить в сторону от врага: влево и вправо"),
            Trial::Sight => t!("Зелёные треугольники видны из начала, красные — нет"),
            Trial::Near => t!("Ближайшая к отмеченному месту точка навмеша"),
            Trial::Straight => t!("Можно ли пройти от начала до конца по прямой, не сойдя с навмеша"),
        }
    }
    /// Нужны ли столкновения сцены: по навмешу одному не узнать, что закрывает обзор.
    pub fn sees(self) -> bool {
        matches!(self, Trial::Hide | Trial::Sight)
    }
    pub fn needs_end(self) -> bool {
        self != Trial::Near && self != Trial::Sight
    }
}
/// Итог пробы.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Куда NPC придёт и каким путём.
    pub path: Option<Path>,
    pub good: bool,
    pub said: String,
    /// Стороны и отрезки, которые подошли (`true`) и не подошли.
    pub lines: Vec<(V3, V3, bool)>,
    /// Раскрашенные треугольники.
    pub faces: Vec<([V3; 3], bool)>,
}
/// Рост стоящего и присевшего: с этой высоты смотрят и на эту высоту видят.
const EYES: f32 = 112.0;
const LOW: f32 = 40.0;

fn dist(a: V3, b: V3) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}
fn flat(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}
fn over(p: V3, z: f32) -> V3 {
    [p[0], p[1], p[2] + z]
}
/// Видно ли одну точку из другой.
fn clear(ray: &Ray, a: V3, b: V3) -> bool {
    let l = dist(a, b);
    if l < 1.0 { return true }
    ray(a, std::array::from_fn(|i| (b[i] - a[i]) / l), l - 2.0).is_none()
}

/// Навмеш и соседи его треугольников.
struct Net {
    d: Draft,
    beyond: Vec<[Option<usize>; 3]>,
}
/// Навмеши, которые понадобились, и всё, до чего NPC может дойти.
struct Flood {
    navs: FxHashMap<Key, Net>,
    cost: FxHashMap<Face, f32>,
}
impl Flood {
    /// Обойти доступное от начала; `price` — во сколько раз дороже идти через это место.
    fn new(s: &Session, from: Stop, w: Walker, most: f32, price: impl Fn(V3) -> f32) -> Result<Flood> {
        let mut f = Flood { navs: FxHashMap::default(), cost: FxHashMap::default() };
        f.open(s, from.nav).filter(|d| from.tri < d.faces.len()).context(t!("начало пути не на навмеше"))?;
        let mut done: FxHashMap<Face, ()> = FxHashMap::default();
        let mut todo = BinaryHeap::from([Reverse((0u64, (from.nav, from.tri)))]);
        let mut at: FxHashMap<Face, V3> = FxHashMap::from_iter([((from.nav, from.tri), from.at)]);
        f.cost.insert((from.nav, from.tri), 0.0);
        while let Some(Reverse((_, me))) = todo.pop() {
            if done.insert(me, ()).is_some() || done.len() > 60_000 { continue }
            let (c, p) = (f.cost[&me], at[&me]);
            for to in f.near(s, me) {
                let Some(d) = f.open(s, to.0) else { continue };
                let Some(x) = d.faces.get(to.1) else { continue };
                if w.large && x.flags & flag::NO_LARGE != 0 || w.dry && x.flags & flag::WATER != 0 { continue }
                let q = d.middle(to.1);
                let n = c + dist(p, q) * price(q);
                if n <= most && f.cost.get(&to).is_none_or(|o| n < *o - 0.01) {
                    f.cost.insert(to, n);
                    at.insert(to, q);
                    todo.push(Reverse(((n * 16.0) as u64, to)));
                }
            }
        }
        Ok(f)
    }
    fn open(&mut self, s: &Session, k: Key) -> Option<&Draft> {
        if !self.navs.contains_key(&k) {
            let d = s.draft(k).ok()?;
            self.navs.insert(k, Net { beyond: d.beyond(), d });
        }
        self.navs.get(&k).map(|n| &n.d)
    }
    /// Соседние треугольники: по общим сторонам и по переходам в другие навмеши. Прыжки и двери — не бегство.
    fn near(&self, _: &Session, me: Face) -> Vec<Face> {
        let n = &self.navs[&me.0];
        let f = &n.d.faces[me.1];
        let mut v: Vec<Face> = f.out.iter().flatten().filter(|o| o.kind == crate::nav::link::PORTAL && o.tri >= 0).filter_map(|o| Some((if o.own { me.0 } else { o.mesh? }, o.tri as usize))).collect();
        v.extend(n.beyond[me.1].iter().flatten().map(|t| (me.0, *t)));
        v
    }
    fn middle(&self, f: Face) -> V3 {
        self.navs[&f.0].d.middle(f.1)
    }
    fn stop(&self, f: Face) -> Stop {
        Stop { nav: f.0, tri: f.1, at: self.middle(f) }
    }
}

impl Session {
    /// Выполнить пробу. `ray` читает столкновения сцены; без него преграды взгляду неизвестны. `far` — расстояние бегства
    /// или поиска.
    pub fn try_nav(&self, what: Trial, a: Stop, b: Option<Stop>, w: Walker, far: f32, ray: Option<&Ray>) -> Result<Found> {
        let open: &Ray = &|_, _, _| None;
        let see = ray.unwrap_or(open);
        let foe = || b.context(t!("поставьте вторую точку"));
        match what {
            Trial::Path => {
                let p = self.find_path(a, foe()?, w)?;
                Ok(Found { good: p.whole, path: Some(p), ..Default::default() })
            }
            Trial::Cover => self.try_cover(a, foe()?, w, far),
            Trial::Flee => self.try_flee(a, foe()?, w, far),
            Trial::Hide => self.try_hide(a, foe()?, w, far, see),
            Trial::Dodge => self.try_dodge(a, foe()?, w),
            Trial::Sight => self.try_sight(a, b, w, far, see),
            Trial::Near => self.try_near(a),
            Trial::Straight => self.try_straight(a, foe()?, w),
        }
    }
    fn go(&self, a: Stop, to: Stop, w: Walker) -> Option<Path> {
        self.find_path(a, to, w).ok()
    }
    fn try_cover(&self, a: Stop, foe: Stop, w: Walker, far: f32) -> Result<Found> {
        let f = Flood::new(self, a, w, far, |_| 1.0)?;
        let mut all: Vec<(f32, Face, V3, V3)> = vec![];
        let mut lines = vec![];
        for (face, cost) in &f.cost {
            let d = &f.navs[&face.0].d;
            let c = d.corners(face.1);
            for e in 0..2 {
                if cover::get(&d.faces[face.1], e).0 < cover::LEAST { continue }
                let (p, q) = (c[e], c[(e + 1) % 3]);
                let m: V3 = std::array::from_fn(|i| (p[i] + q[i]) / 2.0);
                // Стена стоит снаружи стороны. Она закрывает, если враг — по ту сторону.
                let out = [q[1] - p[1], p[0] - q[0]];
                let to = [foe.at[0] - m[0], foe.at[1] - m[1]];
                let k = (out[0] * to[0] + out[1] * to[1]) / ((out[0].powi(2) + out[1].powi(2)).sqrt() * (to[0].powi(2) + to[1].powi(2)).sqrt()).max(1e-3);
                lines.push((p, q, k > 0.5));
                if k > 0.5 { all.push((*cost, *face, p, q)) }
            }
        }
        lines.sort_by(|a, b| (a.2, a.0.map(f32::to_bits), a.1.map(f32::to_bits)).cmp(&(b.2, b.0.map(f32::to_bits), b.1.map(f32::to_bits))));
        let best = all.iter().min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Ok(match best {
            Some((_, face, p, q)) => {
                let to = Stop { at: std::array::from_fn(|i| (p[i] + q[i]) / 2.0), ..f.stop(*face) };
                let path = self.go(a, to, w);
                Found { good: true, said: tf!("Укрытий от врага рядом: {}. До ближайшего {:.0} единиц", all.len(), path.as_ref().map_or(0.0, |p| p.length)), path, lines, faces: vec![] }
            }
            None if lines.is_empty() => Found { said: t!("Рядом нет ни одного укрытия").into(), ..Default::default() },
            None => Found { said: tf!("Укрытий рядом {}, но от этого врага ни одно не закрывает", lines.len()), lines, ..Default::default() },
        })
    }
    fn try_flee(&self, a: Stop, foe: Stop, w: Walker, far: f32) -> Result<Found> {
        // Идти мимо врага тем дороже, чем ближе к нему.
        let f = Flood::new(self, a, w, far * 12.0, |p| 1.0 + 6.0 * (1.0 - flat(p, foe.at) / 700.0).max(0.0))?;
        let away = f.cost.iter().filter(|(k, _)| flat(f.middle(**k), foe.at) >= far).min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)));
        let most = f.cost.keys().map(|k| (flat(f.middle(*k), foe.at), *k)).max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Ok(match (away, most) {
            (Some((k, _)), _) => { let p = self.go(a, f.stop(*k), w); Found { good: true, said: tf!("Убежит: путь {:.0} единиц, от врага {:.0}", p.as_ref().map_or(0.0, |p| p.length), flat(f.middle(*k), foe.at)), path: p, ..Default::default() } }
            (None, Some((l, k))) => Found { said: tf!("Убежать на {far:.0} некуда: дальше всего от врага {l:.0}"), path: self.go(a, f.stop(k), w), ..Default::default() },
            _ => Found { said: t!("Идти некуда").into(), ..Default::default() },
        })
    }
    fn try_hide(&self, a: Stop, foe: Stop, w: Walker, far: f32, ray: &Ray) -> Result<Found> {
        let f = Flood::new(self, a, w, far, |_| 1.0)?;
        let mut all: Vec<(&Face, &f32)> = f.cost.iter().collect();
        all.sort_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)));
        let eyes = over(foe.at, EYES);
        // Скрыт тот, у кого не видно ни головы, ни пояса.
        let hidden = |p: V3| !clear(ray, eyes, over(p, EYES)) && !clear(ray, eyes, over(p, LOW));
        if hidden(a.at) { return Ok(Found { good: true, said: t!("Враг и так не видит NPC").into(), ..Default::default() }) }
        let mut faces = vec![];
        for (k, _) in all {
            let c = f.navs[&k.0].d.corners(k.1);
            let ok = hidden(f.middle(*k));
            faces.push((c, ok));
            if ok { let p = self.go(a, f.stop(*k), w); return Ok(Found { good: true, said: tf!("Скроется: путь {:.0} единиц", p.as_ref().map_or(0.0, |p| p.length)), path: p, faces, lines: vec![] }) }
        }
        Ok(Found { said: tf!("Ближе {far:.0} единиц скрыться негде"), faces, ..Default::default() })
    }
    fn try_dodge(&self, a: Stop, foe: Stop, w: Walker) -> Result<Found> {
        const LEAP: f32 = 200.0;
        let l = flat(a.at, foe.at).max(1.0);
        let d = [(foe.at[0] - a.at[0]) / l, (foe.at[1] - a.at[1]) / l];
        let mut lines = vec![];
        let mut good = vec![];
        // Лицом к врагу: влево — против часовой стрелки.
        for (s, name) in [(1.0, t!("влево")), (-1.0, t!("вправо"))] {
            let to = [a.at[0] - d[1] * LEAP * s, a.at[1] + d[0] * LEAP * s, a.at[2]];
            let (end, ok) = self.walk(a, to, w)?;
            lines.push((a.at, end, ok));
            if ok { good.push(name) }
        }
        Ok(Found { good: !good.is_empty(), said: if good.is_empty() { t!("Отскочить некуда").into() } else { tf!("Отскочит: {}", good.join(", ")) }, lines, ..Default::default() })
    }
    fn try_sight(&self, a: Stop, b: Option<Stop>, w: Walker, far: f32, ray: &Ray) -> Result<Found> {
        let f = Flood::new(self, a, w, far, |_| 1.0)?;
        let eyes = over(a.at, EYES);
        let mut keys: Vec<Face> = f.cost.keys().copied().collect();
        keys.sort_unstable();
        let faces: Vec<([V3; 3], bool)> = keys.iter().map(|k| (f.navs[&k.0].d.corners(k.1), { let m = f.middle(*k); clear(ray, eyes, over(m, EYES)) || clear(ray, eyes, over(m, LOW)) })).collect();
        let n = faces.iter().filter(|x| x.1).count();
        let end = b.map(|b| clear(ray, eyes, over(b.at, EYES)));
        let said = tf!("Видно треугольников: {n} из {}{}", faces.len(), match end { Some(true) => t!(". Вторая точка видна"), Some(false) => t!(". Вторая точка не видна"), None => "" });
        Ok(Found { good: end.unwrap_or(n > 0), said, lines: b.map(|b| (eyes, over(b.at, EYES), end == Some(true))).into_iter().collect(), faces, path: None })
    }
    fn try_near(&self, a: Stop) -> Result<Found> {
        let (cell, _) = self.parent(a.nav).context(t!("у навмеша нет ячейки"))?;
        let navs: Vec<Key> = self.navs_in(cell).into_iter().chain(self.navs_around(cell)).collect();
        let best = navs.iter().filter_map(|k| { let d = self.draft(*k).ok()?; (0..d.faces.len()).map(|t| { let p = closest(d.corners(t), a.at); (dist(p, a.at), p) }).min_by(|a, b| a.0.total_cmp(&b.0)) }).min_by(|a, b| a.0.total_cmp(&b.0)).context(t!("в ячейке нет навмеша"))?;
        Ok(Found { good: true, said: tf!("До навмеша {:.0} единиц", best.0), lines: vec![(a.at, best.1, true)], ..Default::default() })
    }
    fn try_straight(&self, a: Stop, b: Stop, w: Walker) -> Result<Found> {
        let (end, ok) = self.walk(a, b.at, w)?;
        let all = flat(a.at, b.at);
        Ok(Found { good: ok, said: if ok { tf!("Пройдёт по прямой: {all:.0} единиц") } else { tf!("По прямой пройдёт {:.0} из {all:.0} единиц", flat(a.at, end)) }, lines: if ok { vec![(a.at, end, true)] } else { vec![(a.at, end, true), (end, b.at, false)] }, ..Default::default() })
    }
    /// Идти по прямой, пока под ногами навмеш. Возвращает место, где он кончился, и дошёл ли до конца.
    fn walk(&self, a: Stop, to: V3, w: Walker) -> Result<(V3, bool)> {
        let mut f = Flood { navs: FxHashMap::default(), cost: FxHashMap::default() };
        f.open(self, a.nav).filter(|d| a.tri < d.faces.len()).context(t!("начало пути не на навмеше"))?;
        let (mut me, mut at) = ((a.nav, a.tri), a.at);
        let all = flat(a.at, to).max(1e-3);
        for _ in 0..10_000 {
            let n = &f.navs[&me.0];
            let d = &n.d;
            let c = d.corners(me.1);
            if let Some(z) = height(c, to) { return Ok(([to[0], to[1], z], true)) }
            // Сторона, через которую прямая выходит из треугольника.
            let side = |p: V3| turn([a.at[0], a.at[1], 0.0], [to[0], to[1], 0.0], p);
            let along = |p: V3| ((p[0] - a.at[0]) * (to[0] - a.at[0]) + (p[1] - a.at[1]) * (to[1] - a.at[1])) / all;
            let Some((e, exit)) = (0..3).filter_map(|e| {
                let (p, q) = (c[e], c[(e + 1) % 3]);
                let (s, t) = (side(p), side(q));
                // Навмеш обходится против часовой стрелки: наружу прямая выходит там, где начало стороны справа.
                (s <= 0.0 && t >= 0.0 && s != t).then(|| (e, std::array::from_fn::<f32, 3, _>(|i| p[i] + (q[i] - p[i]) * s / (s - t))))
            }).max_by(|a, b| along(a.1).total_cmp(&along(b.1))) else { return Ok((at, false)) };
            at = exit;
            let next = match d.faces[me.1].out[e] {
                Some(o) if o.kind == crate::nav::link::PORTAL && o.tri >= 0 => Some((if o.own { me.0 } else { match o.mesh { Some(m) => m, None => return Ok((at, false)) } }, o.tri as usize)),
                Some(_) => None,
                None => n.beyond[me.1][e].map(|t| (me.0, t)),
            };
            let Some(n) = next else { return Ok((at, false)) };
            let Some(x) = f.open(self, n.0).and_then(|d| d.faces.get(n.1)) else { return Ok((at, false)) };
            if w.large && x.flags & flag::NO_LARGE != 0 || w.dry && x.flags & flag::WATER != 0 { return Ok((at, false)) }
            me = n;
        }
        Ok((at, false))
    }
}
/// Ближайшая к точке точка треугольника.
fn closest(c: [V3; 3], p: V3) -> V3 {
    if let Some(z) = height(c, p) { return [p[0], p[1], z] }
    (0..3).map(|e| {
        let (a, b) = (c[e], c[(e + 1) % 3]);
        let d: V3 = std::array::from_fn(|i| b[i] - a[i]);
        let l: f32 = d.iter().map(|x| x * x).sum();
        let k = if l < 1e-6 { 0.0 } else { ((0..3).map(|i| (p[i] - a[i]) * d[i]).sum::<f32>() / l).clamp(0.0, 1.0) };
        std::array::from_fn(|i| a[i] + d[i] * k)
    }).min_by(|a, b| dist(*a, p).total_cmp(&dist(*b, p))).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Home;
    use crate::place::Site;
    use crate::session::ActiveSpec;
    /// Пол из клеток по 100 единиц; `gone` — клетки без пола.
    fn floor(n: u16, gone: &[(u16, u16)]) -> Draft {
        let mut d = Draft::new(Home::Cell(None));
        for y in 0..=n { for x in 0..=n { d.add_vertex([x as f32 * 100.0, y as f32 * 100.0, 0.0]).unwrap(); } }
        let v = |x: u16, y: u16| y * (n + 1) + x;
        for y in 0..n { for x in 0..n {
            if gone.contains(&(x, y)) { continue }
            d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)]).unwrap();
            d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)]).unwrap();
        } }
        d
    }
    struct Room { _t: tempfile::TempDir, s: Session, cell: Key, nav: Key }
    fn room(d: &Draft) -> Room {
        let t = tempfile::tempdir().unwrap();
        let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
        let cell = s.create_cell("Room").unwrap();
        let nav = s.create_nav(Site::Cell(cell), d).unwrap();
        Room { _t: t, s, cell, nav }
    }
    impl Room {
        fn at(&self, x: f32, y: f32) -> Stop { self.s.stop_at(self.cell, [x, y, 0.0]).unwrap() }
        fn go(&self, t: Trial, a: Stop, b: Stop, far: f32, ray: Option<&Ray>) -> Found { self.s.try_nav(t, a, Some(b), Walker::default(), far, ray).unwrap() }
    }
    /// Стена вдоль Y на x = 500 от y0 до y1, высотой 200.
    fn wall(y0: f32, y1: f32) -> impl Fn(V3, V3, f32) -> Option<f32> + Sync {
        move |o, d, far| {
            let t = (500.0 - o[0]) / d[0];
            let (y, z) = (o[1] + d[1] * t, o[2] + d[2] * t);
            (t > 0.0 && t <= far && y >= y0 && y <= y1 && z <= 200.0).then_some(t)
        }
    }
    #[test]
    fn cover_must_stand_between() {
        let mut d = floor(10, &[(5, 4), (5, 5)]);
        // Стена в провале: укрытия со стороны x = 500, смотрящие на восток, и x = 600, смотрящие на запад.
        for (f, e) in d.rim() {
            let c = d.corners(f);
            let (p, q) = (c[e], c[(e + 1) % 3]);
            if p[0] == q[0] && (p[0] == 500.0 || p[0] == 600.0) && p[1].min(q[1]) >= 400.0 && p[1].max(q[1]) <= 600.0 { cover::set(&mut d.faces[f], e, 8, 0); }
        }
        let r = room(&d);
        assert!(r.s.nav(r.nav).unwrap().cover.len() >= 2);
        let (me, foe) = (r.at(150.0, 450.0), r.at(950.0, 550.0));
        let x = r.go(Trial::Cover, me, foe, 2000.0, None);
        assert!(x.good, "{x:?}");
        let end = *x.path.as_ref().unwrap().legs.last().unwrap().last().unwrap();
        assert!((end[0] - 500.0).abs() < 1.0 && (400.0..=600.0).contains(&end[1]), "встал с западной стороны: {end:?}");
        assert!(x.lines.iter().any(|l| l.2) && x.lines.iter().any(|l| !l.2), "другая сторона не закрывает");
        // Враг с запада: тогда нужна восточная сторона.
        let end = *r.go(Trial::Cover, r.at(450.0, 350.0), r.at(50.0, 450.0), 3000.0, None).path.unwrap().legs[0].last().unwrap();
        assert!((end[0] - 600.0).abs() < 1.0, "{end:?}");
        assert!(!r.go(Trial::Cover, me, r.at(550.0, 950.0), 2000.0, None).good, "сбоку стена не помогает");
        assert!(!r.go(Trial::Cover, me, foe, 100.0, None).good, "слишком далеко");
    }
    #[test]
    fn fleeing_keeps_away_from_the_enemy() {
        // Коридор в две клетки с тупиком на западе; враг стоит на пути к выходу.
        let r = room(&floor(20, &(0..20).flat_map(|x| (2..20).map(move |y| (x, y))).collect::<Vec<_>>()));
        let x = r.go(Trial::Flee, r.at(850.0, 50.0), r.at(650.0, 150.0), 1000.0, None);
        let end = *x.path.as_ref().unwrap().legs[0].last().unwrap();
        assert!(x.good && end[0] > 1600.0, "{end:?}");
        let x = r.go(Trial::Flee, r.at(850.0, 50.0), r.at(1050.0, 150.0), 3000.0, None);
        assert!(!x.good && x.path.is_some(), "так далеко не убежать, но дальше всего — видно куда");
    }
    #[test]
    fn walls_hide_and_block_the_view() {
        let r = room(&floor(10, &[]));
        let w = wall(300.0, 700.0);
        let (me, foe) = (r.at(450.0, 850.0), r.at(950.0, 500.0));
        let x = r.go(Trial::Hide, me, foe, 3000.0, Some(&w));
        let end = *x.path.as_ref().unwrap().legs[0].last().unwrap();
        assert!(x.good && end[0] < 500.0 && end[1] < 850.0, "{end:?}");
        assert!(r.go(Trial::Hide, r.at(450.0, 450.0), foe, 3000.0, Some(&w)).path.is_none(), "уже скрыт");
        assert!(!r.go(Trial::Hide, me, foe, 3000.0, None).good, "без стен скрыться негде");
        let x = r.go(Trial::Sight, r.at(950.0, 500.0), r.at(450.0, 450.0), 3000.0, Some(&w));
        assert!(!x.good && x.faces.len() == 200 && x.faces.iter().any(|f| f.1) && x.faces.iter().filter(|f| !f.1).all(|f| f.0.iter().any(|p| p[0] < 500.0)));
    }
    #[test]
    fn straight_lines_stop_at_holes() {
        let r = room(&floor(10, &[(5, 5), (4, 5)]));
        let x = r.go(Trial::Straight, r.at(50.0, 250.0), r.at(950.0, 250.0), 0.0, None);
        assert!(x.good && x.lines.len() == 1, "{x:?}");
        let x = r.go(Trial::Straight, r.at(50.0, 550.0), r.at(950.0, 560.0), 0.0, None);
        assert!(!x.good && (x.lines[0].1[0] - 400.0).abs() < 1.0, "{x:?}");
        // Ровно через вершины сетки.
        assert!(r.go(Trial::Straight, r.at(50.0, 50.0), r.at(250.0, 250.0), 0.0, None).good);
        // У стены отскочить можно только в одну сторону.
        let x = r.go(Trial::Dodge, r.at(500.0, 50.0), r.at(900.0, 50.0), 0.0, None);
        assert!(x.good && x.lines.iter().map(|l| l.2).collect::<Vec<_>>() == [true, false], "{x:?}");
        let x = r.s.try_nav(Trial::Near, Stop { nav: r.nav, tri: 0, at: [-300.0, 50.0, 40.0] }, None, Walker::default(), 0.0, None).unwrap();
        assert_eq!(x.lines[0].1, [0.0, 50.0, 0.0]);
    }
    #[test]
    fn the_path_remembers_what_it_looked_at() {
        let r = room(&floor(6, &[]));
        let p = r.go(Trial::Path, r.at(50.0, 50.0), r.at(550.0, 550.0), 0.0, None).path.unwrap();
        assert!(p.whole && p.looked.len() == p.seen && !p.gates.is_empty());
        let start = p.looked.iter().find(|x| (x.0, x.1) == p.tris[0]).unwrap().2;
        assert!(start[0] == 0.0 && (start[1] - 707.0).abs() < 1.0, "в начале пройдено ноль, осталась вся прямая: {start:?}");
    }
}
