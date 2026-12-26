//! Работа сразу над многими ячейками: столкновения моделей читаются один раз, ячейки считаются на всех ядрах.
use crate::pick::Shape;
use crate::survey;
use fk_core::cover;
use fk_core::grow::{grow, Grown, Recipe};
use fk_core::nav::Draft;
use fk_core::session::{Key, Session};
use fk_core::stage::{Area, Look, Looks};
use fk_core::tops::Tops;
use fk_core::world::Placed;
use fk_core::trim::match_border;
use fk_model::assets::Assets;
use fk_model::making::Course;
use fk_model::solid::Solids;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, RwLock};

type V3 = [f32; 3];
type Grid = (i32, i32);

/// Столкновения моделей, прочитанные один раз.
#[derive(Default)]
pub struct Store(RwLock<FxHashMap<u64, Arc<Solids>>>);
impl Store {
    /// Столкновения этих описаний; у кого их нет, того нет и в ответе.
    pub fn get(&self, a: &Assets, looks: &[Arc<Look>]) -> FxHashMap<u64, Arc<Solids>> {
        let need: Vec<&Arc<Look>> = { let known = self.0.read().unwrap_or_else(|e| e.into_inner()); looks.iter().filter(|l| !known.contains_key(&l.id)).collect() };
        if !need.is_empty() {
            let new: Vec<(u64, Arc<Solids>)> = need.par_iter().filter_map(|l| {
                let b = a.read(&Assets::normal(&l.path, "meshes")).ok()??;
                let n = fk_model::nif::Nif::read(&b).ok()?;
                let (at, _) = fk_model::scene::walk(&n, &Default::default(), &Default::default(), &Default::default());
                Some((l.id, Arc::new(Solids::new(&n, &at))))
            }).collect();
            self.0.write().unwrap_or_else(|e| e.into_inner()).extend(new);
        }
        let known = self.0.read().unwrap_or_else(|e| e.into_inner());
        looks.iter().filter_map(|l| Some((l.id, known.get(&l.id).filter(|s| !s.all.is_empty())?.clone()))).collect()
    }
}
/// Чем занята большая работа: снимок плагина, файлы и ход дела.
pub struct Site<'a> {
    pub s: &'a Session,
    pub assets: &'a Assets,
    pub store: &'a Store,
    pub course: &'a Course,
}
impl Site<'_> {
    fn go_on(&self) -> bool {
        !self.course.stop.load(Relaxed)
    }
    fn begin(&self, what: &str, n: usize) {
        *self.course.what.lock().unwrap_or_else(|e| e.into_inner()) = what.into();
        self.course.done.store(0, Relaxed);
        self.course.all.store(n, Relaxed);
    }
    fn tick(&self) {
        self.course.done.fetch_add(1, Relaxed);
    }
    /// Наибольшие высоты ячеек мира: земля, вода и столкновения предметов. Правила сверены с записями игры: считаются все
    /// слои столкновений и отключённые объекты, но не то, что можно сдвинуть.
    pub fn tops(&self, world: Key, cells: &[(Grid, Key)]) -> Vec<Tops> {
        self.begin(t!("Наибольшие высоты"), cells.len());
        // Большая скала стоит за несколько ячеек от места, над которым нависает.
        const REACH: i32 = 2;
        let mut wide: Vec<Grid> = cells.iter().flat_map(|c| (-REACH..=REACH).flat_map(move |y| (-REACH..=REACH).map(move |x| (c.0 .0 + x, c.0 .1 + y)))).collect();
        wide.par_sort_unstable();
        wide.dedup();
        let crowd = self.s.crowd(world, &wide);
        let things: Vec<&Placed> = crowd.all().filter(|p| p.sig == *b"REFR" && !p.deleted()).collect();
        let bases: FxHashSet<Key> = things.iter().filter_map(|p| p.base).collect();
        let looks: FxHashMap<Key, Arc<Look>> = bases.into_iter().collect::<Vec<_>>().into_par_iter().map(|b| (b, Arc::new(self.s.look(b)))).collect();
        let known = self.store.get(self.assets, &looks.values().filter(|l| l.actor.is_none() && !l.path.is_empty()).cloned().collect::<Vec<_>>());
        let layers: FxHashSet<u32> = (0..256).collect();
        // Докуда от своего начала достаёт предмет.
        let far: FxHashMap<u64, f32> = known.par_iter().map(|(k, b)| (*k, survey::body(b, &Default::default(), &layers, false).0.iter().map(|p| p.iter().map(|x| x * x).sum::<f32>().sqrt()).fold(0.0, f32::max))).collect();
        let want: FxHashSet<Grid> = cells.iter().map(|c| c.0).collect();
        let mut over: FxHashMap<Grid, Vec<(&Placed, &Look, &Solids)>> = FxHashMap::default();
        for p in things {
            let Some(l) = p.base.and_then(|b| looks.get(&b)) else { continue };
            let Some((b, r)) = known.get(&l.id).zip(far.get(&l.id).filter(|r| **r > 0.0)) else { continue };
            let g = |v: f32| (v / fk_core::world::CELL).floor() as i32;
            let r = r * p.spot.scale + 1.0;
            for y in g(p.spot.pos[1] - r)..=g(p.spot.pos[1] + r) { for x in g(p.spot.pos[0] - r)..=g(p.spot.pos[0] + r) { if want.contains(&(x, y)) { over.entry((x, y)).or_default().push((p, l, b)) } } }
        }
        self.s.bare_tops(world, cells).into_par_iter().filter(|_| self.go_on()).map(|mut t| {
            for (p, l, b) in over.get(&t.grid).into_iter().flatten() {
                let (v, k) = survey::body(b, &survey::stand(&p.spot, l.class), &layers, false);
                t.mesh(&v, &k);
            }
            self.tick();
            t
        }).collect()
    }
    /// Построить навмеши внешних ячеек. `keep` — навмеши, которые останутся: по ним равняется граница.
    pub fn grow_world(&self, world: Key, cells: &[(Grid, Key)], r: &Recipe, covers: bool) -> Vec<(Key, Result<Grown, String>)> {
        self.begin(t!("Навмеш мира"), cells.len());
        let crowd = self.s.crowd(world, &cells.iter().map(|c| c.0).collect::<Vec<_>>());
        let looks = self.s.crowd_looks(&crowd);
        let layers = self.s.walk_layers();
        let redo: FxHashSet<Grid> = cells.iter().map(|c| c.0).collect();
        let recipe = r.outside();
        let mut fresh: FxHashMap<Grid, Draft> = FxHashMap::default();
        let mut out = vec![];
        // Клетки как на шахматной доске: сначала одного цвета, потом другого. Второй равняется на готовых соседей.
        for color in 0..2 {
            let turn: Vec<&(Grid, Key)> = cells.iter().filter(|c| (c.0 .0 + c.0 .1).rem_euclid(2) == color).collect();
            let done: Vec<(Grid, Key, Result<Grown, String>)> = turn.par_iter().filter(|_| self.go_on()).map(|(g, c)| {
                let near: Vec<Draft> = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().map(|d| (g.0 + d.0, g.1 + d.1)).flat_map(|n| {
                    if redo.contains(&n) { return fresh.get(&n).cloned().into_iter().collect::<Vec<_>>() }
                    crowd.cells.get(&n).map(|c| self.s.navs_in(*c)).unwrap_or_default().into_iter().filter_map(|k| self.s.draft(k).ok()).collect()
                }).collect();
                let st = self.s.plain_stage(&crowd, *g, 1, &mut looks.clone());
                let r = self.one(&st, *c, Some(*g), &layers, &recipe, &near, covers);
                self.tick();
                (*g, *c, r)
            }).collect();
            for (g, c, r) in done {
                if let Ok(n) = &r { fresh.insert(g, n.draft.clone()); }
                out.push((c, r));
            }
        }
        out
    }
    /// Построить навмеши внутренних ячеек.
    pub fn grow_rooms(&self, cells: &[Key], r: &Recipe, covers: bool) -> Vec<(Key, Result<Grown, String>)> {
        self.begin(t!("Навмеш помещений"), cells.len());
        let layers = self.s.walk_layers();
        cells.par_iter().filter(|_| self.go_on()).map(|c| {
            let st = self.s.stage(Area::Inside(*c), &mut Looks::default());
            let n = self.one(&st, *c, None, &layers, r, &[], covers);
            self.tick();
            (*c, n)
        }).collect()
    }
    #[allow(clippy::too_many_arguments)]
    fn one(&self, st: &fk_core::stage::Stage, cell: Key, square: Option<Grid>, layers: &FxHashSet<u32>, r: &Recipe, near: &[Draft], covers: bool) -> Result<Grown, String> {
        // Один битый файл не должен остановить весь мир.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (mut t, _) = survey::whole(st, square, layers, &self.s.arrivals(cell), r.start, &mut |l| self.store.get(self.assets, l));
            t.near = near.iter().flat_map(|d| d.rim().into_iter().map(move |(f, e)| { let c = d.corners(f); (c[e], c[(e + 1) % 3]) })).collect();
            let mut n = grow(&t, r, square, self.s.blank_nav(cell).home()).map_err(|e| format!("{e:#}"))?;
            if let Some(g) = square { match_border(&mut n.draft, g, &near.iter().collect::<Vec<_>>()).map_err(|e| format!("{e:#}"))?; }
            if covers {
                let w = Shape::mesh(t.verts, t.tris);
                cover::find(&mut n.draft, &probe(&w), &Default::default());
            }
            if n.draft.faces.is_empty() { Err(t!("ходить здесь негде").to_string()) } else { Ok(n) }
        })).unwrap_or_else(|_| Err(t!("расчёт прервался, подробности в crash.log").into()))
    }
}
/// Луч по столкновениям сцены.
pub fn probe(w: &Shape) -> impl Fn(V3, V3, f32) -> Option<f32> + Sync + '_ {
    |o, d, far| w.ray(&Default::default(), o, d, true).map(|h| h.far).filter(|x| *x <= far)
}
/// Что построение мира вправе заменить.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Over {
    /// Ничего: строить только там, где навмеша нет.
    Empty,
    /// Построенное автоматически.
    #[default]
    Auto,
    All,
}
/// «Auto Generate WorldSpace»: построить навмеш ячеек мира и помещений, записать его и связать. Возвращает, сколько ячеек
/// получили навмеш, у каких не вышло и что связано.
#[allow(clippy::too_many_arguments)]
pub fn grow_all(s: &mut Session, a: &Assets, c: &Course, world: Option<Key>, cells: Vec<(Grid, Key)>, rooms: Vec<Key>, recipe: &Recipe, over: Over, covers: bool) -> anyhow::Result<(usize, Vec<String>, fk_core::navmap::Joined)> {
    let stopped = || anyhow::anyhow!(t!("Остановлено, плагин прежний"));
    let all: Vec<Key> = cells.iter().map(|c| c.1).chain(rooms.iter().copied()).collect();
    let todo: rustc_hash::FxHashSet<Key> = s.to_grow(&all, over == Over::Auto, over == Over::All).into_iter().collect();
    let cells: Vec<_> = cells.into_iter().filter(|c| todo.contains(&c.1)).collect();
    let rooms: Vec<_> = rooms.into_iter().filter(|c| todo.contains(c)).collect();
    let store = Store::default();
    let grown = {
        let site = Site { s, assets: a, store: &store, course: c };
        let mut v = world.filter(|_| !cells.is_empty()).map(|w| site.grow_world(w, &cells, recipe, covers)).unwrap_or_default();
        v.extend(site.grow_rooms(&rooms, recipe, covers));
        v
    };
    if c.stop.load(Relaxed) { return Err(stopped()) }
    let (mut new, mut bad) = (vec![], vec![]);
    for (k, r) in grown { match r { Ok(n) => new.push((k, n.draft)), Err(e) => bad.push(format!("{}: {e}", s.describe_nested(k))) } }
    anyhow::ensure!(!new.is_empty(), if todo.is_empty() { t!("Строить нечего: у всех этих ячеек уже есть навмеш").to_string() } else { tf!("Ни одного навмеша построить не вышло. {}", bad.first().map_or("", |b| b)) });
    *c.what.lock().unwrap_or_else(|e| e.into_inner()) = t!("Связывание").into();
    c.done.store(0, Relaxed);
    c.all.store(new.len(), Relaxed);
    let j = s.lay_navs(&new, &mut |i| { c.done.store(i, Relaxed); !c.stop.load(Relaxed) })?;
    Ok((new.len(), bad, j))
}
/// «Generate Max Height Data»: посчитать и записать наибольшие высоты этих ячеек. Возвращает, у скольких они изменились.
pub fn write_tops(s: &mut Session, a: &Assets, c: &Course, world: Key, cells: &[(Grid, Key)]) -> anyhow::Result<usize> {
    let store = Store::default();
    let tops = Site { s, assets: a, store: &store, course: c }.tops(world, cells);
    anyhow::ensure!(!c.stop.load(Relaxed), t!("Остановлено, плагин прежний"));
    s.set_tops(world, &tops)
}

