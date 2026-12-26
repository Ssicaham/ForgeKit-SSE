//! Навмеш в окне мира: точки, стороны и треугольники мышью. Клавиши — из таблицы Navmesh Cheat Sheet для CK.
use super::tools::{self, Axis};
use super::world::{Pt, Tool, World, V3};
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::nav::{flag, link, turn, Draft, Out};
use fk_core::navcheck::{self, Flaw, Kind, Tear};
use fk_core::stage::Area;
use fk_core::world::Spot;
use fk_render::camera::Camera;
use fk_render::strokes::{Sheet, Strokes};
use std::collections::BTreeSet;

/// Что выбирает мышь: клавиши V, G и T.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Vertex,
    Edge,
    Face,
}
/// Точка навмеша или новая, ещё ни с чем не соединённая.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dot {
    Of(Key, u16),
    Loose(usize),
}
#[derive(Clone)]
pub struct Net {
    pub key: Key,
    pub cell: Key,
    pub d: Arc<Draft>,
}
struct Drag {
    from: Pt,
    axis: Axis,
    start: Vec<(Dot, V3)>,
}

/// Ошибки каждого навмеша и разрывы, которые ещё не исправлены.
type Found = (Vec<(Key, Vec<Flaw>)>, Vec<Tear>);

#[derive(Default)]
pub struct NavMode {
    pub part: Part,
    pub nets: Vec<Net>,
    stamp: Option<(Area, u64)>,
    /// Выбранное; порядок точек важен: сливаются в первую.
    pub dots: Vec<Dot>,
    pub edges: Vec<(Key, u16, u16)>,
    pub faces: BTreeSet<(Key, usize)>,
    pub loose: Vec<V3>,
    /// 0 — навмеш за предметами, 1 — виден сквозь них, 2 — предметы спрятаны.
    pub look: u8,
    pub hidden: BTreeSet<Key>,
    /// Только навмеш средней ячейки.
    pub here: bool,
    drag: Option<Drag>,
    frame: Option<Pt>,
    moved: Vec<(Dot, V3)>,
    pub sheet: Option<Sheet>,
    drawn: Option<(u64, u8, BTreeSet<Key>, usize)>,
    /// Итог самопроверки открытых ячеек: проблемные стороны рисуются ярко-красным.
    pub bad: Vec<(Key, Flaw)>,
    /// Идущая проверка и правка, для которой она начата.
    checking: Option<(u64, Job<Found>)>,
    /// Разрывы последнего построения: остаются на виду, пока места не соединят.
    torn: Vec<Tear>,
    /// Что уже записано в журнал: повторять то же при каждой правке незачем.
    told: std::collections::HashSet<String>,
    /// Открыто ли окно со списком.
    pub list: bool,
    pub calc: super::navgen::Gen,
    find: String,
}

/// Навмеш рисуется чуть выше пола, иначе он мерцал бы на нём.
const LIFT: f32 = 3.0;
fn up(p: V3) -> V3 {
    [p[0], p[1], p[2] + LIFT]
}
fn side(a: u16, b: u16) -> (u16, u16) {
    (a.min(b), a.max(b))
}

impl NavMode {
    fn net(&self, k: Key) -> Option<&Net> {
        self.nets.iter().find(|n| n.key == k)
    }
    /// Где точка сейчас, с учётом того, что её тащат.
    pub fn at(&self, d: Dot) -> Option<V3> {
        if let Some(m) = self.moved.iter().find(|m| m.0 == d) {
            return Some(m.1);
        }
        match d {
            Dot::Of(k, v) => self.net(k)?.d.verts.get(v as usize).copied(),
            Dot::Loose(i) => self.loose.get(i).copied(),
        }
    }
    fn shown(&self) -> impl Iterator<Item = &Net> {
        self.nets.iter().filter(|n| !self.hidden.contains(&n.key))
    }
    /// Точки выбранного, что бы ни было выбрано.
    fn points(&self) -> Vec<Dot> {
        let mut v: Vec<Dot> = match self.part {
            Part::Vertex => self.dots.clone(),
            Part::Edge => self.edges.iter().flat_map(|e| [Dot::Of(e.0, e.1), Dot::Of(e.0, e.2)]).collect(),
            Part::Face => self.faces.iter().filter_map(|(k, f)| Some((*k, self.net(*k)?.d.faces.get(*f)?.v))).flat_map(|(k, v)| v.map(|i| Dot::Of(k, i))).collect(),
        };
        let mut seen = BTreeSet::new();
        v.retain(|d| seen.insert(*d));
        v
    }
    pub fn clear(&mut self) {
        self.dots.clear();
        self.edges.clear();
        self.faces.clear();
    }
    fn any(&self) -> bool {
        !self.dots.is_empty() || !self.edges.is_empty() || !self.faces.is_empty()
    }
    pub fn set_part(&mut self, p: Part) {
        if self.part != p {
            self.part = p;
            self.clear();
        }
    }
    /// Забыть то, чего после правки больше нет.
    fn prune(&mut self) {
        let ok = |k: &Key, f: &dyn Fn(&Draft) -> bool| self.nets.iter().find(|n| n.key == *k).is_some_and(|n| f(&n.d));
        let loose = self.loose.len();
        let dots = self.dots.iter().copied().filter(|d| match d { Dot::Of(k, v) => ok(k, &|d| (*v as usize) < d.verts.len()), Dot::Loose(i) => *i < loose }).collect();
        let edges = self.edges.iter().copied().filter(|(k, a, b)| ok(k, &|d| d.faces.iter().any(|f| f.v.contains(a) && f.v.contains(b)))).collect();
        let faces = self.faces.iter().copied().filter(|(k, f)| ok(k, &|d| *f < d.faces.len())).collect();
        (self.dots, self.edges, self.faces) = (dots, edges, faces);
    }

