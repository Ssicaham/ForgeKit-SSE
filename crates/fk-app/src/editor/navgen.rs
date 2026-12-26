//! Навмеш, который считает программа: построение, укрытия, вырезание по предмету, упрощение и проверка пути.
//! Столкновения читает поток окна мира, остальное — отдельный поток; интерфейс не ждёт.
use super::navmode::Part;
use super::world::V3;
use super::*;
use crate::jobs::{Job, Poll};
use crate::worldview::{Ask, Survey};
use fk_core::cover;
use fk_core::grow::{grow, Grown, Recipe};
use fk_core::nav::Draft;
use fk_core::navpath::{Hop, Path, Stop, Walker};
use fk_core::world::Spot;
use fk_core::mold::{Mold, Molds};
use fk_core::navtest::{Found, Trial};
use fk_physics::field::probe;
use fk_core::stage::Area;
use fk_core::trim::{self, Hole, Slack};
use fk_physics::pick::Shape;
use fk_render::strokes::Strokes;

#[derive(Clone, Debug, PartialEq)]
enum Want {
    Grow(Key),
    Cover,
    Cut,
    Trial,
}
/// Что рисовать у найденного пути: в CK это «Navmesh Test Mode».
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Paint {
    #[default]
    Way,
    Cost,
    Left,
    Sum,
    Gates,
}
impl Paint {
    const ALL: [Paint; 5] = [Paint::Way, Paint::Cost, Paint::Left, Paint::Sum, Paint::Gates];
    fn title(self) -> &'static str {
        match self { Paint::Way => t!("только путь"), Paint::Cost => t!("сколько пройдено"), Paint::Left => t!("сколько осталось"), Paint::Sum => t!("пройдено и осталось"), Paint::Gates => t!("стороны, через которые прошёл") }
    }
}
enum Out {
    /// Навмеш, несовпавшие точки границы и появится ли пол только позже.
    Grown(Key, Box<Grown>, usize, bool),
    /// Новые черновики и что сказать.
    Changed(&'static str, Vec<(Key, Draft)>, String),
    Path(Box<Path>),
    Found(Box<Found>),
}
enum Stage {
    /// Ждём столкновений от окна мира.
    Asked(u64, Want),
    Busy(Job<anyhow::Result<Out>>),
}
/// Размеры по группам: их запоминает файл настроек.
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved(Vec<f32>);

#[derive(Default)]
pub struct Gen {
    pub open: bool,
    pub recipe: Option<Recipe>,
    pub slack: Slack,
    now: Option<(u64, Stage)>,
    next: u64,
    ground: Option<Arc<Survey>>,
    pub path_open: bool,
    pub from: Option<Stop>,
    pub to: Option<Stop>,
    pub walker: Walker,
    pub path: Option<Path>,
    pub trial: Trial,
    pub paint: Paint,
    /// Расстояние поиска и бегства.
    pub far: f32,
    pub found: Option<Found>,
    /// Правка, для которой путь посчитан.
    path_at: u64,
}
impl Gen {
    pub(super) fn got(&mut self, id: u64, g: Arc<Survey>) {
        if matches!(&self.now, Some((_, Stage::Asked(n, _))) if *n == id) {
            self.ground = Some(g);
        }
    }
    pub fn busy(&self) -> bool {
        self.now.is_some()
    }
    fn file() -> std::path::PathBuf {
        env::config_dir().join("navmesh.ron")
    }
    pub fn recipe(&mut self) -> Recipe {
        *self.recipe.get_or_insert_with(|| {
            let mut r = Recipe::default();
            if let Some(Saved(v)) = std::fs::read_to_string(Gen::file()).ok().and_then(|t| ron::from_str(&t).ok()) {
                if let Some([a, b, c, d, e, f, g, h]) = v.first_chunk().filter(|_| v.iter().all(|x| x.is_finite())) {
                    (r.radius, r.height, r.climb, r.slope, r.cell, r.drift, r.level, r.least) = (*a, *b, *c, *d, e.max(2.0), *f, *g, *h);
                }
                // Этих двух в прежних файлах нет.
                if let [crack, start] = v.get(8..).unwrap_or_default() {
                    (r.crack, r.start) = (crack.clamp(0.0, 64.0), *start != 0.0);
                }
            }
            r
        })
    }
    /// Линия пути.
    pub fn draw(&self, out: &mut Strokes) {
        let up = |p: V3| [p[0], p[1], p[2] + 12.0];
        let mut cross = |p: V3, c: [f32; 4]| for d in [[24.0, 0.0, 0.0], [0.0, 24.0, 0.0], [0.0, 0.0, 60.0]] {
            let q = |s: f32| up([p[0] + d[0] * s, p[1] + d[1] * s, p[2] + d[2] * s]);
            out.top_lines.push(([q(if d[2] > 0.0 { 0.0 } else { -1.0 }), q(1.0)], c));
        };
        if let Some(s) = self.from { cross(s.at, [0.3, 1.0, 0.4, 1.0]) }
        if let Some(s) = self.to { cross(s.at, [1.0, 0.4, 0.3, 1.0]) }
        if let Some(f) = &self.found {
            for (c, ok) in &f.faces { out.top_faces.push((c.map(up), if *ok { [0.2, 0.9, 0.3, 0.35] } else { [0.95, 0.2, 0.15, 0.35] })) }
            for (a, b, ok) in &f.lines { out.top_lines.push(([up(*a), up(*b)], if *ok { [0.35, 1.0, 0.45, 1.0] } else { [1.0, 0.3, 0.2, 1.0] })) }
        }
        if let (Some(p), Paint::Gates) = (&self.path, self.paint) { out.top_lines.extend(p.gates.iter().map(|g| ([up(g.0), up(g.1)], [0.3, 0.8, 1.0, 1.0]))) }
        if let Some(p) = self.path.as_ref().or(self.found.as_ref().and_then(|f| f.path.as_ref())) {
            let c = if p.whole { [0.35, 1.0, 0.45, 1.0] } else { [1.0, 0.65, 0.15, 1.0] };
            for l in p.legs.iter().flat_map(|l| l.windows(2)) {
                out.top_lines.push(([up(l[0]), up(l[1])], c));
            }
            for w in p.legs.windows(2).zip(&p.hops).filter(|w| !matches!(w.1, Hop::Door(_))).map(|w| w.0) {
                if let (Some(a), Some(b)) = (w[0].last(), w[1].first()) { out.top_lines.push(([up(*a), up(*b)], [1.0, 0.4, 1.0, 1.0])) }
            }
        }
    }
}

fn g_sees(g: &Gen) -> bool {
    g.trial.sees()
}
/// Файл образцов навмеша. Испорченный не теряется: программа о нём скажет и не станет писать поверх.
fn molds_file() -> std::path::PathBuf {
    env::config_dir().join("navmesh-samples.ron")
}
pub(super) fn molds() -> anyhow::Result<Molds> {
    match std::fs::read_to_string(molds_file()) {
        Ok(t) => ron::from_str(&t).map_err(|e| anyhow::anyhow!(tf!("файл образцов навмеша повреждён: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Molds::default()),
        Err(e) => Err(e.into()),
    }
}
fn keep_molds(m: &Molds) -> anyhow::Result<()> {
    let f = molds_file();
    std::fs::create_dir_all(f.parent().unwrap())?;
    let tmp = f.with_extension("tmp");
    std::fs::write(&tmp, ron::to_string(m)?)?;
    Ok(std::fs::rename(tmp, f)?)
}
/// Где предмет стоит на этом навмеше.
fn holes(d: &Draft, bodies: &[(Vec<V3>, Vec<[u32; 3]>)], r: &Recipe) -> Vec<Hole> {
    bodies.iter().flat_map(|(v, t)| {
        let end = |i: usize, f: fn(f32, f32) -> f32| v.iter().map(|p| p[i]).reduce(f).unwrap_or(0.0);
        let (lo, hi): (V3, V3) = (std::array::from_fn(|i| end(i, f32::min)), std::array::from_fn(|i| end(i, f32::max)));
        // Пол под предметом: среднее место треугольников, которые он накрывает и до которых достаёт по высоте.
        let mut z: Vec<f32> = (0..d.faces.len()).filter_map(|f| {
            let c = d.corners(f);
            let over = (0..2).all(|i| c.iter().any(|p| p[i] > lo[i] - r.radius) && c.iter().any(|p| p[i] < hi[i] + r.radius));
            let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]];
            let at = fk_core::nav::height(c, mid).unwrap_or_else(|| d.middle(f)[2]);
            (over && at < hi[2] - 4.0 && at > lo[2] - r.height).then_some(at)
        }).collect();
        z.sort_by(f32::total_cmp);
        let Some(z) = z.get(z.len() / 2).copied() else { return vec![] };
        // Порог, через который перешагивают, не мешает.
        let step = r.climb.min((hi[2] - z) / 2.0).max(1.0);
        trim::footprint(v, t, z + step, z + r.height, r.radius).into_iter().map(|ring| Hole { ring, low: z - 72.0, high: z + 72.0 }).collect()
    }).collect()
}

impl Editor {
    fn nav_cell(&self) -> Option<(Key, Option<(i32, i32)>)> {
        let s = self.world.stage.as_ref()?;
        match s.area {
            Area::Outside(_, g) => s.cells.iter().find(|c| c.0 == Some(g)).map(|c| (c.1, Some(g))),
            Area::Inside(_) => s.cells.first().map(|c| (c.1, None)),
        }
    }
    fn nav_ask(&mut self, want: Want) -> anyhow::Result<()> {
        use anyhow::{ensure, Context};
        ensure!(!self.world.nav.calc.busy(), t!("прошлый расчёт ещё идёт"));
        let (cell, square) = self.nav_cell().context(t!("ячейка не открыта"))?;
        let only = if want == Want::Cut { self.world.picked.clone() } else { vec![] };
        let (layers, seeds) = (self.s.walk_layers(), self.s.arrivals(cell));
        let calc = &mut self.world.nav.calc;
        calc.next += 1;
        calc.ground = None;
        let ask = Ask { id: calc.next, square, layers, seeds, only, start: calc.recipe().start };
        calc.now = Some((self.s.revision, Stage::Asked(ask.id, want)));
        self.world.crew().context(t!("окно мира не работает"))?.ask(ask);
        Ok(())
    }
    pub fn nav_grow(&mut self) -> anyhow::Result<()> {
        use anyhow::Context;
        let (cell, _) = self.nav_cell().context(t!("ячейка не открыта"))?;
        self.nav_ask(Want::Grow(cell))
    }
    pub fn nav_covers(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.world.nav.nets.is_empty(), t!("в ячейке нет навмеша"));
        self.nav_ask(Want::Cover)
    }
    pub fn nav_cut(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.world.picked.is_empty(), t!("сначала выберите предметы в обычном режиме (Ctrl+E), потом вернитесь к навмешу"));
        self.nav_ask(Want::Cut)
    }
    /// Навмеши, которые правит команда для всей ячейки.
    fn nav_own(&self) -> Vec<(Key, Draft)> {
        let Some((cell, _)) = self.nav_cell() else { return vec![] };
        self.world.nav.nets.iter().filter(|n| n.cell == cell && !self.world.nav.hidden.contains(&n.key)).map(|n| (n.key, (*n.d).clone())).collect()
    }
    /// Убрать лишние треугольники: у выбранных или во всей ячейке.
    pub fn nav_simplify(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.world.nav.calc.busy(), t!("прошлый расчёт ещё идёт"));
        let faces = self.world.nav.faces.clone();
        let nets: Vec<(Key, Draft)> = if faces.is_empty() { self.nav_own() } else { self.world.nav.nets.iter().filter(|n| faces.iter().any(|f| f.0 == n.key)).map(|n| (n.key, (*n.d).clone())).collect() };
        anyhow::ensure!(!nets.is_empty(), t!("в ячейке нет навмеша"));
        let slack = self.world.nav.calc.slack;
        let job = Job::spawn(&self.work.ctx, move || {
            let (mut gone, mut all, mut v) = (0, 0, vec![]);
            for (k, mut d) in nets {
                let only = faces.iter().filter(|f| f.0 == k).map(|f| f.1).collect::<rustc_hash::FxHashSet<_>>();
                all += d.faces.len();
                let n = trim::simplify(&mut d, (!faces.is_empty()).then_some(&only), &slack);
                gone += n;
                if n > 0 { v.push((k, d)) }
            }
            Ok(Out::Changed(t!("упростить"), v, tf!("Убрано треугольников: {gone} из {all}")))
        });
        self.world.nav.calc.now = Some((self.s.revision, Stage::Busy(job)));
        Ok(())
    }
    /// Поставить начало или конец пути на выбранный треугольник.
    pub fn nav_end(&mut self, start: bool) -> anyhow::Result<()> {
        use anyhow::Context;
        let (k, f) = *self.world.nav.faces.iter().next().filter(|_| self.world.nav.faces.len() == 1).context(t!("выберите один треугольник"))?;
        let at = self.world.nav.nets.iter().find(|n| n.key == k).filter(|n| f < n.d.faces.len()).map(|n| n.d.middle(f)).context(t!("такого треугольника нет"))?;
        let g = &mut self.world.nav.calc;
        let s = Some(Stop { nav: k, tri: f, at });
        if start { g.from = s } else { g.to = s }
        (g.path, g.found, g.path_open) = (None, None, true);
        self.nav_path()
    }
    /// Пересчитать пробу после смены её вида или точек.
    pub fn nav_test(&mut self, t: Trial) -> anyhow::Result<()> {
        let g = &mut self.world.nav.calc;
        (g.trial, g.path, g.found) = (t, None, None);
        self.nav_path()
    }
    fn nav_path(&mut self) -> anyhow::Result<()> {
        let g = &mut self.world.nav.calc;
        if g.far == 0.0 { g.far = 2000.0 }
        let g = &self.world.nav.calc;
        if g.trial != Trial::Path {
            if g.from.is_none() || g.trial.needs_end() && g.to.is_none() || g.busy() { return Ok(()) }
            self.world.nav.calc.path_at = self.s.revision;
            if g_sees(&self.world.nav.calc) { return self.nav_ask(Want::Trial) }
            let j = self.nav_trial(None);
            self.world.nav.calc.now = Some((self.s.revision, Stage::Busy(j)));
            return Ok(());
        }
        let (Some(a), Some(b), false) = (g.from, g.to, g.busy()) else { return Ok(()) };
        let (w, snap, rev) = (g.walker, self.s.snapshot(), self.s.revision);
        // После правки номера треугольников другие, а места прежние.
        let job = Job::spawn(&self.work.ctx, move || {
            let fresh = |s: Stop| match snap.parent(s.nav) { Some((c, _)) => snap.stop_at(c, s.at).ok_or_else(|| anyhow::anyhow!(t!("под началом или концом пути больше нет навмеша"))), None => anyhow::bail!(t!("навмеша, на котором стоял конец пути, больше нет")) };
            Ok(Out::Path(Box::new(snap.find_path(fresh(a)?, fresh(b)?, w)?)))
        });
        self.world.nav.calc.path_at = rev;
        self.world.nav.calc.now = Some((rev, Stage::Busy(job)));
        Ok(())
    }

    /// Проба поведения в фоне. `ground` — столкновения сцены: без них не узнать, что закрывает обзор.
    fn nav_trial(&mut self, ground: Option<Arc<Survey>>) -> Job<anyhow::Result<Out>> {
        let g = &self.world.nav.calc;
        let (a, b, w, what, far) = (g.from, g.to, g.walker, g.trial, g.far);
        let snap = self.s.snapshot();
        Job::spawn(&self.work.ctx, move || {
            let fresh = |s: Stop| match snap.parent(s.nav) { Some((c, _)) => snap.stop_at(c, s.at).unwrap_or(s), None => s };
            let a = fresh(a.ok_or_else(|| anyhow::anyhow!(t!("поставьте первую точку")))?);
            let shape = ground.map(|g| Shape::mesh(g.terrain.verts.clone(), g.terrain.tris.clone()));
            let ray = shape.as_ref().map(probe);
            Ok(Out::Found(Box::new(snap.try_nav(what, a, b.map(fresh), w, far, ray.as_ref().map(|r| r as _))?)))
        })
    }

    /// Каждый кадр: запустить следующий шаг и забрать готовое.
    pub(super) fn nav_gen_tick(&mut self) {
        let Some((rev, st)) = self.world.nav.calc.now.take() else {
            // Правка могла открыть или закрыть дорогу.
            let g = &self.world.nav.calc;
            if g.path_open && (g.path.is_some() || g.found.is_some()) && g.path_at != self.s.revision {
                let r = self.nav_path();
                self.done(r, |_| None);
            }
            return;
        };
        match st {
            Stage::Asked(id, want) => {
                let Some(g) = self.world.nav.calc.ground.take() else {
                    if self.world.crew().is_some() { self.world.nav.calc.now = Some((rev, Stage::Asked(id, want))) }
                    return;
                };
                let r = self.nav_start(want, g);
                if let Some(j) = self.done(r, |_| None) { self.world.nav.calc.now = Some((rev, Stage::Busy(j))) }
            }
            Stage::Busy(j) => match j.poll() {
                Poll::Wait => self.world.nav.calc.now = Some((rev, Stage::Busy(j))),
                Poll::Dead => self.say(t!("Расчёт навмеша прервался, подробности в crash.log"), true),
                Poll::Ready(r) => {
                    let r = r.and_then(|o| self.nav_finish(rev, o));
                    self.done(r, |t| t.clone());
                    self.s.seal();
                }
            },
        }
    }
    fn nav_start(&mut self, want: Want, g: Arc<Survey>) -> anyhow::Result<Job<anyhow::Result<Out>>> {
        let recipe = self.world.nav.calc.recipe();
        let slack = self.world.nav.calc.slack;
        Ok(match want {
            Want::Grow(cell) => {
                let square = self.nav_cell().and_then(|c| c.1);
                let home = self.s.blank_nav(cell).home();
                let near: Vec<Draft> = self.s.navs_around(cell).into_iter().filter_map(|k| self.s.draft(k).ok()).collect();
                Job::spawn(&self.work.ctx, move || {
                    let mut t = g.terrain.clone();
                    t.near = near.iter().flat_map(|d| d.rim().into_iter().map(move |(f, e)| { let c = d.corners(f); (c[e], c[(e + 1) % 3]) })).collect();
                    // Снаружи подробность помещения не нужна: ячейка намного больше комнаты.
                    let r = if square.is_some() { recipe.outside() } else { recipe };
                    let mut n = grow(&t, &r, square, home)?;
                    let mut lone = 0;
                    if let Some(s) = square { lone = trim::match_border(&mut n.draft, s, &near.iter().collect::<Vec<_>>())?.1 }
                    Ok(Out::Grown(cell, Box::new(n), lone, g.bare))
                })
            }
            Want::Trial => self.nav_trial(Some(g)),
            Want::Cover => {
                let nets = self.nav_own();
                Job::spawn(&self.work.ctx, move || {
                    let w = Shape::mesh(g.terrain.verts.clone(), g.terrain.tris.clone());
                    let mut n = (0, 0);
                    let v = nets.into_iter().filter_map(|(k, d)| { let mut new = d.clone(); let (a, b) = cover::find(&mut new, &probe(&w), &Default::default()); n = (n.0 + a, n.1 + b); (new != d).then_some((k, new)) }).collect();
                    Ok(Out::Changed(t!("найти укрытия"), v, tf!("Сторон с укрытием: {}, обрывов: {}", n.0, n.1)))
                })
            }
            Want::Cut => {
                anyhow::ensure!(!g.bodies.is_empty(), t!("у выбранных предметов нет столкновений: вырезать нечего"));
                let nets: Vec<(Key, Draft)> = self.world.nav.nets.iter().map(|n| (n.key, (*n.d).clone())).collect();
                Job::spawn(&self.work.ctx, move || {
                    let mut v = vec![];
                    for (k, mut d) in nets {
                        let h = holes(&d, &g.bodies, &recipe);
                        if trim::cut(&mut d, &h, &slack)? { v.push((k, d)) }
                    }
                    anyhow::ensure!(!v.is_empty(), t!("выбранные предметы навмеша не касаются"));
                    Ok(Out::Changed(t!("вырезать по предмету"), v, t!("Место под предметами вырезано").into()))
                })
            }
        })
    }
    fn nav_finish(&mut self, rev: u64, o: Out) -> anyhow::Result<Option<String>> {
        match o {
            Out::Grown(cell, n, lone, bare) => {
                let (t, parts, gone) = (n.draft.faces.len(), n.parts, n.dropped);
                let (_, j) = self.s.replace_navs(cell, &n.draft)?;
                self.world.nav.clear();
                self.nav_torn(&n.draft, &n.flaws);
                let mut s = tf!("Навмеш построен: треугольников {t}, кусков {parts}. Переходов к соседям {}, дверей {}", j.links, j.doors);
                let torn = n.flaws.iter().filter(|f| f.kind == fk_core::navcheck::Kind::Tear).count();
                if torn > 0 { s += &tf!(". Разрывов: {torn}, они обведены красным и записаны в журнал") }
                if bare { s += t!(". В начале игры у входа нет пола, поэтому взяты и объекты, которые появятся позже") }
                if gone > 0 { s += &tf!(". Недоступных мест отброшено: {gone}") }
                if j.lost > 0 { s += &tf!(". Дверей без навмеша рядом: {}", j.lost) }
                if lone > 0 { s += &tf!(". Точек на границе, не совпавших с соседом: {lone}") }
                Ok(Some(s))
            }
            Out::Changed(what, v, said) => {
                anyhow::ensure!(rev == self.s.revision, t!("пока шёл расчёт, плагин изменился. Повторите"));
                let keys: Vec<Key> = v.iter().map(|x| x.0).collect();
                let mut new: std::collections::HashMap<Key, Draft> = v.into_iter().collect();
                if !keys.is_empty() { self.s.edit_navs(&keys, what, |k, d| { *d = new.remove(&k).unwrap(); Ok(()) })? }
                self.world.nav.clear();
                Ok(Some(said))
            }
            Out::Path(p) => {
                self.world.nav.calc.path = Some(*p);
                Ok(None)
            }
            Out::Found(f) => {
                self.world.nav.calc.found = Some(*f);
                Ok(None)
            }
        }
    }

    pub(super) fn nav_gen_ui(&mut self, ctx: &egui::Context) {
        if self.world.nav.calc.open {
            let was = self.world.nav.calc.recipe();
            let (mut r, mut open, mut go) = (was, true, false);
            let busy = self.world.nav.calc.busy();
            let has = !self.world.nav.nets.is_empty();
            egui::Window::new(t!("Построить навмеш")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(t!("По столкновениям предметов и земле. Двери считаются открытыми."));
                egui::Grid::new("recipe").num_columns(2).show(ui, |ui| {
                    let mut row = |t: &str, h: &str, v: &mut f32, lo: f32, hi: f32, end: &str| {
                        ui.label(t).on_hover_text(h);
                        named(ui.add(egui::DragValue::new(v).range(lo..=hi).speed(0.5).suffix(end)), t);
                        ui.end_row();
                    };
                    row(t!("Отступ от стен"), t!("Насколько навмеш не доходит до стен и мебели"), &mut r.radius, 0.0, 200.0, "");
                    row(t!("Рост"), t!("Ниже этого потолка человек не пройдёт"), &mut r.height, 32.0, 1000.0, "");
                    row(t!("Ступень"), t!("На такую высоту ещё можно шагнуть"), &mut r.climb, 0.0, 128.0, "");
                    row(t!("Щель в полу"), t!("Зазоры между деталями набора не шире этого считаются полом. 0 — не закрывать"), &mut r.crack, 0.0, 64.0, "");
                    row(t!("Крутизна склона"), t!("Круче не поднимаются"), &mut r.slope, 5.0, 85.0, "°");
                    row(t!("Точность"), t!("Размер клетки разбора: меньше — точнее и дольше. Снаружи берётся в два с половиной раза крупнее"), &mut r.cell, 3.0, 64.0, "");
                    row(t!("Гладкость края"), t!("Насколько край может отойти от настоящего контура"), &mut r.drift, 1.0, 100.0, "");
                    row(t!("Гладкость пола"), t!("Насколько поверхность может отойти от пола"), &mut r.level, 1.0, 100.0, "");
                });
                ui.checkbox(&mut r.islands, t!("Оставлять места, куда не дойти")).on_hover_text(t!("Крыши, столы, уступы. Обычно остаётся только то, где стоят NPC, мебель и двери"));
                ui.checkbox(&mut r.start, t!("Зависимые объекты — как в начале игры")).on_hover_text(t!("Объекты с Enable Parent: брать те, что есть в мире с самого начала; доски и балки, которые потом исчезнут, проходу не мешают. Если выключить, учитывается только собственный флажок Initially Disabled, а комнаты-варианты на одном месте накрываются все"));
                if has { ui.weak(t!("Прежний навмеш ячейки будет заменён. Отмена — Ctrl+Z.")); }
                ui.horizontal(|ui| {
                    go = ui.add_enabled(!busy, egui::Button::new(t!("Построить"))).clicked();
                    if ui.button(t!("Как было")).on_hover_text(t!("Вернуть обычные размеры")).clicked() { r = Recipe::default() }
                    if busy { ui.spinner(); }
                });
            });
            self.world.nav.calc.open = open;
            if r != was {
                self.world.nav.calc.recipe = Some(r);
                let t = ron::to_string(&Saved(vec![r.radius, r.height, r.climb, r.slope, r.cell, r.drift, r.level, r.least, r.crack, r.start as u8 as f32])).unwrap();
                let _ = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(Gen::file(), t));
            }
            if go {
                let r = self.nav_grow();
                self.done(r, |_| None);
            }
        }
        if !self.world.nav.calc.path_open {
            return;
        }
        let (mut open, mut act) = (true, None);
        let one = self.world.nav.faces.len() == 1;
        let mut w = self.world.nav.calc.walker;
        let (mut trial, mut paint, mut far) = { let g = &self.world.nav.calc; (g.trial, g.paint, if g.far == 0.0 { 2000.0 } else { g.far }) };
        let was = (trial, far);
        egui::Window::new(t!("Проверка пути")).open(&mut open).collapsible(false).resizable(false).default_width(340.0).default_pos(ctx.content_rect().right_top() + egui::vec2(-370.0, 90.0)).show(ctx, |ui| {
            let g = &self.world.nav.calc;
            ui.horizontal(|ui| {
                ui.label(t!("Проба"));
                named(egui::ComboBox::from_id_salt("trial").width(200.0).selected_text(trial.title()).show_ui(ui, |ui| for t in Trial::ALL { ui.selectable_value(&mut trial, t, t.title()); }).response, t!("Проба"));
            });
            ui.weak(trial.about());
            let name = |s: &Option<Stop>| s.map_or(t!("не задано").to_string(), |s| format!("{} №{}", self.s.form_id(s.nav), s.tri));
            let ends = if trial == Trial::Path || trial == Trial::Straight || trial == Trial::Sight { [t!("Отсюда:"), t!("Сюда:")] } else { [t!("NPC:"), t!("Враг:")] };
            for (t, s, start) in [(ends[0], &g.from, true), (ends[1], &g.to, false)].into_iter().take(if trial == Trial::Near { 1 } else { 2 }) {
                ui.horizontal(|ui| {
                    ui.label(t);
                    ui.label(name(s));
                    if ui.add_enabled(one, egui::Button::new(if start { t!("Начало здесь") } else { t!("Конец здесь") })).on_disabled_hover_text(t!("Выберите один треугольник (T)")).clicked() { act = Some(start) }
                });
            }
            ui.checkbox(&mut w.large, t!("Крупное существо"));
            ui.checkbox(&mut w.dry, t!("Не заходит в воду"));
            if trial == Trial::Path {
                ui.checkbox(&mut w.no_doors, t!("Не выходит через двери с переходом"));
                ui.checkbox(&mut w.no_jumps, t!("Не прыгает"));
                ui.horizontal(|ui| {
                    ui.label(t!("Показать"));
                    named(egui::ComboBox::from_id_salt("paint").width(200.0).selected_text(paint.title()).show_ui(ui, |ui| for p in Paint::ALL { ui.selectable_value(&mut paint, p, p.title()); }).response, t!("Что показать у пути")).on_hover_text(t!("Цвет от синего к красному: чем краснее, тем дальше или дороже"));
                });
            } else if matches!(trial, Trial::Cover | Trial::Flee | Trial::Hide | Trial::Sight) {
                ui.horizontal(|ui| {
                    ui.label(if trial == Trial::Flee { t!("Убежать на") } else { t!("Не дальше") });
                    named(ui.add(egui::DragValue::new(&mut far).range(200.0..=20_000.0).speed(20.0)), t!("Расстояние пробы"));
                });
            }
            ui.separator();
            if trial != Trial::Path {
                match &g.found {
                    _ if g.busy() => { ui.spinner(); }
                    Some(f) => { ui.colored_label(if f.good { OKC } else { ERR }, &f.said); }
                    None => { ui.weak(t!("Выберите треугольник (T) и поставьте точки.")); }
                }
                return;
            }
            match &g.path {
                _ if g.busy() => { ui.spinner(); }
                None => { ui.weak(t!("Конец пути можно поставить и в другой ячейке: откройте её и вернитесь сюда.")); }
                Some(p) => {
                    let doors: Vec<String> = p.hops.iter().filter_map(|h| if let Hop::Door(d) = h { Some(self.s.form_id(*d)) } else { None }).collect();
                    let jumps = p.hops.len() - doors.len();
                    if p.whole { ui.colored_label(egui::Color32::from_rgb(110, 210, 120), tf!("Дойдёт: {:.0} единиц, треугольников {}", p.length, p.tris.len())); } else {
                        ui.colored_label(ERR, if p.gap < 1e30 { tf!("Не дойдёт: ближе {:.0} единиц к цели не подобраться", p.gap) } else { t!("Не дойдёт: конец пути в другом месте, а двери туда не ведут").to_string() });
                        ui.weak(tf!("Отсюда доступно треугольников: {}", p.seen));
                    }
                    if !doors.is_empty() { ui.label(tf!("Через двери: {}", doors.join(", "))); }
                    if jumps > 0 { ui.label(tf!("Прыжков: {jumps}")); }
                }
            }
        });
        let changed = w != self.world.nav.calc.walker || far != was.1;
        let g = &mut self.world.nav.calc;
        (g.walker, g.path_open, g.paint, g.far) = (w, open, paint, far);
        if !open {
            (g.from, g.to, g.path, g.found) = (None, None, None, None);
            return;
        }
        if trial != was.0 {
            let r = self.nav_test(trial);
            self.done(r, |_| None);
            return;
        }
        let r = match act { Some(start) => self.nav_end(start), None if changed => self.nav_path(), None => Ok(()) };
        self.done(r, |_| None);
    }
    /// Запомнить выбранные треугольники как навмеш выбранного предмета.
    pub fn nav_mold(&mut self) -> anyhow::Result<()> {
        use anyhow::Context;
        let [k] = self.world.picked[..] else { anyhow::bail!(t!("выберите один предмет в обычном режиме (Ctrl+E), потом вернитесь к навмешу и выберите треугольники вокруг него")) };
        let p = self.s.placed(k).context(t!("это не объект мира"))?;
        let base = p.base.context(t!("у объекта нет базовой записи"))?;
        let faces = self.world.nav.faces.clone();
        let one = faces.iter().next().map(|f| f.0).filter(|n| faces.iter().all(|f| f.0 == *n)).context(t!("выберите треугольники одного навмеша"))?;
        let m = Mold::take(&self.s.draft(one)?, &faces.iter().map(|f| f.1).collect::<Vec<_>>(), &p.spot)?;
        let (n, name) = (m.faces.len(), self.s.mold_name(base).context(t!("у объекта нет базовой записи"))?);
        let mut all = molds()?;
        all.0.insert(name, m);
        keep_molds(&all)?;
        let what = self.s.row(base).map(|r| r.edid.to_string()).unwrap_or_default();
        self.say(tf!("Образец запомнен: {what}, треугольников {n}"), false);
        Ok(())
    }
    /// Поставить образцы под выбранные предметы, а если ничего не выбрано — под все предметы ячейки, у которых они есть.
    pub fn nav_press(&mut self, fill: bool) -> anyhow::Result<()> {
        use anyhow::Context;
        anyhow::ensure!(!self.world.nav.calc.busy(), t!("прошлый расчёт ещё идёт"));
        let (cell, _) = self.nav_cell().context(t!("ячейка не открыта"))?;
        let all = molds()?;
        let from: Vec<Key> = if self.world.picked.is_empty() { self.s.placed_in(cell).into_iter().map(|p| p.key).collect() } else { self.world.picked.clone() };
        let want: Vec<(Spot, Mold)> = from.into_iter().filter_map(|k| { let p = self.s.placed(k)?; Some((p.spot, all.0.get(&self.s.mold_name(p.base?)?)?.clone())) }).collect();
        anyhow::ensure!(!want.is_empty(), t!("у этих предметов нет образцов навмеша"));
        let nets = self.nav_own();
        anyhow::ensure!(!nets.is_empty(), t!("в ячейке нет навмеша"));
        let slack = self.world.nav.calc.slack;
        let job = Job::spawn(&self.work.ctx, move || {
            let mut nets: Vec<(Key, Draft, bool)> = nets.into_iter().map(|(k, d)| (k, d, false)).collect();
            let (mut n, mut lost) = (0, 0);
            for (at, m) in &want {
                let mut hit = false;
                for (_, d, dirty) in &mut nets {
                    // Образец ставится в тот навмеш, которого касается; второй раз его треугольники не нужны.
                    let mut try_it = d.clone();
                    if m.press(&mut try_it, at, fill && !hit, &slack)? {
                        (*d, *dirty, hit) = (try_it, true, true);
                    }
                }
                if hit { n += 1 } else { lost += 1 }
            }
            anyhow::ensure!(n > 0, t!("образцы навмеша не касаются"));
            let mut say = tf!("Образцы поставлены: {n}");
            if lost > 0 { say += &tf!(". Не касаются навмеша: {lost}") }
            Ok(Out::Changed(t!("навмеш по образцам"), nets.into_iter().filter(|x| x.2).map(|x| (x.0, x.1)).collect(), say))
        });
        self.world.nav.calc.now = Some((self.s.revision, Stage::Busy(job)));
        Ok(())
    }
    /// Команда для навмеша открытой ячейки.
    fn nav_here(&mut self, f: impl FnOnce(&mut Session, Key) -> anyhow::Result<String>) -> anyhow::Result<()> {
        use anyhow::Context;
        let (cell, _) = self.nav_cell().context(t!("ячейка не открыта"))?;
        let t = f(&mut self.s, cell)?;
        self.world.nav.clear();
        self.say(t, false);
        Ok(())
    }
    /// Кнопки построения в панели навмеша.
    pub(super) fn nav_gen_bar(&mut self, ui: &mut Ui) {
        let busy = self.world.nav.calc.busy();
        let picked = self.world.picked.len();
        let mut act: Option<fn(&mut Editor) -> anyhow::Result<()>> = None;
        let keys = self.bound();
        ui.menu_button(t!("Построить"), |ui| {
            if ui.button(t!("Навмеш ячейки…")).on_hover_text(t!("По столкновениям предметов и земле, как Recast Based Generation в CK")).clicked() { self.world.nav.calc.open = true }
            if ui.add_enabled(!busy, egui::Button::new(t!("Найти укрытия")).shortcut_text(keys.text(Cmd::NavCovers))).on_hover_text(t!("Измерить стены вдоль края навмеша и найти обрывы")).clicked() { act = Some(Editor::nav_covers) }
            if ui.add_enabled(!busy && picked > 0, egui::Button::new(tf!("Вырезать по предмету ({picked})"))).on_hover_text(t!("Убрать навмеш под выбранными предметами, с отступом от стен")).on_disabled_hover_text(t!("Выберите предметы в обычном режиме (Ctrl+E), потом вернитесь сюда")).clicked() { act = Some(Editor::nav_cut) }
            ui.separator();
            if ui.add_enabled(!busy, egui::Button::new(t!("Упростить"))).on_hover_text(t!("Убрать лишние треугольники: у выбранных, а без выбора — во всей ячейке")).clicked() { act = Some(Editor::nav_simplify) }
            ui.horizontal(|ui| {
                ui.label(t!("пол ±"));
                named(ui.add(egui::DragValue::new(&mut self.world.nav.calc.slack.level).range(0.5..=100.0).speed(0.2)), t!("Допуск по высоте"));
                ui.label(t!("край ±"));
                named(ui.add(egui::DragValue::new(&mut self.world.nav.calc.slack.drift).range(0.1..=100.0).speed(0.2)), t!("Допуск по краю"));
            });
        });
        let faces: Vec<(Key, usize)> = self.world.nav.faces.iter().copied().collect();
        ui.menu_button(t!("Ячейка"), |ui| {
            let one = faces.first().map(|f| f.0).filter(|k| faces.iter().all(|f| f.0 == *k));
            if ui.add_enabled(one.is_some(), egui::Button::new(t!("Отделить выбранное в свой навмеш"))).on_hover_text(t!("Проход между ними остаётся")).clicked() {
                act = Some(|e| {
                    let v: Vec<(Key, usize)> = e.world.nav.faces.iter().copied().collect();
                    let k = v[0].0;
                    e.s.part_nav(k, &v.iter().map(|f| f.1).collect::<Vec<_>>())?;
                    e.world.nav.clear();
                    Ok(())
                });
            }
            if ui.button(t!("Убрать острова")).on_hover_text(t!("Куски, с которых никуда не уйти")).clicked() { act = Some(|e| e.nav_here(|s, c| s.drop_islands(&[c], false).map(|n| tf!("Убрано кусков: {}", n.1)))) }
            if ui.button(t!("Убрать все укрытия")).clicked() { act = Some(|e| e.nav_here(|s, c| s.clear_covers(&[c], false).map(|n| tf!("Укрытия убраны у навмешей: {n}")))) }
            if ui.button(t!("Удалить навмеш ячейки")).clicked() { act = Some(|e| e.nav_here(|s, c| s.clear_navs(&[c], false).map(|n| tf!("Удалено навмешей: {n}")))) }
            ui.separator();
            ui.weak(t!("Навмеш по образцу предмета"));
            if ui.add_enabled(one.is_some() && self.world.picked.len() == 1, egui::Button::new(t!("Запомнить выбранное как образец"))).on_hover_text(t!("Выбранные треугольники запомнятся для выбранного предмета и встанут под каждый такой же")).on_disabled_hover_text(t!("Нужны один выбранный предмет и треугольники одного навмеша")).clicked() { act = Some(|e| e.nav_mold()) }
            if ui.button(t!("Поставить по образцам")).on_hover_text(t!("Под выбранные предметы, а без выбора — под все в ячейке, у которых есть образец")).clicked() { act = Some(|e| e.nav_press(true)) }
            if ui.button(t!("Вырезать по образцам")).on_hover_text(t!("Только убрать навмеш на месте образца")).clicked() { act = Some(|e| e.nav_press(false)) }
            ui.separator();
            if ui.button(t!("Пометить построенным автоматически")).on_hover_text(t!("Построение мира вправе заменить такой навмеш")).clicked() { act = Some(|e| e.nav_here(|s, c| s.mark_auto(&[c], true).map(|n| tf!("Помечено навмешей: {n}")))) }
            if ui.button(t!("Снять пометку")).on_hover_text(t!("Навмеш считается сделанным вручную")).clicked() { act = Some(|e| e.nav_here(|s, c| s.mark_auto(&[c], false).map(|n| tf!("Пометка снята у навмешей: {n}")))) }
        });
        if ui.selectable_label(self.world.nav.calc.path_open, t!("Проверить путь")).on_hover_text(t!("Дойдёт ли NPC от одного треугольника до другого, в том числе через двери")).clicked() {
            self.world.nav.calc.path_open ^= true;
            self.world.nav.set_part(Part::Face);
        }
        if busy { ui.spinner(); }
        if let Some(f) = act {
            let r = f(self);
            self.done(r, |_| None);
        }
    }
}
