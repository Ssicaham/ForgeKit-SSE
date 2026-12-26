//! Течение воды кистью: картинки `Flow.<x>.<y>.dds`. Лежат они в папке игры, а не в плагине, поэтому у них своя отмена;
//! записываются вместе с плагином.
use super::tools;
use super::world::V3;
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::stage::Area;
use fk_core::world::CELL;
use fk_model::assets::Assets;
use fk_model::flow::{self, Flow, Stroke};
use fk_render::camera::Camera;
use fk_render::strokes::Strokes;
use rustc_hash::{FxHashMap, FxHashSet};

type Grid = (i32, i32);
type Step = Vec<(Grid, Option<Flow>)>;
#[derive(Default)]
pub struct FlowMode {
    world: Option<Key>,
    pub all: FxHashMap<Grid, Flow>,
    /// Ячейки, чьи картинки уже искали.
    asked: FxHashSet<Grid>,
    pub dirty: FxHashSet<Grid>,
    work: Option<Job<Vec<(Grid, Option<Flow>)>>>,
    /// Какими были картинки до начатого мазка.
    before: FxHashMap<Grid, Option<Flow>>,
    back: Vec<Step>,
    ahead: Vec<Step>,
    last: Option<V3>,
    pub speed: f32,
    pub ripple: f32,
    /// Незаписанное течение других миров: у каждого мира свои картинки с теми же номерами ячеек.
    parked: FxHashMap<Key, FlowMode>,
}
impl FlowMode {
    /// Сколько ячеек ещё не записано во всех мирах.
    pub fn unsaved(&self) -> usize {
        self.dirty.len() + self.parked.values().map(|f| f.dirty.len()).sum::<usize>()
    }
    /// Перейти к другому миру, не теряя незаписанного.
    fn turn_to(&mut self, w: Key) {
        if self.world == Some(w) { return }
        self.seal();
        let mut parked = std::mem::take(&mut self.parked);
        let mut new = parked.remove(&w).unwrap_or_default();
        (new.world, new.speed, new.ripple) = (Some(w), self.speed, self.ripple);
        let old = std::mem::replace(self, new);
        if let Some(k) = old.world.filter(|_| !old.dirty.is_empty()) { parked.insert(k, old); }
        self.parked = parked;
    }
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }
    pub fn stroke(&mut self, s: &Stroke, open: impl Fn(Grid) -> bool) {
        let was = self.all.clone();
        for g in flow::paint(&mut self.all, s, open) {
            self.before.entry(g).or_insert_with(|| was.get(&g).cloned());
            self.dirty.insert(g);
        }
    }
    /// Мазок закончен: одна отмена на весь.
    pub fn seal(&mut self) {
        self.last = None;
        if self.before.is_empty() { return }
        self.back.push(self.before.drain().collect());
        self.ahead.clear();
    }
    pub fn step(&mut self, back: bool) -> bool {
        self.seal();
        let Some(s) = (if back { self.back.pop() } else { self.ahead.pop() }) else { return false };
        let now: Step = s.into_iter().map(|(g, f)| {
            let was = match f { Some(f) => self.all.insert(g, f), None => self.all.remove(&g) };
            self.dirty.insert(g);
            (g, was)
        }).collect();
        if back { self.ahead.push(now) } else { self.back.push(now) }
        true
    }
    /// Стрелки по воде: длина — скорость.
    pub fn overlay(&self, c: &Camera, height: f32, top: &dyn Fn(f32, f32) -> f32, center: Option<Grid>, out: &mut Strokes) {
        let Some(m) = center else { return };
        for (g, f) in self.all.iter().filter(|x| (x.0 .0 - m.0).abs().max((x.0 .1 - m.1).abs()) <= 4) {
            // Издалека стрелки реже и крупнее: иначе они слились бы в пятно.
            let mid = [(g.0 as f32 + 0.5) * CELL, (g.1 as f32 + 0.5) * CELL];
            let dot = tools::per_point(c, [mid[0], mid[1], top(mid[0], mid[1])], height);
            let mut gap = 256.0;
            while gap < CELL / 2.0 && dot > gap / 20.0 { gap *= 2.0 }
            for j in 0..(CELL / gap) as i32 {
                for i in 0..(CELL / gap) as i32 {
                    let (x, y) = ((i as f32 + 0.5) * gap, (j as f32 + 0.5) * gap);
                    let (d, v) = f.at(x, y);
                    if v < 0.02 { continue }
                    let p = [g.0 as f32 * CELL + x, g.1 as f32 * CELL + y];
                    let z = top(p[0], p[1]) + 6.0;
                    let (l, wing) = (gap * (0.25 + 0.6 * v), gap * 0.1);
                    let at = |a: f32, b: f32| [p[0] + d[0] * a - d[1] * b, p[1] + d[1] * a + d[0] * b, z];
                    let color = [0.35 + 0.65 * v, 0.9, 1.0 - 0.6 * v, 1.0];
                    let tip = at(l / 2.0, 0.0);
                    out.top_lines.extend([([at(-l / 2.0, 0.0), tip], color), ([tip, at(l / 2.0 - wing * 1.6, wing)], color), ([tip, at(l / 2.0 - wing * 1.6, -wing)], color)]);
                }
            }
        }
    }
}
impl Editor {
    /// Папка течения — по плагину, который создал мир.
    fn flow_owner(&self, world: Key) -> String {
        self.s.plugin(key_plugin(world)).name.clone()
    }
    /// Прочитать картинки открытых ячеек.
    pub(super) fn flow_poll(&mut self) {
        let Some(Area::Outside(w, _)) = self.world.area else { return };
        let f = &mut self.world.flow;
        f.turn_to(w);
        if let Some(j) = f.work.take() {
            match j.poll() {
                Poll::Wait => f.work = Some(j),
                // Пока читали, ячейку могли закрасить: своё важнее.
                Poll::Ready(v) => v.into_iter().for_each(|(g, p)| if let (Some(p), false) = (p, f.dirty.contains(&g)) { f.all.entry(g).or_insert(p); }),
                Poll::Dead => {}
            }
        }
        if f.speed == 0.0 && f.ripple == 0.0 { (f.speed, f.ripple) = (0.8, 1.0) }
        let want: Vec<Grid> = self.world.stage.iter().flat_map(|s| s.cells.iter().filter_map(|c| c.0)).filter(|g| !f.asked.contains(g)).collect();
        if f.work.is_some() || want.is_empty() { return }
        f.asked.extend(&want);
        let (data, owner) = (self.data(), self.flow_owner(w));
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        self.world.flow.work = Some(Job::spawn(&self.work.ctx, move || {
            let a = Assets::open(&data, &names);
            want.into_iter().map(|g| (g, a.read_any(&flow::path(&owner, g)).ok().flatten().and_then(|b| Flow::read(&b).map_err(|e| fk_core::log::warn(format!("{}: {e:#}", flow::path(&owner, g)))).ok()))).collect()
        }));
    }
    /// Протянуть кистью до этой точки. `None` — кнопку отпустили.
    pub fn flow_drag(&mut self, to: Option<V3>) {
        let Some(p) = to else { return self.world.flow.seal() };
        let Some(Area::Outside(w, _)) = self.world.area else { return };
        self.world.flow.turn_to(w);
        let open: FxHashSet<Grid> = self.world.stage.iter().flat_map(|s| s.cells.iter().filter_map(|c| c.0)).collect();
        let (l, f) = (&self.world.soil, &mut self.world.flow);
        let Some(a) = f.last else { f.last = Some(p); return };
        let d = [p[0] - a[0], p[1] - a[1]];
        // Направление видно, только когда мышь прошла заметный путь.
        if d[0].hypot(d[1]) < (l.radius * 0.1).max(24.0) { return }
        let s = Stroke { at: [p[0], p[1]], to: d, radius: l.radius, falloff: l.falloff, power: l.power, speed: f.speed, ripple: f.ripple };
        f.stroke(&s, |g| open.contains(&g));
        f.last = Some(p);
    }
    /// Записать изменённые картинки. Прежние файлы уходят в копии.
    pub(super) fn save_flow(&mut self) -> Result<Option<String>, String> {
        self.world.flow.seal();
        if self.world.flow.unsaved() == 0 { return Ok(None) }
        let worlds: Vec<(Key, String)> = self.world.flow.world.into_iter().chain(self.world.flow.parked.keys().copied()).map(|w| (w, self.flow_owner(w))).collect();
        let spare = env::config_dir().join("backups").join("Flow").join(fk_model::making::stamp());
        let (data, mut n) = (self.data(), 0);
        for (w, owner) in worlds {
            let f = &mut self.world.flow;
            let f = if f.world == Some(w) { f } else { f.parked.get_mut(&w).unwrap() };
            let mut list: Vec<Grid> = f.dirty.iter().copied().collect();
            list.sort_unstable();
            for g in list {
                let p = flow::path(&owner, g);
                // Отменённая новая картинка была бы стоячей водой: файл, который уже записан, так и становится ею.
                let body = f.all.get(&g).cloned().unwrap_or_default().write();
                let r = fk_model::making::put_file(&data, &spare, &p, &body);
                r.map_err(|e| format!("{p}: {e:#}"))?;
                f.dirty.remove(&g);
                n += 1;
            }
        }
        self.world.flow.parked.clear();
        Ok(Some(tf!("картинок течения записано: {n}")))
    }
    /// Разрешает ли вид воды в открытой ячейке течение.
    pub(super) fn flow_allowed(&self) -> Option<bool> {
        let Some(Area::Outside(w, g)) = self.world.area else { return None };
        let k = self.s.water_kind(w, self.s.grid_cell(w, g)?).or_else(|| self.s.resolve("DefaultWater").ok())?;
        let mut on = None;
        self.s.peek(k, &mut |s, d| { if s == *b"FNAM" { on = d.first().map(|f| f & 8 != 0) } on.is_none() });
        on
    }
}