    /// Точка, сторона или треугольник под указателем.
    fn hit(&self, c: &Camera, aspect: f32, m: Pt, height: f32) -> Option<Hit> {
        let flat = |p: V3| c.project(up(p), aspect).map(|q| ([q.0[0] * aspect, q.0[1]], q.1));
        let at = [m[0] * aspect, m[1]];
        let near = 10.0 / height;
        match self.part {
            Part::Vertex => {
                let all = self.shown().flat_map(|n| n.d.verts.iter().enumerate().map(|(i, p)| (Dot::Of(n.key, i as u16), *p))).chain(self.loose.iter().enumerate().map(|(i, p)| (Dot::Loose(i), *p)));
                all.filter_map(|(d, p)| {
                    let (q, far) = flat(p)?;
                    let l = ((q[0] - at[0]).powi(2) + (q[1] - at[1]).powi(2)).sqrt();
                    (l < near).then_some((l + far * 1e-7, d))
                }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| Hit::Dot(x.1))
            }
            Part::Edge => {
                let mut best: Option<(f32, Hit)> = None;
                for n in self.shown() {
                    for f in &n.d.faces {
                        for e in 0..3 {
                            let (a, b) = (f.v[e], f.v[(e + 1) % 3]);
                            let (Some((p, x)), Some((q, y))) = (flat(n.d.verts[a as usize]), flat(n.d.verts[b as usize])) else { continue };
                            let (v, w) = ([q[0] - p[0], q[1] - p[1]], [at[0] - p[0], at[1] - p[1]]);
                            let k = ((v[0] * w[0] + v[1] * w[1]) / (v[0] * v[0] + v[1] * v[1]).max(1e-12)).clamp(0.0, 1.0);
                            let l = ((w[0] - v[0] * k).powi(2) + (w[1] - v[1] * k).powi(2)).sqrt();
                            let score = l + (x + (y - x) * k) * 1e-7;
                            if l < near * 0.8 && best.as_ref().is_none_or(|b| score < b.0) {
                                let (a, b) = side(a, b);
                                best = Some((score, Hit::Edge(n.key, a, b)));
                            }
                        }
                    }
                }
                best.map(|b| b.1)
            }
            Part::Face => {
                let (o, d) = c.ray(m[0], m[1], aspect);
                let mut best: Option<(f32, Hit)> = None;
                for n in self.shown() {
                    for i in 0..n.d.faces.len() {
                        if let Some(t) = cross(o, d, n.d.corners(i)).filter(|t| best.as_ref().is_none_or(|b| *t < b.0)) {
                            best = Some((t, Hit::Face(n.key, i)));
                        }
                    }
                }
                best.map(|b| b.1)
            }
        }
    }

    /// Рисунок всего навмеша: меняется только вместе с ним.
    fn draw(&mut self, rev: u64) {
        let want = (rev, self.look, self.hidden.clone(), self.nets.len());
        if self.drawn.as_ref() == Some(&want) {
            return;
        }
        self.drawn = Some(want);
        let mut s = Strokes::default();
        for n in self.shown() {
            let rim: std::collections::HashSet<(usize, usize)> = n.d.rim().into_iter().collect();
            for (i, f) in n.d.faces.iter().enumerate() {
                let c = n.d.corners(i).map(up);
                let color = if !f.doors.is_empty() { [1.0, 0.85, 0.1, 0.45] } else if f.flags & flag::WATER != 0 { [0.15, 0.45, 1.0, 0.35] } else if f.flags & flag::PREFERRED != 0 { [0.2, 0.9, 0.25, 0.35] } else { [0.95, 0.2, 0.15, 0.25] };
                let bad = turn(c[0], c[1], c[2]) <= 0.0;
                let face = (c, if bad { [1.0, 0.0, 1.0, 0.8] } else { color });
                for e in 0..3 {
                    let l = [c[e], c[(e + 1) % 3]];
                    // Общая сторона рисуется один раз.
                    let line = match f.out[e] {
                        Some(o) if o.kind != link::PORTAL => Some([1.0, 0.4, 1.0, 1.0]),
                        Some(_) => Some([0.2, 1.0, 0.4, 1.0]),
                        None if rim.contains(&(i, e)) => Some([1.0, 0.9, 0.85, 1.0]),
                        None if f.v[e] < f.v[(e + 1) % 3] => Some([0.95, 0.35, 0.3, 0.75]),
                        None => None,
                    };
                    let (cover, _) = fk_core::cover::get(f, e);
                    let mut lines: Vec<_> = line.into_iter().map(|c| (l, c)).collect();
                    if cover > 0 {
                        // Укрытие — засечки той высоты, что в нём записана; у обрыва они смотрят вниз.
                        let h = if cover == fk_core::cover::LEDGE { -48.0 } else { cover as f32 * 16.0 };
                        lines.extend((0..=4).map(|k| { let p: V3 = std::array::from_fn(|j| l[0][j] + (l[1][j] - l[0][j]) * k as f32 / 4.0); ([p, [p[0], p[1], p[2] + h]], [1.0, 0.6, 0.1, 1.0]) }));
                    }
                    if self.look > 0 { s.top_lines.extend(lines) } else { s.lines.extend(lines) }
                }
                if self.look > 0 { s.top_faces.push(face) } else { s.faces.push(face) }
            }
        }
        self.sheet = Some(Sheet(Arc::new(s)));
    }
    /// То, что меняется каждый кадр: выбранное, новые точки, протягиваемые стороны.
    pub fn overlay(&self, c: &Camera, height: f32, out: &mut Strokes) {
        const ON: [f32; 4] = [1.0, 0.95, 0.2, 1.0];
        let mut mark = |p: V3, color: [f32; 4], k: f32| {
            let r = tools::per_point(c, p, height) * k;
            let (x, y, _) = c.axes();
            let q = |a: f32, b: f32| -> V3 { std::array::from_fn(|i| p[i] + x[i] * a * r + y[i] * b * r) };
            let q = [q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0)];
            out.top_faces.extend([([q[0], q[1], q[2]], color), ([q[0], q[2], q[3]], color)]);
        };
        if self.part == Part::Vertex {
            // Вдали точки сливались бы в пятно.
            for n in self.shown() {
                for p in &n.d.verts {
                    if (0..3).map(|i| (p[i] - c.target[i]).powi(2)).sum::<f32>() < (c.distance * 1.5).powi(2) {
                        mark(up(*p), [0.95, 0.95, 1.0, 0.8], 2.0);
                    }
                }
            }
        }
        for i in 0..self.loose.len() {
            mark(up(self.at(Dot::Loose(i)).unwrap()), [0.3, 1.0, 1.0, 1.0], 3.5);
        }
        for d in self.dots.iter().filter_map(|d| self.at(*d)) {
            mark(up(d), ON, 4.5);
        }
        let line = |k: Key, a: u16, b: u16| Some([up(self.at(Dot::Of(k, a))?), up(self.at(Dot::Of(k, b))?)]);
        out.top_lines.extend(self.edges.iter().filter_map(|e| Some((line(e.0, e.1, e.2)?, ON))));
        for (k, f) in &self.faces {
            let Some(v) = self.net(*k).and_then(|n| n.d.faces.get(*f)).map(|f| f.v) else { continue };
            if let [Some(a), Some(b), Some(c)] = v.map(|v| self.at(Dot::Of(*k, v)).map(up)) {
                out.top_faces.push(([a, b, c], [1.0, 0.95, 0.2, 0.45]));
            }
        }
        self.calc.draw(out);
        self.draw_cost(out);
        self.draw_bad(c, height, out);
        // Стороны, которые тянутся за сдвинутыми точками.
        let moved: BTreeSet<Dot> = self.moved.iter().map(|m| m.0).collect();
        if !moved.is_empty() {
            for n in self.shown() {
                for f in &n.d.faces {
                    if f.v.iter().any(|v| moved.contains(&Dot::Of(n.key, *v))) {
                        out.top_lines.extend((0..3).filter_map(|e| Some((line(n.key, f.v[e], f.v[(e + 1) % 3])?, [1.0, 1.0, 1.0, 0.9]))));
                    }
                }
            }
        }
    }
}

impl NavMode {
    /// Осмотренные при поиске пути треугольники, раскрашенные по цене: от синего к красному.
    fn draw_cost(&self, out: &mut Strokes) {
        use super::navgen::Paint;
        let Some(p) = &self.calc.path else { return };
        let value = |c: [f32; 2]| match self.calc.paint { Paint::Cost => Some(c[0]), Paint::Left => Some(c[1]), Paint::Sum => Some(c[0] + c[1]), _ => None };
        let v: Vec<(Key, usize, f32)> = p.looked.iter().filter_map(|x| Some((x.0, x.1, value(x.2)?))).collect();
        let (lo, hi) = v.iter().fold((f32::MAX, f32::MIN), |a, x| (a.0.min(x.2), a.1.max(x.2)));
        for (k, t, c) in v {
            let Some(n) = self.net(k).filter(|n| t < n.d.faces.len()) else { continue };
            let x = (c - lo) / (hi - lo).max(1.0);
            out.top_faces.push((n.d.corners(t).map(up), [(x * 2.0).min(1.0), 1.0 - (x * 2.0 - 1.0).abs(), (2.0 - x * 2.0).min(1.0) * 0.9, 0.45]));
        }
    }
    /// Найденные ошибки: толстая ярко-красная полоса вдоль стороны и столбик, чтобы место было видно издали.
    fn draw_bad(&self, c: &Camera, height: f32, out: &mut Strokes) {
        const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
        let hidden = |k: &Key| self.hidden.contains(k) || self.net(*k).is_none();
        let (x, y, _) = c.axes();
        let mut line = |a: V3, b: V3, wide: f32| {
            // Полоса лежит в плоскости экрана: линия в одну точку терялась бы среди сторон.
            let d: V3 = std::array::from_fn(|i| b[i] - a[i]);
            let (u, v) = ((0..3).map(|i| d[i] * x[i]).sum::<f32>(), (0..3).map(|i| d[i] * y[i]).sum::<f32>());
            let l = u.hypot(v).max(1e-3);
            let n: V3 = std::array::from_fn(|i| (x[i] * -v + y[i] * u) / l);
            let at = |p: V3, k: f32| -> V3 { let r = tools::per_point(c, p, height) * wide * k; std::array::from_fn(|i| p[i] + n[i] * r) };
            out.top_faces.extend([([at(a, -1.0), at(b, -1.0), at(b, 1.0)], RED), ([at(a, -1.0), at(b, 1.0), at(a, 1.0)], RED)]);
        };
        for (k, f) in self.bad.iter().filter(|b| b.1.kind != Kind::Parts && !hidden(&b.0)).take(4000) {
            match (f.edge, f.tri) {
                (Some(e), _) => line(up(e[0]), up(e[1]), 2.5),
                (None, Some(t)) => if let Some(n) = self.net(*k).filter(|n| t < n.d.faces.len()) {
                    let c = n.d.corners(t).map(up);
                    (0..3).for_each(|e| line(c[e], c[(e + 1) % 3], 2.5));
                },
                (None, None) => continue,
            }
            line(up(f.at), [f.at[0], f.at[1], f.at[2] + 48.0], 1.5);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Dot(Dot),
    Edge(Key, u16, u16),
    Face(Key, usize),
}
/// Расстояние вдоль луча до треугольника, с какой бы стороны он ни был виден.
fn cross(o: V3, d: V3, c: [V3; 3]) -> Option<f32> {
    let s = |a: V3, b: V3| -> V3 { std::array::from_fn(|i| a[i] - b[i]) };
    let x = |a: V3, b: V3| -> V3 { std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]) };
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (u, v) = (s(c[1], c[0]), s(c[2], c[0]));
    let p = x(d, v);
    let k = dot(u, p);
    if k.abs() < 1e-6 {
        return None;
    }
    let t = s(o, c[0]);
    let (a, q) = (dot(t, p) / k, x(t, u));
    let b = dot(d, q) / k;
    let far = dot(v, q) / k;
    (a >= 0.0 && b >= 0.0 && a + b <= 1.0 && far > 0.0).then_some(far)
}

/// Что сделать с навмешем.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavDo {
    /// Треугольник из трёх точек или четырёхугольник из четырёх.
    Create,
    Delete,
    Weld,
    Flip,
    Split,
    Drop,
    Flood,
    Inverse,
    Flag(u16),
    Finalize,
    Check,
    /// Переход между двумя выбранными сторонами; `true` — спрыгивание с верхней на нижнюю.
    Portal(bool),
    Unlink,
    /// Укрытие выбранных сторон: высота от 0 до 15.
    Cover(u16),
    HideNet,
    ShowNets,
}

impl Editor {
    /// Прочитать навмеш открытых ячеек, если что-то изменилось.
    pub(super) fn nav_refresh(&mut self) {
        let Some(stage) = self.world.stage.clone() else { return };
        let stamp = (stage.area, self.s.revision);
        if self.world.nav.stamp != Some(stamp) {
            let here = match stage.area { Area::Outside(_, g) if self.world.nav.here => Some(g), _ => None };
            let cells = stage.cells.iter().filter(|c| here.is_none() || c.0 == here).map(|c| c.1);
            let nets = cells.flat_map(|c| self.s.navs_in(c).into_iter().map(move |k| (c, k))).filter_map(|(cell, key)| Some(Net { key, cell, d: Arc::new(self.s.draft(key).ok()?) })).collect();
            let n = &mut self.world.nav;
            if n.stamp.is_some_and(|s| s.0 != stage.area) && !matches!(stage.area, Area::Outside(..)) {
                n.loose.clear();
            }
            (n.nets, n.stamp) = (nets, Some(stamp));
            n.moved.clear();
            n.prune();
            n.drawn = None;
            self.nav_check();
        }
        self.nav_checked();
        self.world.nav.draw(self.s.revision);
        self.nav_gen_tick();
    }

    /// Самопроверка открытых навмешей в отдельном потоке: при загрузке ячейки и после каждой правки.
    fn nav_check(&mut self) {
        let nets: Vec<(Key, Arc<Draft>)> = self.world.nav.nets.iter().map(|n| (n.key, n.d.clone())).collect();
        // Прежние места могли сдвинуться: до ответа показываем только то, что относится к оставшимся навмешам.
        self.world.nav.bad.retain(|b| nets.iter().any(|n| n.0 == b.0));
        // Вторая проверка рядом с первой только мешала бы: закончится эта — начнётся новая.
        if self.world.nav.checking.is_some() { return }
        let (s, rev, torn) = (self.s.share(), self.s.revision, self.world.nav.torn.clone());
        let run = move || (nets.par_iter().map(|k| (k.0, s.nav_flaws(k.0))).collect(), navcheck::follow(torn, &nets));
        self.world.nav.checking = Some((rev, Job::spawn(&self.work.ctx, run)));
    }
    /// Забрать итог проверки: новое пишем в журнал и в консоль.
    fn nav_checked(&mut self) {
        let Some((rev, job)) = self.world.nav.checking.take() else { return };
        match job.poll() {
            Poll::Wait => self.world.nav.checking = Some((rev, job)),
            Poll::Dead => self.say(t!("Проверка навмеша прервалась, подробности в crash.log"), true),
            Poll::Ready(_) if rev != self.s.revision => self.nav_check(),
            Poll::Ready((mut v, torn)) => {
                for t in &torn { if let Some(x) = v.iter_mut().find(|x| x.0 == t.key) { x.1.push(t.flaw.clone()) } }
                self.world.nav.torn = torn;
                for (k, f) in &v {
                    let name = self.s.form_id(*k);
                    let new: Vec<Flaw> = f.iter().filter(|f| f.kind != Kind::Parts && self.world.nav.told.insert(format!("{name} {}", f.line()))).cloned().collect();
                    navcheck::report(&name, &new);
                }
                self.world.nav.bad = v.into_iter().flat_map(|(k, f)| f.into_iter().map(move |f| (k, f))).collect();
            }
        }
    }
    /// Разрывы только что построенного навмеша. Номера треугольников найдутся при проверке: навмеш мог разделиться на несколько.
    pub(super) fn nav_torn(&mut self, d: &Draft, flaws: &[Flaw]) {
        self.world.nav.torn = navcheck::tears(d, flaws);
        self.world.nav.stamp = None;
    }
    /// Закончилась ли самопроверка последней правки.
    pub fn nav_is_checked(&self) -> bool {
        self.world.nav.checking.is_none()
    }

    pub(super) fn nav_bar(&mut self, ui: &mut Ui) {
        let act = std::cell::Cell::new(None);
        let keys = self.bound();
        // Подсказка с клавишей, если она у команды есть.
        let tip = |t: &str, c: Cmd| match (keys.text(c), t) { (k, "") => k, (k, t) if k.is_empty() => t.to_string(), (k, t) => format!("{t} ({k})") };
        let n = &mut self.world.nav;
        ui.horizontal_wrapped(|ui| {
            for (p, t, k) in [(Part::Vertex, t!("Точки"), Cmd::NavPoints), (Part::Edge, t!("Стороны"), Cmd::NavEdges), (Part::Face, t!("Треугольники"), Cmd::NavFaces)] {
                if ui.selectable_label(n.part == p, t).on_hover_text(keys.text(k)).clicked() {
                    n.set_part(p);
                }
            }
            ui.separator();
            let dots = n.dots.len();
            let faces = !n.faces.is_empty();
            let b = |ui: &mut Ui, on: bool, t: &str, h: &str, a: NavDo| {
                if ui.add_enabled(on, egui::Button::new(t)).on_hover_text(h).on_disabled_hover_text(h).clicked() {
                    act.set(Some(a));
                }
            };
            match n.part {
                Part::Vertex => {
                    b(ui, dots == 3 || dots == 4, t!("Создать"), &tip(t!("Треугольник из трёх точек, четырёхугольник из четырёх"), Cmd::NavCreate), NavDo::Create);
                    b(ui, dots > 1, t!("Слить"), &tip(t!("Слить точки в одну"), Cmd::NavWeld), NavDo::Weld);
                    b(ui, dots > 0, t!("На пол"), &tip(t!("Опустить точки на поверхность"), Cmd::NavDrop), NavDo::Drop);
                }
                Part::Edge => {
                    let e = n.edges.len();
                    b(ui, e == 1, t!("Повернуть"), &tip(t!("Провести диагональ между другими углами"), Cmd::NavFlip), NavDo::Flip);
                    b(ui, e == 1, t!("Разрезать"), &tip(t!("Новая точка посередине стороны"), Cmd::NavSplit), NavDo::Split);
                    b(ui, e == 2, t!("Переход"), &tip(t!("Связать две стороны: NPC пройдёт из одной в другую"), Cmd::NavPrefer), NavDo::Portal(false));
                    b(ui, e == 2, t!("Спрыгивание"), &tip(t!("С верхней стороны на нижнюю"), Cmd::NavJump), NavDo::Portal(true));
                    b(ui, e > 0, t!("Убрать переходы"), t!("Отвязать выбранные стороны"), NavDo::Unlink);
                    ui.add_enabled_ui(e > 0, |ui| ui.menu_button(t!("Укрытие"), |ui| {
                        for (h, t) in [(0, t!("нет")), (2, t!("обрыв")), (4, t!("64: присев")), (6, "96"), (8, t!("128: стоя")), (12, "192"), (15, t!("240 и выше"))] {
                            if ui.button(t).clicked() {
                                act.set(Some(NavDo::Cover(h)));
                            }
                        }
                    }).response.on_hover_text(t!("Высота стены вдоль стороны в единицах игры")));
                }
                Part::Face => {
                    b(ui, faces, t!("Вода"), &tip(t!("Треугольник под водой"), Cmd::NavWater), NavDo::Flag(flag::WATER));
                    b(ui, faces, t!("Предпочтительный"), &tip(t!("NPC выбирают такие треугольники охотнее"), Cmd::NavPrefer), NavDo::Flag(flag::PREFERRED));
                    b(ui, faces, t!("Без крупных"), t!("Крупные существа сюда не заходят"), NavDo::Flag(flag::NO_LARGE));
                    b(ui, faces, t!("Связанные"), &tip(t!("Выбрать всё, куда отсюда можно дойти"), Cmd::NavDrop), NavDo::Flood);
                    b(ui, faces, t!("Остальные"), &tip(t!("Выбрать всё, что с этим не связано"), Cmd::NavInverse), NavDo::Inverse);
                }
            }
            b(ui, n.any(), t!("Удалить"), &tip("", Cmd::NavDelete), NavDo::Delete);
            ui.separator();
            b(ui, true, t!("Связать границы и двери"), &tip(t!("Сшить навмеш с соседними ячейками, связать двери, отделить несвязанные куски (в CK это Finalize)"), Cmd::NavJoin), NavDo::Finalize);
            b(ui, true, t!("Проверить навмеш"), &tip("", Cmd::NavCheck), NavDo::Check);
            ui.menu_button(t!("Вид"), |ui| {
                for (l, t) in [(0, t!("За предметами")), (1, t!("Сквозь предметы")), (2, t!("Только навмеш"))] {
                    ui.radio_value(&mut n.look, l, t);
                }
                ui.separator();
                if ui.checkbox(&mut n.here, t!("Только средняя ячейка")).on_hover_text(tip("", Cmd::NavHere)).changed() {
                    n.stamp = None;
                }
                if ui.button(t!("Спрятать навмеш выбранного")).on_hover_text(tip("", Cmd::NavHide)).clicked() { act.set(Some(NavDo::HideNet)) }
                if ui.button(t!("Показать спрятанные")).on_hover_text(tip("", Cmd::NavShow)).clicked() { act.set(Some(NavDo::ShowNets)) }
            }).response.on_hover_text(tip(t!("Следующий вид"), Cmd::NavLook));
            let t: usize = n.nets.iter().map(|n| n.d.faces.len()).sum();
            ui.weak(tf!("навмешей: {}, треугольников: {t}", n.nets.len()));
            let bad = n.bad.iter().filter(|b| b.1.kind != Kind::Parts).count();
            if bad > 0 && ui.button(egui::RichText::new(tf!("ошибок: {bad}")).color(egui::Color32::from_rgb(255, 60, 60))).on_hover_text(t!("Самопроверка навмеша. Места обведены красным, подробности — в журнале")).clicked() { act.set(Some(NavDo::Check)) }
            ui.weak(match n.part {
                Part::Vertex => t!("правая кнопка — новая точка"),
                Part::Edge => t!("правая кнопка — треугольник от выбранной стороны до указателя"),
                Part::Face => "",
            });
        });
        if let Some(a) = act.get() {
            self.nav_do(a);
        }
        ui.horizontal_wrapped(|ui| self.nav_gen_bar(ui));
        self.nav_flaws_ui(ui.ctx());
        self.nav_gen_ui(ui.ctx());
    }

    pub(super) fn nav_mouse(&mut self, ui: &mut Ui, r: &egui::Response, mouse: Option<Pt>, aspect: f32) {
        use egui::PointerButton as B;
        let Some(m) = mouse else { return };
        let w = &mut self.world;
        let steer = w.steer(ui, r, None);
        let Some(c) = w.cam else { return };
        let (h, mods) = (r.rect.height(), ui.input(|i| i.modifiers));
        let down = |k: K| ui.input(|i| i.key_down(k)) && !ui.ctx().egui_wants_keyboard_input();
        let press = ui.input(|i| i.pointer.press_origin()).map(|p| [(p.x - r.rect.left()) / r.rect.width(), (p.y - r.rect.top()) / r.rect.height()]);
        if let (true, false, Some(from)) = (r.drag_started_by(B::Primary), steer, press) {
            let n = &mut w.nav;
            let hit = n.hit(&c, aspect, from, h);
            let on = match hit {
                Some(Hit::Dot(d)) => n.dots.contains(&d),
                Some(Hit::Edge(k, a, b)) => n.edges.contains(&(k, a, b)),
                Some(Hit::Face(k, f)) => n.faces.contains(&(k, f)),
                None => false,
            };
            let axis = if down(K::Z) { Some(Axis::Z) } else if down(K::X) { Some(Axis::X) } else if down(K::C) { Some(Axis::Y) } else { None };
            if on || axis.is_some() && n.any() {
                let start: Vec<_> = n.points().into_iter().filter_map(|d| Some((d, n.at(d)?))).collect();
                n.drag = Some(Drag { from, axis: axis.unwrap_or(Axis::Plane(2)), start });
            } else {
                n.frame = Some(from);
            }
        }
        if let Some(d) = w.nav.drag.take() {
            let world = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let by = tools::drag(&c, aspect, d.from, m, d.start.last().map_or([0.0; 3], |s| s.1), d.axis, &world);
            let snap = w.grid_on.then_some(w.grid);
            let new: Vec<(Dot, V3)> = d.start.iter().map(|(k, p)| (*k, std::array::from_fn(|i| { let x = p[i] + by[i]; match snap { Some(g) if by[i] != 0.0 => (x / g).round() * g, _ => x } }))).collect();
            if r.dragged() {
                (w.nav.moved, w.nav.drag) = (new, Some(d));
            } else if ui.input(|i| i.key_pressed(K::Escape)) || new == d.start {
                w.nav.moved.clear();
            } else {
                self.nav_move(&new, t!("сдвинуть точки"));
            }
            return;
        }
        let w = &mut self.world;
        if let Some(from) = w.nav.frame.filter(|_| !r.dragged()) {
            w.nav.frame = None;
            let (lo, hi) = ([from[0].min(m[0]), from[1].min(m[1])], [from[0].max(m[0]), from[1].max(m[1])]);
            let inside = |p: V3| c.project(p, aspect).is_some_and(|(q, _)| (0..2).all(|i| (lo[i]..=hi[i]).contains(&q[i])));
            let n = &mut w.nav;
            if !mods.command {
                n.clear();
            }
            let mut add: (Vec<Dot>, Vec<(Key, u16, u16)>, Vec<(Key, usize)>) = Default::default();
            for net in n.shown() {
                let k = net.key;
                match n.part {
                    Part::Vertex => add.0.extend(net.d.verts.iter().enumerate().filter(|v| inside(*v.1)).map(|v| Dot::Of(k, v.0 as u16))),
                    Part::Edge => for f in &net.d.faces {
                        for e in 0..3 {
                            let (a, b) = side(f.v[e], f.v[(e + 1) % 3]);
                            if inside(net.d.verts[a as usize]) && inside(net.d.verts[b as usize]) { add.1.push((k, a, b)) }
                        }
                    },
                    Part::Face => add.2.extend((0..net.d.faces.len()).filter(|f| inside(net.d.middle(*f))).map(|f| (k, f))),
                }
            }
            if n.part == Part::Vertex {
                add.0.extend(n.loose.iter().enumerate().filter(|v| inside(*v.1)).map(|v| Dot::Loose(v.0)));
            }
            add.0.into_iter().for_each(|d| if !n.dots.contains(&d) { n.dots.push(d) });
            add.1.into_iter().for_each(|d| if !n.edges.contains(&d) { n.edges.push(d) });
            n.faces.extend(add.2);
            return;
        }
        if r.clicked() {
            let n = &mut w.nav;
            let hit = n.hit(&c, aspect, m, h);
            if !mods.command {
                n.clear();
            }
            fn flip<T: PartialEq>(v: &mut Vec<T>, x: T) {
                match v.iter().position(|y| *y == x) { Some(i) => drop(v.remove(i)), None => v.push(x) }
            }
            match hit {
                Some(Hit::Dot(d)) => flip(&mut n.dots, d),
                Some(Hit::Edge(k, a, b)) => flip(&mut n.edges, (k, a, b)),
                Some(Hit::Face(k, f)) => if !n.faces.remove(&(k, f)) { n.faces.insert((k, f)); },
                None => {}
            }
        } else if w.right_click(r) {
            // Новая точка встаёт на поверхность под указателем, а в пустоте — на высоту камеры.
            let p = w.surface(m, aspect).map(|s| s.0).or_else(|| tools::on_plane(&c, aspect, m, c.target, [0.0, 0.0, 1.0]));
            let Some(p) = p else { return };
            match (w.nav.part, w.nav.edges[..].first().copied()) {
                (Part::Vertex, _) => {
                    w.nav.loose.push(p);
                    let d = Dot::Loose(w.nav.loose.len() - 1);
                    w.nav.dots.push(d);
                }
                (Part::Edge, Some((k, a, b))) if w.nav.edges.len() == 1 => {
                    let mut new = 0;
                    let r = self.s.edit_navs(&[k], t!("треугольник от стороны"), |_, d| {
                        new = d.add_vertex(p)?;
                        d.add_face([a, b, new]).map(drop)
                    });
                    if self.done(r, |_| None).is_some() {
                        // Дальше тянется следующая сторона: так быстро идут вдоль коридора.
                        let (a, b) = side(b, new);
                        self.world.nav.edges = vec![(k, a, b)];
                    }
                }
                _ => {}
            }
        }
    }

    fn nav_move(&mut self, new: &[(Dot, V3)], what: &str) {
        for (d, p) in new {
            if let Dot::Loose(i) = d {
                self.world.nav.loose[*i] = *p;
            }
        }
        let mut keys: Vec<Key> = new.iter().filter_map(|d| match d.0 { Dot::Of(k, _) => Some(k), _ => None }).collect();
        keys.sort_unstable();
        keys.dedup();
        let r = self.s.edit_navs(&keys, what, |k, d| {
            for (x, p) in new {
                if let Dot::Of(n, v) = x { if *n == k { d.verts[*v as usize] = *p } }
            }
            // Сдвиг, от которого треугольник вывернулся, — ошибка, а не правка.
            let bad = (0..d.faces.len()).any(|i| { let c = d.corners(i); turn(c[0], c[1], c[2]) <= 0.0 && new.iter().any(|x| matches!(x.0, Dot::Of(n, v) if n == k && d.faces[i].v.contains(&v))) });
            anyhow::ensure!(!bad, t!("треугольник вывернулся бы наизнанку"));
            Ok(())
        });
        if self.done(r, |_| None).is_none() {
            self.world.nav.moved.clear();
        }
    }
    /// Собрать точки в одном навмеше: новые добавляются, а навмеши одной ячейки сливаются.
    fn nav_gather(&mut self, dots: &[Dot]) -> anyhow::Result<(Option<Key>, Vec<Dot>)> {
        let mut keys: Vec<Key> = dots.iter().filter_map(|d| match d { Dot::Of(k, _) => Some(*k), _ => None }).collect();
        keys.sort_by_key(|k| (std::cmp::Reverse(self.world.nav.net(*k).map_or(0, |n| n.d.faces.len())), *k));
        keys.dedup();
        let Some(&main) = keys.first() else { return Ok((None, dots.to_vec())) };
        let mut out = dots.to_vec();
        for k in &keys[1..] {
            let (v, _) = self.s.merge_navs(main, *k)?;
            out.iter_mut().for_each(|d| if let Dot::Of(n, i) = d { if n == k { *d = Dot::Of(main, *i + v) } });
        }
        Ok((Some(main), out))
    }

    pub fn nav_do(&mut self, a: NavDo) {
        let r = self.nav_try(a);
        self.done(r, |t| t.clone());
        self.s.seal();
    }
    fn nav_try(&mut self, a: NavDo) -> anyhow::Result<Option<String>> {
        use anyhow::{bail, ensure, Context};
        let n = &self.world.nav;
        let faces: Vec<(Key, usize)> = n.faces.iter().copied().collect();
        let of = |k: Key, v: &[(Key, usize)]| v.iter().filter(|f| f.0 == k).map(|f| f.1).collect::<Vec<_>>();
        let mut keys: Vec<Key> = faces.iter().map(|f| f.0).chain(n.edges.iter().map(|e| e.0)).chain(n.dots.iter().filter_map(|d| match d { Dot::Of(k, _) => Some(*k), _ => None })).collect();
        keys.sort_unstable();
        keys.dedup();
        match a {
            NavDo::Create => {
                let dots = n.dots.clone();
                ensure!(dots.len() == 3 || dots.len() == 4, t!("выберите три точки для треугольника или четыре для четырёхугольника"));
                let site = self.world.site().context(t!("ячейка не открыта"))?;
                let (main, dots) = self.nav_gather(&dots)?;
                let at: Vec<V3> = dots.iter().map(|d| match d { Dot::Loose(i) => Ok(self.world.nav.loose[*i]), Dot::Of(k, v) => Ok(self.s.draft(*k)?.verts[*v as usize]) }).collect::<anyhow::Result<_>>()?;
                let order = around(&at);
                let build = |d: &mut Draft| -> anyhow::Result<()> {
                    let v: Vec<u16> = dots.iter().zip(&at).map(|(x, p)| match x { Dot::Of(_, v) => Ok(*v), Dot::Loose(_) => d.add_vertex(*p) }).collect::<anyhow::Result<_>>()?;
                    let v: Vec<u16> = order.iter().map(|i| v[*i]).collect();
                    d.add_face([v[0], v[1], v[2]])?;
                    if v.len() == 4 { d.add_face([v[0], v[2], v[3]])?; }
                    d.drop_covered_links();
                    Ok(())
                };
                match main {
                    Some(k) => self.s.edit_navs(&[k], t!("создать треугольник"), |_, d| build(d))?,
                    None => {
                        // Из одних новых точек — новый навмеш той ячейки, где они стоят.
                        let mut d = Draft::new(fk_core::nav::Home::Cell(None));
                        build(&mut d)?;
                        self.s.create_nav(site, &d)?;
                    }
                }
                let mut used: Vec<usize> = dots.iter().filter_map(|d| match d { Dot::Loose(i) => Some(*i), _ => None }).collect();
                used.sort_unstable();
                used.into_iter().rev().for_each(|i| { self.world.nav.loose.remove(i); });
                self.world.nav.clear();
            }
            NavDo::Weld => {
                let dots = n.dots.clone();
                ensure!(dots.len() > 1, t!("чтобы слить, выберите хотя бы две точки"));
                let (main, dots) = self.nav_gather(&dots)?;
                let k = main.context(t!("новые точки сливать незачем: выберите точку навмеша"))?;
                ensure!(dots.iter().all(|d| matches!(d, Dot::Of(..))), t!("слить можно только точки навмеша"));
                let v: Vec<u16> = dots.iter().filter_map(|d| match d { Dot::Of(_, v) => Some(*v), _ => None }).collect();
                self.s.edit_navs(&[k], t!("слить точки"), |_, d| { d.weld(&v)?; d.drop_covered_links(); Ok(()) })?;
                self.world.nav.clear();
            }
            NavDo::Flip | NavDo::Split => {
                let [(k, x, y)] = n.edges[..] else { bail!(t!("выберите одну сторону")) };
                self.s.edit_navs(&[k], if a == NavDo::Flip { t!("повернуть сторону") } else { t!("разрезать сторону") }, |_, d| if a == NavDo::Flip { d.flip(x, y) } else { d.split(x, y).map(drop) })?;
                self.world.nav.clear();
            }
            NavDo::Drop => {
                let new: Vec<(Dot, V3)> = n.points().into_iter().filter_map(|d| { let p = n.at(d)?; Some((d, [p[0], p[1], self.world.floor(p)?])) }).collect();
                ensure!(!new.is_empty(), t!("под точками нет поверхности"));
                self.nav_move(&new, t!("опустить точки на пол"));
            }
            NavDo::Delete => {
                let (dots, edges, part) = (n.dots.clone(), n.edges.clone(), n.part);
                self.s.edit_navs(&keys, t!("удалить"), |k, d| {
                    match part {
                        Part::Face => d.remove_faces(&of(k, &faces)),
                        Part::Vertex => d.remove_verts(&dots.iter().filter_map(|x| match x { Dot::Of(n, v) if *n == k => Some(*v), _ => None }).collect::<Vec<_>>()),
                        Part::Edge => {
                            let v: Vec<usize> = (0..d.faces.len()).filter(|i| edges.iter().any(|e| e.0 == k && d.faces[*i].v.contains(&e.1) && d.faces[*i].v.contains(&e.2))).collect();
                            d.remove_faces(&v);
                        }
                    }
                    Ok(())
                })?;
                let mut loose: Vec<usize> = dots.iter().filter_map(|d| match d { Dot::Loose(i) => Some(*i), _ => None }).collect();
                loose.sort_unstable();
                loose.into_iter().rev().for_each(|i| { self.world.nav.loose.remove(i); });
                self.world.nav.clear();
            }
            NavDo::Flood | NavDo::Inverse => {
                let mut all = BTreeSet::new();
                for k in &keys {
                    let Some(net) = n.net(*k) else { continue };
                    let near = net.d.connected(&of(*k, &faces));
                    all.extend(near.into_iter().map(|f| (*k, f)));
                }
                if a == NavDo::Inverse {
                    all = n.shown().flat_map(|n| (0..n.d.faces.len()).map(|f| (n.key, f))).filter(|f| !all.contains(f)).collect();
                }
                self.world.nav.faces = all;
            }
            NavDo::Flag(bit) => {
                ensure!(!faces.is_empty(), t!("выберите треугольники"));
                let on = !faces.iter().all(|(k, f)| n.net(*k).is_some_and(|n| n.d.faces[*f].flags & bit != 0));
                self.s.edit_navs(&keys, t!("свойства треугольников"), |k, d| { d.set_flag(&of(k, &faces), bit, on); Ok(()) })?;
            }
            NavDo::Portal(jump) => {
                let [a, b] = n.edges[..] else { bail!(t!("выберите две стороны")) };
                let mid = |e: (Key, u16, u16)| Some((n.at(Dot::Of(e.0, e.1))?[2] + n.at(Dot::Of(e.0, e.2))?[2]) / 2.0);
                let higher = mid(a) > mid(b);
                let kinds = if !jump { [link::PORTAL; 2] } else if higher { [link::DOWN, link::UP] } else { [link::UP, link::DOWN] };
                self.s.join_edges(a, b, kinds)?;
            }
            NavDo::Unlink => {
                let edges = n.edges.clone();
                self.s.edit_navs(&keys, t!("убрать переходы"), |k, d| {
                    let mut gone = vec![];
                    for (i, f) in d.faces.iter_mut().enumerate() {
                        for e in 0..3 {
                            let (a, b) = side(f.v[e], f.v[(e + 1) % 3]);
                            if edges.contains(&(k, a, b)) {
                                gone.extend(f.out[e].take().filter(|o| o.own).map(|o| (o.tri as usize, i)));
                            }
                        }
                    }
                    // Внутри одного навмеша ответный переход убираем сами, у соседей его уберёт запись.
                    for (t, i) in gone {
                        d.faces[t].out.iter_mut().for_each(|o| if o.is_some_and(|x: Out| x.own && x.tri as usize == i) { *o = None });
                    }
                    Ok(())
                })?;
            }
            NavDo::Cover(h) => {
                let edges = n.edges.clone();
                let mut third = 0;
                self.s.edit_navs(&keys, t!("укрытие"), |k, d| {
                    for f in &mut d.faces {
                        for e in 0..3 {
                            let (a, b) = side(f.v[e], f.v[(e + 1) % 3]);
                            if !edges.contains(&(k, a, b)) { continue }
                            // У треугольника есть место для укрытий только двух сторон.
                            if !fk_core::cover::set(f, e, h, fk_core::cover::PAST_END | fk_core::cover::PAST_START) { third += 1 }
                            // Треугольник мог повернуться: остальные его стороны уже под другими номерами.
                            break;
                        }
                    }
                    Ok(())
                })?;
                if third > 0 {
                    return Ok(Some(tf!("У {third} треугольников укрытие уже есть на двух других сторонах, а третьей места в записи нет")));
                }
            }
            NavDo::HideNet => {
                self.world.nav.hidden.extend(keys);
                self.world.nav.clear();
            }
            NavDo::ShowNets => self.world.nav.hidden.clear(),
            NavDo::Finalize => {
                let cells: Vec<Key> = match (self.world.area, self.world.stage.as_ref()) {
                    // Снаружи — средняя ячейка: соседние правятся только у общей границы.
                    (Some(Area::Outside(_, g)), Some(s)) => s.cells.iter().filter(|c| c.0 == Some(g)).map(|c| c.1).collect(),
                    (_, Some(s)) => s.cells.iter().map(|c| c.1).collect(),
                    _ => vec![],
                };
                let j = self.s.join_navs(&cells)?;
                self.world.nav.clear();
                let mut t = tf!("Навмеш связан: новых переходов {}, дверей {}", j.links, j.doors);
                if j.gone > 0 { t += &tf!(", убрано оборванных переходов {}", j.gone) }
                if j.split > 0 { t += &tf!(", отделено кусков {}", j.split) }
                if j.lost > 0 { t += &tf!(". Дверей без навмеша рядом: {}", j.lost) }
                return Ok(Some(t));
            }
            NavDo::Check => {
                self.world.nav.list = true;
                self.nav_check();
            }
        }
        Ok(None)
    }
    /// Показать треугольник: выбрать его и подвинуть к нему камеру.
    fn nav_show(&mut self, k: Key, f: usize) {
        let w = &mut self.world;
        let Some(p) = w.nav.net(k).filter(|n| f < n.d.faces.len()).map(|n| n.d.middle(f)) else { return };
        w.nav.set_part(Part::Face);
        w.nav.faces = [(k, f)].into();
        if let Some(c) = &mut w.cam {
            c.target = p;
            c.distance = c.distance.min(700.0);
        }
    }
    fn nav_flaws_ui(&mut self, ctx: &egui::Context) {
        if !self.world.nav.list { return }
        let all = &self.world.nav.bad;
        let (mut open, mut go) = (true, None);
        let mut look = None;
        let mut find = std::mem::take(&mut self.world.nav.find);
        egui::Window::new(t!("Проверка навмеша")).open(&mut open).default_width(430.0).show(ctx, |ui| {
            if self.world.nav.checking.is_some() {
                ui.label(t!("Проверяю…"));
            } else if all.is_empty() {
                ui.label(t!("Ошибок нет"));
            }
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (k, f) in all.iter().take(500) {
                    if ui.selectable_label(false, format!("{} {}", self.s.form_id(*k), f.line())).clicked() {
                        go = Some((*k, f.tri.unwrap_or(0)));
                        look = (f.kind != Kind::Parts).then_some(f.at);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(t!("Треугольник №"));
                let r = named(ui.add(egui::TextEdit::singleline(&mut find).desired_width(70.0)), t!("Номер треугольника"));
                if r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter)) {
                    let k = self.world.nav.faces.first().map(|f| f.0).or(self.world.nav.nets.first().map(|n| n.key));
                    go = k.zip(find.trim().parse().ok());
                }
            });
        });
        self.world.nav.find = find;
        if !open {
            self.world.nav.list = false;
        }
        if let Some((k, f)) = go {
            self.nav_show(k, f);
            if let (Some(p), Some(c)) = (look, &mut self.world.cam) { c.target = p }
        }
    }

    pub(super) fn nav_keys(&mut self, ui: &mut Ui) {
        let hit = |m: Modifiers, k: K| ui.input_mut(|i| i.consume_key(m, k));
        let keys = self.bound();
        let ctx = ui.ctx().clone();
        let on = |c: Cmd| keys.hit(&ctx, c);
        let m = &mut self.world.nav;
        let mut act = None;
        if on(Cmd::Nav) { self.world.tool = Tool::Objects; return }
        if on(Cmd::NavJoin) { act = Some(NavDo::Finalize) }
        if on(Cmd::NavCovers) { let r = self.nav_covers(); self.done(r, |_| None); return }
        if on(Cmd::NavCheck) { act = Some(NavDo::Check) }
        if on(Cmd::NavShow) { act = Some(NavDo::ShowNets) }
        if on(Cmd::NavBare) { m.look = if m.look == 2 { 0 } else { 2 } }
        if on(Cmd::NavJump) { act = Some(NavDo::Portal(true)) }
        if on(Cmd::NavPoints) { m.set_part(Part::Vertex) }
        if on(Cmd::NavEdges) { m.set_part(Part::Edge) }
        if on(Cmd::NavFaces) { m.set_part(Part::Face) }
        if on(Cmd::NavLook) { m.look = (m.look + 1) % 3 }
        if on(Cmd::NavHere) { m.here ^= true; m.stamp = None }
        if on(Cmd::NavClear) || hit(Modifiers::NONE, K::Escape) { m.clear() }
        if on(Cmd::NavCreate) { act = Some(NavDo::Create) }
        if on(Cmd::NavWeld) { act = Some(NavDo::Weld) }
        if on(Cmd::NavFlip) { act = Some(NavDo::Flip) }
        if on(Cmd::NavDelete) && m.any() { act = Some(NavDo::Delete) }
        if on(Cmd::NavDrop) { act = Some(if m.part == Part::Face { NavDo::Flood } else { NavDo::Drop }) }
        if on(Cmd::NavInverse) { act = Some(NavDo::Inverse) }
        if on(Cmd::NavHide) { act = Some(NavDo::HideNet) }
        if on(Cmd::NavPrefer) { act = Some(if m.part == Part::Edge { NavDo::Portal(false) } else { NavDo::Flag(flag::PREFERRED) }) }
        if on(Cmd::NavWater) { act = Some(NavDo::Flag(flag::WATER)) }
        if on(Cmd::NavSplit) && m.part == Part::Edge && m.drag.is_none() { act = Some(NavDo::Split) }
        if let Some(a) = act {
            self.nav_do(a);
        }
    }
}

/// Порядок точек по кругу, чтобы четырёхугольник не вышел перекрученным.
fn around(p: &[V3]) -> Vec<usize> {
    let mid: V3 = std::array::from_fn(|i| p.iter().map(|q| q[i]).sum::<f32>() / p.len() as f32);
    let mut v: Vec<usize> = (0..p.len()).collect();
    v.sort_by(|a, b| { let g = |i: usize| (p[i][1] - mid[1]).atan2(p[i][0] - mid[0]); g(*a).total_cmp(&g(*b)) });
    v
}

impl World {
    /// Прячет ли режим навмеша предметы.
    pub(super) fn bare(&self) -> bool {
        self.tool == Tool::Nav && self.nav.look == 2
    }
    /// Место для новых точек, если указателя над окном нет.
    pub fn nav_spot(&self) -> Option<Spot> {
        self.cam.map(|c| Spot { pos: c.target, ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corners_go_around_and_rays_hit() {
        let p = [[0.0, 0.0, 0.0], [10.0, 10.0, 5.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let v = around(&p);
        let area: f32 = (0..4).map(|i| { let (a, b) = (p[v[i]], p[v[(i + 1) % 4]]); a[0] * b[1] - b[0] * a[1] }).sum();
        assert_eq!(area, 200.0, "{v:?}");
        let c = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert_eq!(cross([2.0, 2.0, 7.0], [0.0, 0.0, -1.0], c), Some(7.0));
        assert_eq!((cross([8.0, 8.0, 7.0], [0.0, 0.0, -1.0], c), cross([2.0, 2.0, 7.0], [0.0, 0.0, 1.0], c)), (None, None));
    }
}
