//! Окно мира: показать ячейку, выбрать, сдвинуть, повернуть, скопировать. Клавиши — как в CK.
use super::tools::{self, Axis, Gizmo, Snap};
use super::*;
use crate::worldview::{real, stand, volume_half, Crew, Msg, Sight, View, WorldStart};
use fk_core::place::{builtin, Poise, Site, Solid};
use fk_core::stage::{middle, Area, Class, Stage, Thing};
use fk_core::world::{Spot, CELL};
use fk_model::nif::Transform;
use fk_physics::pick::{self, Shape};
use fk_render::camera::Camera;
use fk_render::strokes::{arrow, ball, corners, edges, sides, Strokes};
use rustc_hash::FxHashSet;

pub(super) type V3 = [f32; 3];
/// Угол в кадре (0…1), где нажали кнопку мыши.
pub(super) type Pt = [f32; 2];

/// Что правит мышь в окне мира.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Objects,
    Nav,
    Land,
    Region,
}

/// Что делает зажатая мышь.
#[derive(Clone, Debug)]
enum Hold {
    /// Двигает выбранное; места до начала движения.
    Move { from: Pt, axis: Axis, start: Vec<(Key, Spot)> },
    Turn { from: Pt, axis: usize, start: Vec<(Key, Spot)> },
    Scale { from: Pt, start: Vec<(Key, Spot)> },
    /// Размер объёма или радиус лампы: у них масштаба нет.
    Grow { from: Pt, key: Key, was: Grow, axis: Option<usize> },
    /// Рамка выбора.
    Frame { from: Pt },
    Camera,
}
/// То, что растёт у объекта без масштаба.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grow {
    /// Половины сторон.
    Volume([f32; 3]),
    /// Поправка к радиусу записи.
    Radius(f32),
}
/// Скопированное: снимок плагина, места объектов и вырезаны ли они.
struct Held {
    from: Arc<Snapshot>,
    items: Vec<(Key, Spot)>,
}

pub struct World {
    /// Кто рисует; `None` — Direct3D 11.
    pub start: Option<WorldStart>,
    crew: Option<Crew>,
    off: Option<String>,
    pub area: Option<Area>,
    asked: Option<(Area, i32, u64)>,
    /// Снаружи показана одна ячейка, без соседних.
    pub alone: bool,
    id: u64,
    pub stage: Option<Arc<Stage>>,
    pub cam: Option<Camera>,
    /// Куда поставить камеру, когда сцена соберётся.
    look_at: Option<Key>,
    /// Выбранное; главный — последний.
    pub picked: Vec<Key>,
    pub hidden: Arc<FxHashSet<Key>>,
    pub ghosts: Arc<FxHashSet<Key>>,
    pub classes: u32,
    /// Виды объектов, которых мышь не замечает.
    pub passed: u32,
    pub layers: super::layers::Layers,
    /// Для какого плагина слои прочитаны.
    pub layers_of: Option<String>,
    pub layers_open: bool,
    /// Скрытое вручную вместе со скрытыми слоями: из чего и что вышло.
    veil: Option<[Arc<FxHashSet<Key>>; 3]>,
    /// Свет самой ячейки или погоды; без него — ровный, при котором видны цвета текстур.
    pub lit: bool,
    pub(super) wire: bool,
    pub(super) backs: bool,
    collisions: bool,
    water: bool,
    land: bool,
    pub(super) borders: bool,
    radii: bool,
    pub animate: bool,
    time: f32,
    pub grid_on: bool,
    pub grid: f32,
    pub angle_on: bool,
    pub angle: f32,
    /// Объект, к которому привязана сетка; `choose` — ждём щелчка по нему.
    pub snap_to: Option<Key>,
    choose: bool,
    pub gizmo: Gizmo,
    pub local: bool,
    hold: Option<Hold>,
    /// Места, которые уже записаны в плагин или вот-вот будут, но в сцене их ещё нет.
    pub moved: Vec<(Key, Spot)>,
    moved_at: u64,
    held: Option<Held>,
    sent: Option<View>,
    pub image: Option<((u32, u32), egui::TextureHandle)>,
    err: Option<String>,
    pub left: usize,
    /// Сколько кадров уже пришло.
    pub frames: u64,
    notes: Vec<String>,
    /// Ждём щелчка по объекту: он станет значением этого поля.
    pub want_ref: Option<(Target, Option<Sig>)>,
    /// Имена слоёв столкновений.
    hit_layers: Option<Vec<(u32, String)>>,
    /// Новый размер, пока его тянут.
    grown: Option<(Key, Grow)>,
    /// Числа места, которые сейчас набирают.
    typed: Option<(Key, Spot)>,
    /// Земля открытых ячеек: по ней ищется место под указателем.
    ground: Vec<(usize, Arc<Shape>)>,
    /// Парные двери выбранных: ключ пары и место, где у этой стороны появится вошедший.
    far_doors: Vec<(Key, Spot)>,
    far_for: Option<(Vec<Key>, u64)>,
    /// Клавиша C удерживалась ради оси, а не ради смены вида.
    c_used: bool,
    /// Идёт падение; `true` — оно закончилось само, и места пора записать.
    pub falling: Option<bool>,
    /// Уронить не вышло: у выбранного нет подвижных тел.
    heavy: bool,
    /// Последнее место указателя над окном и его соотношение сторон.
    last_mouse: Option<Pt>,
    aspect: f32,
    pub find: Option<super::hunt::Find>,
    pub tool: Tool,
    pub nav: super::navmode::NavMode,
    pub soil: super::landmode::LandMode,
    pub flow: super::flowmode::FlowMode,
    pub sight: Sight,
    pub region: super::regions::RegionMode,
    /// Погода, выбранная вручную; `None` — та, что бывает в этом месте.
    pub weather: Option<Key>,
    air_for: Option<(Option<Key>, Option<Key>, u64)>,
    weathers: Option<(u64, Vec<(Key, String)>)>,
    find_weather: String,
    /// Настройки, какими они записаны.
    kept: Option<Prefs>,
    pub handling: super::drive::Handling,
    pub drive: super::drive::Drive,
}
/// Настройки окна мира, которые помнятся между запусками.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Prefs {
    pub grid_on: bool,
    pub grid: f32,
    pub angle_on: bool,
    pub angle: f32,
    pub local: bool,
    pub classes: u32,
    /// Что нельзя выбрать мышью.
    pub passed: u32,
    pub lit: bool,
    pub water: bool,
    pub land: bool,
    pub borders: bool,
    pub radii: bool,
    pub sky: bool,
    pub fog: bool,
    pub grass: bool,
    pub far: bool,
    pub decals: bool,
    pub film: bool,
    pub hour: f32,
    pub wire: bool,
    pub backs: bool,
    pub collisions: bool,
    pub animate: bool,
    /// Снаружи — одна ячейка без соседних.
    pub alone: bool,
}
impl Default for Prefs {
    /// Шаг 64 и угол 45, как в настройках CK. Комнаты и порталы закрывают собой всё, поэтому сначала спрятаны.
    fn default() -> Prefs {
        Prefs { grid_on: false, grid: 64.0, angle_on: false, angle: 45.0, local: false, classes: !(1 << Class::Room as u32 | 1 << Class::Portal as u32), passed: 0, lit: false, water: true, land: true, borders: false, radii: false, sky: true, fog: true, grass: true, far: true, decals: true, film: false, hour: 13.0, wire: false, backs: false, collisions: false, animate: false, alone: false }
    }
}
impl World {
    /// Чего не хватает и что показано не так, как в игре.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }
    pub fn prefs(&self) -> Prefs {
        Prefs { grid_on: self.grid_on, grid: self.grid, angle_on: self.angle_on, angle: self.angle, local: self.local, classes: self.classes, passed: self.passed, lit: self.lit, water: self.water, land: self.land, borders: self.borders, radii: self.radii, sky: self.sight.sky, fog: self.sight.fog, grass: self.sight.grass, far: self.sight.far, decals: self.sight.decals, film: self.sight.film, hour: self.sight.hour, wire: self.wire, backs: self.backs, collisions: self.collisions, animate: self.animate, alone: self.alone }
    }
    pub fn set_prefs(&mut self, p: &Prefs) {
        (self.grid_on, self.angle_on, self.local, self.classes, self.passed, self.lit) = (p.grid_on, p.angle_on, p.local, p.classes, p.passed, p.lit);
        (self.water, self.land, self.borders, self.radii) = (p.water, p.land, p.borders, p.radii);
        (self.wire, self.backs, self.collisions, self.animate, self.alone) = (p.wire, p.backs, p.collisions, p.animate, p.alone);
        self.sight = Sight { sky: p.sky, fog: p.fog, grass: p.grass, far: p.far, decals: p.decals, film: p.film, hour: if p.hour.is_finite() { p.hour.clamp(0.0, 24.0) } else { 13.0 }, weather: self.sight.weather.take() };
        // Испорченный файл не должен сделать сетку нулевой.
        (self.grid, self.angle) = (if p.grid.is_finite() { p.grid.clamp(1.0, 4096.0) } else { 64.0 }, if p.angle.is_finite() { p.angle.clamp(1.0, 180.0) } else { 45.0 });
        self.kept = Some(self.prefs());
    }
    /// Прочитать настройки при первом показе и записать, когда они изменились и мышь отпущена.
    fn keep_prefs(&mut self, ui: &Ui) {
        let file = env::config_dir().join("world.ron");
        let Some(old) = &self.kept else {
            let p: Prefs = std::fs::read_to_string(&file).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
            self.set_prefs(&p);
            return;
        };
        let now = self.prefs();
        if *old != now && !ui.input(|i| i.pointer.any_down()) {
            if let Ok(t) = ron::to_string(&now) {
                let _ = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(&file, t));
            }
            self.kept = Some(now);
        }
    }
}
impl Default for World {
    fn default() -> World {
        World {
            start: None, crew: None, off: None, area: None, asked: None, alone: false, id: 0, stage: None, cam: None, look_at: None, picked: vec![], hidden: Default::default(), ghosts: Default::default(),
            // Комнаты и порталы закрывают собой всё: CK их тоже сначала прячет.
            classes: !(1 << Class::Room as u32 | 1 << Class::Portal as u32), passed: 0, layers: Default::default(), layers_of: None, layers_open: false, veil: None, lit: false, wire: false, backs: false, collisions: false, water: true, land: true, borders: false, radii: false, animate: false, time: 0.0,
            // Как в настройках CK.
            grid_on: false, grid: 64.0, angle_on: false, angle: 45.0, snap_to: None, choose: false, gizmo: Gizmo::None, local: false, hold: None, moved: vec![], moved_at: 0, held: None, sent: None, image: None, err: None, left: 0, frames: 0, notes: vec![], want_ref: None, hit_layers: None, grown: None, typed: None, ground: vec![], far_doors: vec![], far_for: None, c_used: false, falling: None, heavy: false, last_mouse: None, aspect: 1.0, find: None, tool: Tool::default(), nav: Default::default(), soil: Default::default(), flow: Default::default(), sight: Default::default(), region: Default::default(), weather: None, air_for: None, weathers: None, find_weather: String::new(), handling: Default::default(), drive: Default::default(), kept: None,
        }
    }
}

fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}

impl World {
    /// Сколько ячеек загружать в каждую сторону от средней.
    pub fn reach(&self) -> i32 {
        if self.alone { 0 } else { self.handling.near }
    }
    /// Открыть ячейку; `at` — объект, на который посмотреть.
    pub fn open(&mut self, a: Area, at: Option<Key>) {
        let same = match (self.area, a) {
            (Some(Area::Outside(w, g)), Area::Outside(v, h)) => w == v && (g.0 - h.0).abs() <= self.reach() && (g.1 - h.1).abs() <= self.reach(),
            (x, y) => x == Some(y),
        };
        if !same {
            (self.stage, self.cam, self.image) = (None, None, None);
            self.picked.clear();
            self.moved.clear();
        }
        self.area = Some(a);
        self.look_at = at;
        if let (Some(k), Some(s)) = (at, &self.stage) {
            if let Some(t) = s.thing(k) {
                self.focus(&[t.clone()]);
                self.look_at = None;
            }
        } else if let (true, Area::Outside(_, g), Some(c)) = (same, a, &mut self.cam) {
            let m = middle(g);
            c.target = [m[0], m[1], c.target[2]];
        }
    }
    /// Объём с учётом того, что его сейчас тянут.
    fn volume(&self, t: &Thing) -> Option<fk_core::world::Volume> {
        let v = t.at.volume?;
        Some(match self.grown {
            Some((k, Grow::Volume(half))) if k == t.at.key => fk_core::world::Volume { half, ..v },
            _ => v,
        })
    }
    /// Камера: Shift — облёт, пробел или средняя кнопка — сдвиг, V и колесо — ближе и дальше. `true` — мышь занята ею.
    pub(super) fn steer(&mut self, ui: &Ui, r: &egui::Response, pivot: Option<V3>) -> bool {
        use egui::PointerButton as B;
        if let Some(c) = self.cam.as_mut().filter(|c| c.fov > 0.0) { c.fov = self.handling.fov.to_radians() }
        if self.handling.modern() { return self.steer_modern(ui, r, pivot) }
        let (delta, mods, wheel) = ui.input(|i| (i.pointer.delta(), i.modifiers, i.smooth_scroll_delta.y));
        let down = |k: K| ui.input(|i| i.key_down(k)) && !ui.ctx().egui_wants_keyboard_input();
        let h = r.rect.height();
        let hand = self.handling.clone();
        let Some(c) = self.cam.as_mut() else { return false };
        let over = r.hovered() || self.hold.is_some();
        let pan = r.dragged_by(B::Middle) || (over && down(K::Space));
        let orbit = over && mods.shift && !mods.command && !r.dragged_by(B::Middle);
        // В режиме навмеша V выбирает точки, и приближает только колесо.
        let zoom = down(K::V) && self.tool == Tool::Objects;
        if pan && delta != egui::Vec2::ZERO {
            c.pan(delta.x / h * hand.pan, delta.y / h * hand.pan);
        } else if orbit && delta != egui::Vec2::ZERO {
            c.turn_about(pivot.unwrap_or(c.target), delta.x * 0.006 * hand.turns()[0], delta.y * 0.006 * hand.turns()[1]);
        } else if over && zoom && !mods.command && delta != egui::Vec2::ZERO {
            c.dolly((delta.x - delta.y) * 0.006 * hand.zoom);
        }
        if r.hovered() && wheel != 0.0 {
            c.dolly(wheel * 0.0025 * hand.zoom);
        }
        pan || orbit || zoom
    }
    /// Мышь что-то держит: объект, рамку или камеру.
    pub(super) fn held(&self) -> bool {
        self.hold.is_some()
    }
    /// Радиус лампы целиком и поправка к нему у этого объекта.
    fn radius(&self, t: &Thing) -> Option<(f32, f32)> {
        let b = t.look.bulb?;
        let own = match self.grown {
            Some((k, Grow::Radius(r))) if k == t.at.key => r,
            _ => t.at.radius.unwrap_or(0.0),
        };
        Some(((b.radius + own).max(0.0), own))
    }
    fn shape(&self, t: &Thing) -> Arc<Shape> {
        // У объёма своей модели нет: выбирается сам объём.
        if let Some(v) = self.volume(t).filter(|_| t.look.path.is_empty()) {
            let h = volume_half(&v);
            return Arc::new(Shape::block(h.map(|x| -x), h));
        }
        let got = self.crew.as_ref().and_then(|c| c.shapes.read().unwrap_or_else(|e| e.into_inner()).get(&t.look.id).cloned());
        got.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            let [mut lo, mut hi] = t.look.bounds;
            if (0..3).all(|i| hi[i] - lo[i] < 1.0) {
                (lo, hi) = ([-16.0; 3], [16.0; 3]);
            }
            Arc::new(Shape::block(lo, hi))
        })
    }
    /// Место объекта сейчас: с учётом того, что его тащат.
    pub fn spot(&self, t: &Thing) -> Spot {
        self.moved.iter().find(|m| m.0 == t.at.key).map_or(t.at.spot, |m| m.1)
    }
    fn at(&self, t: &Thing) -> Transform {
        stand(&self.spot(t), t.look.class)
    }
    pub fn shown(&self, t: &Thing) -> bool {
        self.classes >> t.look.class as u32 & 1 != 0 && !t.at.deleted() && !self.hidden.contains(&t.at.key) && !self.layers.hidden().contains(&t.at.key)
    }
    /// Можно ли выбрать этот объект мышью.
    fn pickable(&self, t: &Thing) -> bool {
        self.passed >> t.look.class as u32 & 1 == 0 && !self.layers.locked(t.at.key)
    }
    /// Всё, чего не видно: скрытое вручную и скрытые слои.
    fn unseen(&mut self) -> Arc<FxHashSet<Key>> {
        let (a, b) = (&self.hidden, self.layers.hidden());
        if b.is_empty() { return a.clone() }
        if let Some(v) = self.veil.as_ref().filter(|v| Arc::ptr_eq(&v[0], a) && Arc::ptr_eq(&v[1], b)) { return v[2].clone() }
        let all = Arc::new(a.union(b).copied().collect());
        self.veil = Some([a.clone(), b.clone(), Arc::clone(&all)]);
        all
    }
    /// Объект под точкой кадра и расстояние до него.
    pub(super) fn under(&self, p: Pt, aspect: f32, skip: &[Key], firm: bool) -> Option<(Key, V3)> {
        let (s, c) = (self.stage.as_ref()?, self.cam.as_ref()?);
        let (o, d) = c.ray(p[0], p[1], aspect);
        let all: Vec<(Key, Arc<Shape>, Transform, bool)> = s.things.iter().filter(|t| self.shown(t) && !skip.contains(&t.at.key)).filter(|t| if firm { !t.look.class.marker() } else { self.pickable(t) }).map(|t| (t.at.key, self.shape(t), self.at(t), t.look.path.is_empty())).collect();
        // Объём большой и прозрачный: он уступает всему, что видно сквозь него.
        let hit = |hollow: bool| pick::seen(all.iter().enumerate().filter(|a| a.1.3 == hollow).map(|(i, a)| (i, (&*a.1, &a.2))), o, d, firm, self.backs);
        let zero = Transform::default();
        // Земля сама не выбирается, но закрывает то, что под ней, и на неё можно поставить предмет.
        let soil = if self.land { pick::nearest(self.ground.iter().enumerate().map(|(i, g)| (i, (&*g.1, &zero))), o, d, true).map(|x| x.1) } else { None };
        let point = |far: f32| -> V3 { std::array::from_fn(|k| o[k] + d[k] * far) };
        let first = hit(false);
        if let Some(s) = soil.filter(|s| first.as_ref().is_none_or(|f| s.far < f.1.far - 1.0)) {
            return firm.then(|| (0, point(s.far)));
        }
        let (i, h) = first.or_else(|| if firm { None } else { hit(true) })?;
        Some((all[i].0, point(h.far)))
    }
    /// Точка земли под указателем.
    pub(super) fn soil_under(&self, p: Pt, aspect: f32) -> Option<V3> {
        let (o, d) = self.cam.as_ref()?.ray(p[0], p[1], aspect);
        let zero = Transform::default();
        let (_, h) = pick::nearest(self.ground.iter().enumerate().map(|(i, g)| (i, (&*g.1, &zero))), o, d, true)?;
        Some(std::array::from_fn(|k| o[k] + d[k] * h.far))
    }
    /// Высота земли сейчас, с учётом того, что её тянут.
    pub(super) fn soil_height(&self, x: f32, y: f32) -> f32 {
        let g = Spot { pos: [x, y, 0.0], ..Default::default() }.grid();
        let fresh = self.soil.fresh.iter().flat_map(|f| f.0.iter()).find(|l| l.grid == g);
        fresh.or_else(|| self.stage.as_ref()?.land.iter().find(|l| l.grid == g)).map_or_else(|| self.cam.map_or(0.0, |c| c.target[2]), |l| l.height(x, y))
    }
    /// Высота воды, а где её нет — земли.
    pub(super) fn wet_height(&self, x: f32, y: f32) -> f32 {
        let g = Spot { pos: [x, y, 0.0], ..Default::default() }.grid();
        let z = self.soil_height(x, y);
        self.stage.as_ref().and_then(|s| s.water.iter().find(|w| w.0 == Some(g))).map_or(z, |w| w.1.max(z))
    }
    /// Точка воды под указателем; если вода закрыта землёй — точка земли.
    pub(super) fn water_under(&self, p: Pt, aspect: f32) -> Option<V3> {
        let s = self.soil_under(p, aspect)?;
        let z = self.wet_height(s[0], s[1]);
        if z <= s[2] + 1.0 { return Some(s) }
        let (o, d) = self.cam.as_ref()?.ray(p[0], p[1], aspect);
        let k = (z - o[2]) / d[2];
        if !k.is_finite() || k <= 0.0 { return Some(s) }
        Some([o[0] + d[0] * k, o[1] + d[1] * k, z])
    }
    /// Высота пола под точкой: чуть выше неё начинаем и смотрим вниз.
    pub(super) fn floor(&self, p: V3) -> Option<f32> {
        let s = self.stage.as_ref()?;
        let zero = Transform::default();
        let o = add(p, [0.0, 0.0, 64.0]);
        let all: Vec<(Arc<Shape>, Transform)> = s.things.iter().filter(|t| self.shown(t) && !t.look.class.marker() && !matches!(t.look.class, Class::Actor | Class::Item)).map(|t| (self.shape(t), self.at(t))).chain(self.ground.iter().map(|g| (g.1.clone(), zero))).collect();
        let (_, h) = pick::nearest(all.iter().enumerate().map(|(i, a)| (i, (&*a.0, &a.1))), o, [0.0, 0.0, -1.0], true)?;
        Some(o[2] - h.far)
    }
    /// Точка поверхности под указателем и куда поверхность смотрит.
    pub(super) fn surface(&self, p: Pt, aspect: f32) -> Option<(V3, V3)> {
        let (s, c) = (self.stage.as_ref()?, self.cam.as_ref()?);
        let (o, d) = c.ray(p[0], p[1], aspect);
        let zero = Transform::default();
        let all: Vec<(Arc<Shape>, Transform)> = s.things.iter().filter(|t| self.shown(t) && !t.look.class.marker() && t.look.class != Class::Actor).map(|t| (self.shape(t), self.at(t))).chain(self.ground.iter().filter(|_| self.land).map(|g| (g.1.clone(), zero))).collect();
        let (_, h) = pick::seen(all.iter().enumerate().map(|(i, a)| (i, (&*a.0, &a.1))), o, d, true, self.backs)?;
        Some((std::array::from_fn(|k| o[k] + d[k] * h.far), h.normal))
    }
    pub(super) fn chosen(&self) -> Vec<Thing> {
        let Some(s) = &self.stage else { return vec![] };
        self.picked.iter().filter_map(|k| s.thing(*k).cloned()).collect()
    }
    fn spots(&self) -> Vec<(Key, Spot)> {
        self.chosen().iter().map(|t| (t.at.key, self.spot(t))).collect()
    }
    pub(super) fn focus(&mut self, all: &[Thing]) {
        let c: Vec<V3> = all.iter().flat_map(|t| self.shape(t).corners(&self.at(t))).collect();
        if c.is_empty() {
            return;
        }
        let (lo, hi) = c.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), p| (std::array::from_fn(|i| a[i].min(p[i])), std::array::from_fn(|i| b[i].max(p[i]))));
        let r = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0;
        let mid: V3 = std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0);
        let far = (r * 2.6).clamp(120.0, 60_000.0);
        match &mut self.cam {
            Some(c) => (c.target, c.distance) = (mid, far),
            None => self.cam = Some(Camera::world(mid, far)),
        }
    }
    /// Камера для только что открытой ячейки.
    fn first_look(&mut self) {
        let Some(s) = self.stage.clone() else { return };
        if let Some(t) = self.look_at.take().and_then(|k| s.thing(k).cloned()) {
            self.focus(&[t.clone()]);
            self.picked = vec![t.at.key];
            return;
        }
        if self.cam.is_some() {
            return;
        }
        // Внутри начинаем оттуда, куда попадает игрок командой `coc`; снаружи — с середины.
        let coc = s.things.iter().find(|t| t.look.name == "COCMarkerHeading").filter(|_| s.cells.first().is_some_and(|c| c.0.is_none()));
        let real: Vec<&Thing> = s.things.iter().filter(|t| !t.look.class.marker()).collect();
        let mut mid: V3 = std::array::from_fn(|i| {
            let mut v: Vec<f32> = real.iter().map(|t| t.at.spot.pos[i]).collect();
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        });
        let mut c = Camera::world(mid, 1400.0);
        if let Some(t) = coc {
            c = Camera { yaw: t.at.spot.rot[2], pitch: 0.15, ..Camera::world(add(t.at.spot.pos, [0.0, 0.0, 100.0]), 300.0) };
        } else if let Some(Area::Outside(_, g)) = self.area {
            let m = middle(g);
            (mid[0], mid[1]) = (m[0], m[1]);
            c = Camera { target: mid, distance: 5000.0, ..c };
        }
        self.cam = Some(c);
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let mut fresh = false;
        loop {
            let Some(Ok(m)) = self.crew.as_ref().map(|c| c.out.try_recv()) else { break };
            match m {
                Msg::Off(e) => self.off = Some(e),
                Msg::Stage(id, s) if id == self.id => {
                    if s.revision >= self.moved_at && self.hold.is_none() && self.falling.is_none() {
                        self.moved.clear();
                        self.grown = None;
                    }
                    self.picked.retain(|k| s.things.iter().any(|t| t.at.key == *k));
                    let old = std::mem::take(&mut self.ground);
                    self.ground = s.land.iter().map(|l| {
                        let at = Arc::as_ptr(l) as usize;
                        let shape = old.iter().find(|o| o.0 == at).map(|o| o.1.clone()).unwrap_or_else(|| {
                            let v = (0..l.heights.len()).map(|i| l.point(i % fk_core::land::SIDE, i / fk_core::land::SIDE)).collect();
                            Arc::new(Shape::mesh(v, l.triangles(false)))
                        });
                        (at, shape)
                    }).collect();
                    self.soil.settled(s.revision);
                    self.stage = Some(s);
                    self.sent = None;
                    // Сколько моделей не хватает, поток скажет следующим сообщением.
                    self.left = self.left.max(1);
                    fresh = true;
                }
                Msg::Left(n, notes) => {
                    (self.left, self.notes) = (n, notes);
                    ctx.request_repaint();
                }
                Msg::Frame(size, Ok(px)) => {
                    self.err = None;
                    self.frames += 1;
                    let img = egui::ColorImage::from_rgba_unmultiplied([size.0 as usize, size.1 as usize], &px);
                    match &mut self.image {
                        Some((k, t)) => {
                            *k = size;
                            t.set(img, Default::default());
                        }
                        None => self.image = Some((size, ctx.load_texture("world", img, Default::default()))),
                    }
                }
                Msg::Frame(_, Err(e)) => self.err = Some(e),
                Msg::Fell(v, done) if self.falling.is_some() => {
                    self.moved = v;
                    if done { self.falling = Some(true) }
                }
                Msg::Ground(id, g) => self.nav.calc.got(id, g),
                Msg::Heavy if self.falling.is_some() => {
                    self.falling = None;
                    self.heavy = true;
                }
                _ => {}
            }
        }
        if fresh {
            self.first_look();
        }
    }
    fn weather_menu(&mut self, ui: &mut Ui, s: &Session) {
        let w = self;
        if !matches!(w.area, Some(Area::Outside(..))) {
            return;
        }
        let rev = s.revision;
        if w.weathers.as_ref().is_none_or(|x| x.0 != rev) {
            let mut v: Vec<(Key, String)> = s.rows.iter().filter(|r| r.alive && r.sig == *b"WTHR").map(|r| (r.key, r.edid.to_string())).collect();
            v.sort_by_key(|x| x.1.to_lowercase());
            w.weathers = Some((rev, v));
        }
        let h = w.sight.hour;
        let r = ui.menu_button(tf!("Погода {}:{:02}", h as u32, (h.fract() * 60.0) as u32), |ui| {
            ui.set_min_width(260.0);
            named(ui.add(egui::Slider::new(&mut w.sight.hour, 0.0..=23.98).show_value(false).text(t!("час"))), t!("Время суток"));
            ui.checkbox(&mut w.sight.sky, t!("Небо")).on_hover_text("Y");
            ui.checkbox(&mut w.sight.fog, t!("Туман"));
            ui.separator();
            let all = &w.weathers.as_ref().unwrap().1;
            let usual = w.stage.as_ref().and_then(|x| x.weather).and_then(|k| all.iter().find(|x| x.0 == k)).map_or(t!("нет"), |x| x.1.as_str());
            ui.radio_value(&mut w.weather, None, tf!("обычная для места: {usual}"));
            named(ui.add(egui::TextEdit::singleline(&mut w.find_weather).hint_text(t!("Найти погоду"))), t!("Поиск погоды"));
            let f = w.find_weather.to_lowercase();
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (k, n) in all.iter().filter(|x| x.1.to_lowercase().contains(&f)) {
                    ui.radio_value(&mut w.weather, Some(*k), n);
                }
            });
        }).response;
        r.on_hover_text(t!("Время суток, погода, небо и туман"));
    }
    fn snap(&self) -> Snap {
        let to = self.snap_to.and_then(|k| self.stage.as_ref()?.thing(k).map(|t| self.spot(t)));
        Snap { grid: if self.grid_on { self.grid } else { 0.0 }, angle: if self.angle_on { self.angle } else { 0.0 }, to }
    }
    /// Рамки, связи, объёмы, радиусы, границы ячеек и ручка.
    fn strokes(&self, height: f32, hot: Option<Axis>) -> Strokes {
        let mut out = Strokes::default();
        let (Some(s), Some(c)) = (&self.stage, &self.cam) else { return out };
        for t in s.things.iter().filter(|t| self.shown(t)) {
            let on = self.picked.contains(&t.at.key);
            if let Some(v) = self.volume(t) {
                let q = corners(&self.at(t), volume_half(&v));
                let k = v.color;
                // В старых записях цвет бывает пустым.
                let k = if k[0] + k[1] + k[2] > 0.05 { [k[0], k[1], k[2]] } else { [0.6, 0.6, 0.65] };
                if v.kind == 2 {
                    out.lines.extend(ball(self.spot(t).pos, v.half[0] * t.at.spot.scale, [k[0], k[1], k[2], 0.9]));
                } else {
                    out.lines.extend(edges(&q, [k[0], k[1], k[2], 0.9]));
                    // Триггер во всю местность залил бы цветом весь вид: у огромных объёмов видны одни рёбра.
                    let inside = fk_core::world::Placed { spot: self.spot(t), volume: Some(v), ..t.at.clone() }.holds(c.eye());
                    if !inside && (on || v.half.iter().all(|h| h * t.at.spot.scale < 1024.0)) {
                        out.faces.extend(sides(&q, [k[0], k[1], k[2], if on { 0.25 } else { 0.1 }]));
                    }
                }
            }
            if let (Some(b), true, Some((r, _))) = (t.look.bulb, self.radii || on, self.radius(t)) {
                out.lines.extend(ball(self.spot(t).pos, r, [b.color[0].max(0.3), b.color[1].max(0.3), b.color[2].max(0.2), if on { 0.9 } else { 0.35 }]));
            }
        }
        let main = self.picked.last().copied();
        for t in self.chosen() {
            let at = self.at(&t);
            let shape = self.shape(&t);
            let color = if Some(t.at.key) == main { [1.0, 0.85, 0.2, 1.0] } else { [0.55, 0.9, 1.0, 1.0] };
            out.top_lines.extend(edges(&shape.corners(&at), color));
            // Связи выбранного: с кем включается, к чему привязан.
            let from = at.t;
            for (k, c) in t.at.links.iter().map(|l| (l.1, [0.3, 1.0, 0.4, 1.0])).chain(t.at.enable.iter().map(|e| (e.0, [1.0, 0.5, 0.2, 1.0]))) {
                if let Some(o) = s.thing(k) {
                    let to = self.spot(o).pos;
                    let (d, l) = pick::between(from, to);
                    let side = if d[2].abs() < 0.9 { [d[1], -d[0], 0.0] } else { [1.0, 0.0, 0.0] };
                    let n = (side[0] * side[0] + side[1] * side[1] + side[2] * side[2]).sqrt().max(1e-6);
                    out.top_faces.extend(arrow(from, d, side.map(|x| x / n), l, 1.2, true, c));
                }
            }
            // Где появится вошедший через парную дверь.
            if let Some(o) = t.at.door.and_then(|d| self.arrival_of(d.0)) {
                let m = stand(&o, Class::Static);
                let y = [m.r[0][1], m.r[1][1], m.r[2][1]];
                let x = [m.r[0][0], m.r[1][0], m.r[2][0]];
                out.top_faces.extend(arrow(add(m.t, [0.0, 0.0, 4.0]), y, x, 60.0, 3.0, true, [1.0, 0.9, 0.1, 1.0]));
            }
        }
        if self.borders {
            for (g, _) in &s.cells {
                let Some((x, y)) = g else { continue };
                let z = c.target[2];
                let p = |i: i32, j: i32| [(x + i) as f32 * CELL, (y + j) as f32 * CELL, z];
                let k = if *g == self.center() { [1.0, 1.0, 0.3, 1.0] } else { [0.3, 0.8, 1.0, 1.0] };
                out.top_lines.extend([([p(0, 0), p(1, 0)], k), ([p(1, 0), p(1, 1)], k), ([p(1, 1), p(0, 1)], k), ([p(0, 1), p(0, 0)], k)]);
            }
        }
        if let (Some((_, m)), true) = (self.spots().last(), self.gizmo != Gizmo::None) {
            let size = tools::per_point(c, m.pos, height) * 125.0 * self.handling.gizmo;
            tools::gizmo(self.gizmo, m.pos, &tools::axes(m, self.local), size, hot, &mut out);
        }
        out
    }
    /// Место из записи парной двери: оно относится к этой стороне.
    fn arrival_of(&self, other: Key) -> Option<Spot> {
        self.far_doors.iter().find(|d| d.0 == other).map(|d| d.1)
    }
    /// На сколько поднять объект, чтобы его низ встал на поверхность.
    pub fn low(&self, base: Key) -> f32 {
        self.stage.as_ref().and_then(|s| s.things.iter().find(|t| t.at.base == Some(base))).map_or(0.0, |t| -self.shape(t).lo[2]).clamp(0.0, 500.0)
    }
    /// Место на поверхности под указателем; если там пусто — перед камерой.
    fn aim(&self) -> V3 {
        let Some(c) = &self.cam else { return [0.0; 3] };
        self.last_mouse.and_then(|m| {
            let aspect = self.aspect;
            self.under(m, aspect, &[], true).map(|u| u.1).or_else(|| tools::on_plane(c, aspect, m, c.target, [0.0, 0.0, 1.0]).filter(|p| pick::between(*p, c.eye()).1 < c.distance * 4.0 + 2000.0))
        }).unwrap_or(c.target)
    }
    /// Открытый внешний мир.
    pub(super) fn outside(&self) -> Option<Key> {
        if let Some(Area::Outside(w, _)) = self.area { Some(w) } else { None }
    }
    fn center(&self) -> Option<(i32, i32)> {
        if let Some(Area::Outside(_, g)) = self.area { Some(g) } else { None }
    }
    /// Куда ставить новые объекты.
    pub(super) fn crew(&self) -> Option<&Crew> {
        self.crew.as_ref()
    }
    pub fn site(&self) -> Option<Site> {
        Some(match self.area? {
            Area::Inside(c) => Site::Cell(c),
            Area::Outside(w, _) => Site::World(w),
        })
    }
}

/// Правка, о которой попросило окно.
enum Do {
    Move(Vec<(Key, Spot)>),
    Drop,
    Copy(bool),
    /// Вставить; `true` — на прежнее место.
    Paste(bool),
    /// Перенести скопированное сюда вместо создания новых.
    Carry(bool),
    Clone,
    Erase,
    Open(Key),
    Base(Key),
    Place(Vec<Key>, Pt),
    /// Уронить выбранное по физике или остановить падение, оставив всё как лежит.
    Physics,
    /// То же, но падает и то, что стоит как в игре.
    Wake,
    Persist(bool),
    JoinDoors,
    Solid(Solid),
    Resize(Key, Grow),
    Layer(Key, Option<u32>),
    /// Связать цепочкой в порядке выбора; `true` — с ключевым словом.
    Link(bool),
    /// Включать вместе с последним выбранным; `true` — наоборот.
    Enable(bool),
    Activate,
    JoinRooms,
    Arrival,
    FarSide,
    Swap(Key),
    Cycle,
    ShowAll,
    Deeds,
    Pile,
    Seam,
    Unpile(Key),
}

impl Editor {
    /// Открыть ячейку в окне мира.
    pub fn open_cell(&mut self, cell: Key, at: Option<Key>) {
        let area = match self.s.world_of(cell) {
            None => Area::Inside(cell),
            Some(w) => {
                let g = at.and_then(|k| self.s.placed(k)).map(|p| p.spot.grid()).or_else(|| self.s.cell_at(cell)?.0).unwrap_or_default();
                Area::Outside(w, g)
            }
        };
        self.world.open(area, at);
        self.go(Mode::World);
    }

    pub(super) fn world_ui(&mut self, ui: &mut Ui) {
        self.keep_layers();
        self.world.poll(ui.ctx());
        if let Some(e) = &self.world.off {
            ui.centered_and_justified(|ui| ui.weak(e));
            return;
        }
        let Some(area) = self.world.area else {
            ui.centered_and_justified(|ui| ui.weak(t!("Дважды щёлкните ячейку в панели «Ячейки», чтобы открыть её здесь")));
            return;
        };
        if self.world.crew.is_none() {
            let start = self.world.start.take().unwrap_or_else(|| real(self.data(), self.s.base.plugins.iter().map(|p| p.name.clone()).chain([self.s.active_name().to_string()]).collect()));
            self.world.crew = Some(Crew::new(ui.ctx().clone(), start));
        }
        let want = (area, self.world.reach(), self.s.revision);
        if self.world.asked != Some(want) {
            self.world.id += 1;
            self.world.asked = Some(want);
            self.world.crew.as_ref().unwrap().open(self.world.id, area, want.1, self.s.share());
        }
        self.doors_of_picked();
        self.world.keep_prefs(ui);
        self.air_here();
        let mut act = None;
        self.ask_handling(ui);
        self.world_bar(ui, &mut act);
        if self.world.tool == Tool::Region {
            self.region_bar(ui);
            self.crops_ui(ui.ctx());
        }
        if self.world.tool == Tool::Land {
            self.land_bar(ui);
        }
        if self.world.tool == Tool::Nav {
            self.nav_refresh();
            self.nav_bar(ui);
        }
        egui::Panel::bottom("place").show(ui, |ui| act = act.take().or(self.place_bar(ui)));
        let act2 = self.canvas(ui);
        self.find_ui(ui.ctx());
        self.deeds_window(ui.ctx());
        self.layers_window(ui.ctx());
        self.pile_window(ui.ctx());
        if std::mem::take(&mut self.world.heavy) {
            self.say(t!("Падать нечему: у выбранных объектов нет подвижных тел"), true);
        }
        if self.world.falling == Some(true) {
            self.perform(Do::Physics);
        }
        if let Some(a) = act.or(act2) {
            self.perform(a);
        }
    }

    /// Места появления у парных дверей: они лежат в чужих ячейках.
    fn doors_of_picked(&mut self) {
        let of = Some((self.world.picked.clone(), self.s.revision));
        if self.world.far_for != of {
            self.world.far_doors = self.world.chosen().iter().filter_map(|t| t.at.door).filter_map(|d| Some((d.0, self.s.placed(d.0)?.door?.1))).collect();
            self.world.far_for = of;
        }
    }

    /// Верхняя строка: привязка, ручки, что показывать.
    /// Погода для окна: выбранная вручную или обычная для этого места.
    fn air_here(&mut self) {
        let Some(s) = &self.world.stage else { return };
        let Area::Outside(world, _) = s.area else { self.world.sight.weather = None; self.world.air_for = None; return };
        let want = (self.world.weather, s.weather, self.s.revision);
        if self.world.air_for == Some(want) {
            return;
        }
        let new = want.0.or(want.1).and_then(|k| self.s.weather(k)).map(|w| (w, self.s.climate_of(world)));
        // Та же погода остаётся прежней ссылкой: небо не собирается заново при каждой правке.
        if self.world.sight.weather.as_deref() != new.as_ref() {
            self.world.sight.weather = new.map(Arc::new);
        }
        self.world.air_for = Some(want);
    }
    fn world_bar(&mut self, ui: &mut Ui, act: &mut Option<Do>) {
        let keys = self.bound();
        let w = &mut self.world;
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut w.grid_on, t!("Сетка")).on_hover_text(t!("Двигать по сетке (Q)"));
            named(ui.add(egui::DragValue::new(&mut w.grid).range(1.0..=4096.0).speed(1.0)), t!("Шаг сетки"));
            ui.checkbox(&mut w.angle_on, t!("Угол")).on_hover_text(t!("Поворачивать по шагу (Ctrl+Q)"));
            named(ui.add(egui::DragValue::new(&mut w.angle).range(1.0..=180.0).speed(1.0).suffix("°")), t!("Шаг угла"));
            let t = match w.snap_to.and_then(|k| w.stage.as_ref()?.thing(k)) {
                Some(t) => tf!("сетка от: {}", t.look.label()),
                None if w.choose => t!("щёлкните объект…").into(),
                None => t!("сетка мира").into(),
            };
            if ui.button(t).on_hover_text(tf!("Привязать сетку к объекту: нажмите и щёлкните по нему. Ещё раз или {} — снова сетка мира", keys.text(Cmd::GridFrom))).clicked() {
                if w.snap_to.take().is_none() {
                    w.choose = !w.choose;
                }
            }
            ui.separator();
            for (g, t, k) in [(Gizmo::Move, t!("Сдвиг"), Cmd::Move), (Gizmo::Turn, t!("Поворот"), Cmd::Turn), (Gizmo::Scale, t!("Размер"), Cmd::Scale)] {
                let k = keys.text(k);
                if ui.selectable_label(w.gizmo == g, t).on_hover_text(tf!("Ручка ({k})")).clicked() {
                    w.gizmo = if w.gizmo == g { Gizmo::None } else { g };
                }
            }
            ui.checkbox(&mut w.local, t!("свои оси")).on_hover_text(tf!("Оси самого объекта вместо осей мира ({})", keys.text(Cmd::LocalAxes)));
            ui.separator();
            if ui.selectable_label(w.tool == Tool::Nav, t!("Навмеш")).on_hover_text(tf!("Правка навмеша ({})", keys.text(Cmd::Nav))).clicked() {
                w.tool = if w.tool == Tool::Nav { Tool::Objects } else { Tool::Nav };
            }
            if ui.selectable_label(w.tool == Tool::Land, t!("Земля")).on_hover_text(tf!("Высоты, текстуры и цвет земли ({})", keys.text(Cmd::Land))).clicked() {
                w.tool = if w.tool == Tool::Land { Tool::Objects } else { Tool::Land };
            }
            if ui.selectable_label(w.tool == Tool::Region, t!("Регионы")).on_hover_text(t!("Границы регионов этого мира")).clicked() {
                w.tool = if w.tool == Tool::Region { Tool::Objects } else { Tool::Region };
            }
            ui.menu_button(t!("Объёмы"), |ui| {
                for s in Solid::ALL {
                    if ui.button(s.title()).clicked() {
                        *act = Some(Do::Solid(s));
                    }
                }
            }).response.on_hover_text(t!("Триггеры, преграды, комнаты, порталы, окклюзия. Ставятся перед камерой"));
            if ui.selectable_label(w.layers_open, t!("Слои")).on_hover_text(t!("Спрятать или запереть сразу много объектов")).clicked() { w.layers_open ^= true }
            if ui.selectable_label(self.palette.open, t!("Палитра")).on_hover_text(t!("Любимые объекты со случайным разбросом: ставятся щелчком")).clicked() {
                self.palette.open ^= true;
            }
            let on = w.falling.is_some();
            if ui.add_enabled(on || !w.picked.is_empty(), egui::Button::selectable(on, t!("Физика"))).on_hover_text(t!("Выбранные предметы падают и сталкиваются с соседями (Run Havok Sim). Ещё раз — оставить как есть, Esc — вернуть на место. То, что вы не двигали, спит, пока его не заденут; Shift+щелчок будит всё")).clicked() {
                *act = Some(if ui.input(|i| i.modifiers.shift) { Do::Wake } else { Do::Physics });
            }
            w.weather_menu(ui, &self.s);
            let some = w.passed != 0;
            ui.menu_button(if some { RichText::new(t!("Выбирать")).color(ACCENT) } else { t!("Выбирать").into() }, |ui| {
                ui.weak(t!("Что можно выбрать мышью"));
                if ui.add_enabled(w.passed != 0, egui::Button::new(t!("Всё"))).clicked() { w.passed = 0 }
                ui.separator();
                egui::Grid::new("picks").num_columns(2).show(ui, |ui| for c in Class::ALL {
                    let mut on = w.passed >> c as u32 & 1 == 0;
                    if named(ui.checkbox(&mut on, c.title()), &tf!("Выбирать: {}", c.title())).changed() { w.passed ^= 1 << c as u32 }
                    if named(ui.small_button(t!("только")), &tf!("Только: {}", c.title())).clicked() { w.passed = !(1 << c as u32) }
                    ui.end_row();
                });
            }).response.on_hover_text(t!("Остальное мышь не замечает: удобно, когда мешают стены, растения или объёмы"));
            ui.menu_button(t!("Показать"), |ui| {
                ui.checkbox(&mut w.lit, t!("Свет ячейки и погоды")).on_hover_text(tf!("{}: Свет, туман и лампы, как в игре. Без галочки — ровный белый свет, при котором видны собственные цвета текстур", keys.text(Cmd::Light)));
                ui.checkbox(&mut w.radii, t!("Радиусы света")).on_hover_text(keys.text(Cmd::Radii));
                ui.checkbox(&mut w.water, t!("Вода")).on_hover_text(keys.text(Cmd::Water));
                ui.checkbox(&mut w.land, t!("Земля"));
                ui.checkbox(&mut w.sight.grass, t!("Трава")).on_hover_text(keys.text(Cmd::Grass));
                if matches!(w.area, Some(Area::Outside(..))) { ui.checkbox(&mut w.alone, t!("Только эта ячейка")).on_hover_text(t!("Без соседних ячеек и дальней земли")); }
                ui.add_enabled(!w.alone, egui::Checkbox::new(&mut w.sight.far, t!("Дальняя земля")));
                ui.checkbox(&mut w.sight.decals, t!("Декали на поверхностях"));
                ui.add_enabled(w.lit, egui::Checkbox::new(&mut w.sight.film, t!("Цветокоррекция (Image Space)"))).on_hover_text(t!("Насыщенность, яркость, контраст и тон из записи IMGS ячейки или погоды"));
                ui.checkbox(&mut w.borders, t!("Границы ячеек")).on_hover_text(keys.text(Cmd::Borders));
                ui.checkbox(&mut w.collisions, t!("Столкновения")).on_hover_text(keys.text(Cmd::Solids));
                ui.checkbox(&mut w.wire, t!("Каркас")).on_hover_text(keys.text(Cmd::Wire));
                ui.checkbox(&mut w.backs, t!("Изнанка стен")).on_hover_text(t!("Стены и потолки помещений сделаны односторонними: снаружи комната выглядит срезанной. С этой галочкой их видно с обеих сторон"));
                ui.checkbox(&mut w.animate, t!("Движение огня и воды")).on_hover_text(keys.text(Cmd::Animate));
                ui.separator();
                let mut all = markers(w.classes);
                if ui.checkbox(&mut all, t!("Все маркеры")).on_hover_text(keys.text(Cmd::Markers)).changed() {
                    w.classes = set_markers(w.classes, all);
                }
                ui.separator();
                for c in Class::ALL {
                    let mut on = w.classes >> c as u32 & 1 != 0;
                    if ui.checkbox(&mut on, c.title()).changed() {
                        w.classes ^= 1 << c as u32;
                    }
                }
                ui.separator();
                let n = w.hidden.len() + w.ghosts.len();
                if ui.add_enabled(n > 0, egui::Button::new(tf!("Показать скрытое ({n})")).shortcut_text(keys.text(Cmd::ShowAll))).clicked() {
                    (w.hidden, w.ghosts) = Default::default();
                }
            });
            if w.left > 0 {
                ui.spinner();
                ui.weak(tf!("моделей осталось: {}", w.left));
            }
            if !w.notes.is_empty() {
                ui.colored_label(ACCENT, tf!("замечаний: {}", w.notes.len())).on_hover_text(w.notes.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
            }
        });
    }

    /// Нижняя строка: что выбрано и его место числами.
    fn place_bar(&mut self, ui: &mut Ui) -> Option<Do> {
        let mut act = None;
        let w = &mut self.world;
        ui.horizontal(|ui| {
            let Some(t) = w.picked.last().and_then(|k| w.stage.as_ref()?.thing(*k)).cloned() else {
                let n = w.stage.as_ref().map_or(0, |s| s.things.len());
                ui.weak(if w.handling.hint { tf!("объектов: {n} · {}", w.keys_note()) } else { tf!("объектов: {n}") });
                return;
            };
            let k = t.at.key;
            let name = if t.at.edid.is_empty() { t.look.label() } else { format!("{} ({})", t.at.edid, t.look.label()) };
            if ui.link(name).on_hover_text(t!("Открыть свойства объекта")).clicked() {
                act = Some(Do::Open(k));
            }
            ui.weak(RichText::new(self.s.form_id(k)).monospace());
            if w.picked.len() > 1 {
                ui.weak(tf!("и ещё {}", w.picked.len() - 1));
            }
            let mut s = w.typed.filter(|x| x.0 == k).map_or(w.spot(&t), |x| x.1);
            let (mut live, mut done) = (false, false);
            let mut field = |ui: &mut Ui, v: egui::DragValue, n: &str| {
                let r = named(ui.add(v.update_while_editing(false)), n);
                live |= r.changed() || r.dragged();
                done |= r.drag_stopped() || (r.changed() && !r.dragged());
            };
            for (i, n) in ["X", "Y", "Z"].iter().enumerate() {
                field(ui, egui::DragValue::new(&mut s.pos[i]).speed(1.0).prefix(format!("{n} ")).max_decimals(3), n);
            }
            for (i, n) in [t!("Поворот X"), t!("Поворот Y"), t!("Поворот Z")].iter().enumerate() {
                // Тысячные доли градуса — шум вычислений: «−0,0°» никому не нужно.
                let mut a = s.rot[i].to_degrees();
                if a.abs() < 0.005 { a = 0.0 }
                let shown = a;
                field(ui, egui::DragValue::new(&mut a).speed(0.5).suffix("°").max_decimals(2), n);
                if (a - shown).abs() > 1e-4 {
                    s.rot[i] = a.rem_euclid(360.0).to_radians();
                }
            }
            let vol = w.volume(&t);
            // У объёма и лампы вместо масштаба — размеры и радиус.
            if vol.is_none() && t.look.bulb.is_none() {
                field(ui, egui::DragValue::new(&mut s.scale).speed(0.01).range(0.01..=10.0).prefix("× ").max_decimals(2), t!("Масштаб"));
            }
            let size = |ui: &mut Ui, v: &mut f32, lo: f32, t: &str, n: &str| -> (bool, bool) {
                let r = named(ui.add(egui::DragValue::new(v).speed(1.0).range(lo..=200_000.0).prefix(t).max_decimals(1).update_while_editing(false)), n);
                (r.changed() || r.dragged(), r.drag_stopped() || (r.changed() && !r.dragged()))
            };
            if let Some(v) = vol {
                let mut half = v.half;
                let (mut on, mut end) = (false, false);
                let sides: &[(usize, &str, &str)] = match v.kind { 2 => &[(0, t!("радиус "), t!("Радиус объёма"))], 3 => &[(0, t!("ширина "), t!("Ширина")), (2, t!("высота "), t!("Высота"))], _ => &[(0, t!("ширина "), t!("Ширина")), (1, t!("глубина "), t!("Глубина")), (2, t!("высота "), t!("Высота"))] };
                for (i, t, n) in sides {
                    // В записи лежат половины сторон, а человеку нужна сторона целиком; у шара — радиус.
                    let k = if v.kind == 2 { 1.0 } else { 2.0 };
                    let mut x = half[*i] * k;
                    let (a, b) = size(ui, &mut x, 0.0, t, n);
                    half[*i] = x / k;
                    (on, end) = (on | a, end | b);
                }
                if v.kind == 2 { half = [half[0]; 3] }
                if on && half != v.half { w.grown = Some((k, Grow::Volume(half))) }
                if end { act = Some(Do::Resize(k, Grow::Volume(half))) }
                // Слой решает, кого объём останавливает.
                if t.at.base == Some(builtin::COLLISION) || t.look.sig == *b"ACTI" {
                    let list = w.hit_layers.get_or_insert_with(|| self.s.collision_layers());
                    let name = t.at.layer.map_or(t!("слой по умолчанию").to_string(), |n| list.iter().find(|l| l.0 == n).map_or(tf!("слой {n}"), |l| l.1.clone()));
                    let mut new = t.at.layer;
                    let r = egui::ComboBox::from_id_salt("layer").width(150.0).height(400.0).selected_text(name).show_ui(ui, |ui| {
                        ui.selectable_value(&mut new, None, t!("слой по умолчанию"));
                        for (n, l) in list.iter() {
                            ui.selectable_value(&mut new, Some(*n), format!("{l} ({n})"));
                        }
                    });
                    named(r.response, t!("Слой столкновений"));
                    if new != t.at.layer { act = Some(Do::Layer(k, new)) }
                }
            }
            if let (Some((all, own)), Some(b)) = (w.radius(&t), t.look.bulb) {
                let mut r = all;
                let (on, end) = size(ui, &mut r, 0.0, t!("радиус "), t!("Радиус света"));
                if on && r != all { w.grown = Some((k, Grow::Radius(r - b.radius))) }
                if end { act = Some(Do::Resize(k, Grow::Radius(if r == all { own } else { r - b.radius }))) }
            }
            if live && s != w.spot(&t) {
                w.typed = Some((k, s));
                w.moved.retain(|m| m.0 != k);
                w.moved.push((k, s));
            }
            if done {
                w.typed = None;
                act = Some(Do::Move(vec![(k, s)]));
            }
        });
        act
    }

    fn canvas(&mut self, ui: &mut Ui) -> Option<Do> {
        let mine = self.dock.is(dock::Pane::World) && !self.modal() && !ui.ctx().egui_wants_keyboard_input();
        let (rect, r) = ui.allocate_exact_size(ui.available_size().max(egui::vec2(60.0, 60.0)), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Окно мира")));
        ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(41, 43, 48));
        let aspect = rect.width() / rect.height();
        let to = |p: egui::Pos2| [(p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height()];
        let mouse = ui.input(|i| i.pointer.latest_pos()).map(to);
        self.world.aspect = aspect;
        if r.hovered() {
            self.world.last_mouse = mouse;
        }
        let mut act = None;
        let mut hot = None;
        if self.world.cam.is_some() && self.world.stage.is_some() {
            let wide = 125.0 * self.world.handling.gizmo;
            let size = |c: &Camera, p: V3| tools::per_point(c, p, rect.height()) * wide;
            if let (Some(m), Some((_, s)), Some(c)) = (mouse.filter(|_| r.hovered() && self.world.hold.is_none()), self.world.spots().last(), &self.world.cam) {
                hot = tools::hot(self.world.gizmo, c, aspect, m, s.pos, &tools::axes(s, self.world.local), size(c, s.pos), 9.0 / rect.height());
            }
            match self.world.tool {
                Tool::Objects => {
                    act = self.mouse(ui, &r, mouse, aspect, hot);
                    self.follow();
                    if mine {
                        if !self.world.flying() { act = act.or(self.world_keys(ui, rect.height())); }
                    }
                }
                Tool::Region => {
                    self.region_mouse(ui, &r, mouse, aspect);
                    if mine && !self.world.flying() {
                        self.region_keys(ui);
                    }
                }
                Tool::Land => {
                    self.land_mouse(ui, &r, mouse, aspect);
                    if !self.world.soil.busy() { self.follow() }
                    if mine && !self.world.flying() {
                        self.land_keys(ui);
                    }
                }
                Tool::Nav => {
                    self.nav_mouse(ui, &r, mouse, aspect);
                    self.follow();
                    if mine && !self.world.flying() {
                        self.nav_keys(ui);
                    }
                }
            }
        }
        let w = &mut self.world;
        let unseen = w.unseen();
        if let Some(c) = &w.cam {
            let px = ui.ctx().pixels_per_point();
            if w.animate {
                w.time += ui.input(|i| i.stable_dt.min(0.1));
                ui.ctx().request_repaint();
            }
            let held = match &w.hold {
                Some(Hold::Move { axis, .. }) => Some(*axis),
                Some(Hold::Turn { axis, .. }) => Some([Axis::X, Axis::Y, Axis::Z][*axis]),
                _ => hot,
            };
            let mut strokes = w.strokes(rect.height(), held);
            if w.tool == Tool::Region { w.region.overlay(c, rect.height(), &|x, y| w.soil_height(x, y), &mut strokes) }
            if w.tool == Tool::Land {
                w.soil.overlay(&|x, y| w.soil_height(x, y), w.center(), &mut strokes);
                if w.soil.job == super::landmode::Job::Flow { w.flow.overlay(c, rect.height(), &|x, y| w.wet_height(x, y), w.center(), &mut strokes) }
            }
            let sheet = if w.tool == Tool::Nav { w.nav.overlay(c, rect.height(), &mut strokes); w.nav.sheet.clone() } else { None };
            let v = View {
                cam: *c, size: (((rect.width() * px) as u32).clamp(16, 4096), ((rect.height() * px) as u32).clamp(16, 4096)), time: w.animate.then_some(w.time), moved: w.moved.clone(),
                hidden: unseen, ghosts: w.ghosts.clone(), classes: if w.bare() { 0 } else { w.classes }, even: !w.lit, wire: w.wire, backs: w.backs, collisions: w.collisions, water: w.water, land: w.land, strokes: Arc::new(strokes), sheet, fresh: w.soil.fresh.clone(), sight: if w.alone { Sight { far: false, ..w.sight.clone() } } else { w.sight.clone() },
            };
            if w.sent.as_ref() != Some(&v) {
                if let Some(k) = &w.crew {
                    k.view(v.clone());
                }
                w.sent = Some(v);
            }
        }
        let say = |t: &str, c| {
            let g = ui.painter().layout(t.into(), egui::FontId::proportional(13.0), c, rect.width() - 40.0);
            ui.painter().galley(rect.center() - g.size() / 2.0, g, c);
        };
        match (&w.err, &w.image) {
            (Some(e), _) => say(e, ERR),
            (_, Some((_, t))) => {
                ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            _ => say(t!("Открываю ячейку…"), egui::Color32::from_gray(165)),
        }
        if let (Some(Hold::Frame { from }), Some(m)) = (&w.hold, mouse) {
            let p = |q: Pt| egui::pos2(rect.left() + q[0] * rect.width(), rect.top() + q[1] * rect.height());
            let q = egui::Rect::from_two_pos(p(*from), p(m)).intersect(rect);
            ui.painter().rect(q, 0.0, ACCENT.linear_multiply(0.12), (1.0, ACCENT), egui::StrokeKind::Inside);
        }
        if w.choose || w.want_ref.is_some() {
            let t = if w.choose { t!("Щёлкните объект, к которому привязать сетку. Esc — отмена") } else { t!("Щёлкните объект, на который нужна ссылка. Esc — отмена") };
            ui.painter().text(rect.center_top() + egui::vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(14.0), ACCENT);
        }
        if let Some(t) = w.flight_note() {
            let at = rect.center_top() + egui::vec2(0.0, 14.0);
            let g = ui.painter().layout_no_wrap(t, egui::FontId::proportional(13.0), egui::Color32::from_gray(225));
            let b = egui::Rect::from_center_size(at, g.size() + egui::vec2(16.0, 6.0));
            ui.painter().rect_filled(b, 4.0, egui::Color32::from_black_alpha(150));
            ui.painter().galley(b.center() - g.size() / 2.0, g, egui::Color32::from_gray(225));
        }
        let one = w.picked.last().copied();
        // Отпущенная после полёта правая кнопка меню не открывает.
        if w.tool != Tool::Objects || w.drive.landed {
            return act;
        }
        r.context_menu(|ui| {
            let n = self.world.picked.len();
            let keys = self.bound();
            let mut item = |on: bool, t: &str, k: &str, a: Do| {
                if ui.add_enabled(on, egui::Button::new(t).shortcut_text(k)).clicked() {
                    act = Some(a);
                }
            };
            if let Some(k) = one {
                item(true, t!("Свойства объекта"), t!("двойной щелчок"), Do::Open(k));
                item(true, t!("Базовый объект"), "", Do::Base(k));
                item(true, t!("Опустить на поверхность"), &keys.text(Cmd::Drop), Do::Drop);
                item(true, t!("Уронить по физике"), "", Do::Physics);
                item(true, t!("Дублировать"), &keys.text(Cmd::Clone), Do::Clone);
            }
            item(n > 0, t!("Копировать"), "Ctrl+C", Do::Copy(false));
            item(n > 0, t!("Вырезать"), "Ctrl+X", Do::Copy(true));
            let held = self.world.held.is_some();
            item(held, t!("Вставить"), "Ctrl+V", Do::Paste(false));
            item(held, t!("Вставить на прежнее место"), &keys.text(Cmd::PasteSame), Do::Paste(true));
            item(held, t!("Перенести сюда"), &keys.text(Cmd::Carry), Do::Carry(false));
            item(n > 0, t!("Видно, прозрачно, скрыто"), &keys.text(Cmd::Cycle), Do::Cycle);
            item(true, t!("Показать всё скрытое"), &keys.text(Cmd::ShowAll), Do::ShowAll);
            let kept = one.and_then(|k| self.world.stage.as_ref()?.thing(k)).is_some_and(|t| t.at.persistent());
            item(n > 0, if kept { t!("Сделать временным") } else { t!("Сделать постоянным") }, "", Do::Persist(!kept));
            if n > 1 {
                item(true, t!("Связать по порядку выбора (Linked Ref)"), "", Do::Link(false));
                item(true, t!("Связать с ключевым словом…"), "", Do::Link(true));
                item(true, t!("Включать вместе с последним выбранным"), "", Do::Enable(false));
                item(true, t!("Включать, когда последний выключен"), "", Do::Enable(true));
                item(true, t!("Активировать вместе с последним"), "", Do::Activate);
            }
            if n == 2 {
                item(true, t!("Соединить две двери"), "", Do::JoinDoors);
            }
            let main = one.and_then(|k| self.world.stage.as_ref()?.thing(k)).cloned();
            if let Some(t) = &main {
                if t.at.base == Some(builtin::PORTAL) {
                    item(true, t!("Связать портал с комнатами"), "", Do::JoinRooms);
                }
                if t.at.door.is_some() {
                    item(true, t!("Перейти на ту сторону двери"), "", Do::FarSide);
                    item(true, t!("Вошедший появляется здесь, под указателем"), "", Do::Arrival);
                }
            }
            if let Some(b) = self.current.filter(|b| self.s.sig_of(*b).and_then(fk_core::place::placed_as).is_some()) {
                item(n > 0, &tf!("Заменить на {}", self.s.row(b).map_or(String::new(), |r| r.edid.to_string())), "", Do::Swap(b));
            }
            item(n > 1, t!("Сгладить стык моделей"), "", Do::Seam);
            item(n > 1, t!("Собрать в одну статику…"), "", Do::Pile);
            if let Some(t) = main.filter(|t| n == 1 && t.look.path.to_lowercase().contains("scol\\")) { item(true, t!("Разобрать на части"), "", Do::Unpile(t.at.key)) }
            item(n > 0, t!("Действия над выбранными…"), &keys.text(Cmd::Deeds), Do::Deeds);
            item(n > 0, t!("Удалить"), &keys.text(Cmd::Erase), Do::Erase);
        });
        act
    }

    /// Мышь в окне мира.
    fn mouse(&mut self, ui: &mut Ui, r: &egui::Response, mouse: Option<Pt>, aspect: f32, hot: Option<Axis>) -> Option<Do> {
        use egui::PointerButton as B;
        let w = &mut self.world;
        let m = mouse?;
        let mods = ui.input(|i| i.modifiers);
        let down = |k: K| ui.input(|i| i.key_down(k)) && !ui.ctx().egui_wants_keyboard_input();
        let h = r.rect.height();
        // Перетаскивание записей из таблицы.
        if let Some(k) = r.dnd_release_payload::<Vec<Key>>() {
            return Some(Do::Place(k.to_vec(), m));
        }
        let pivot = w.spots().last().map(|s| s.1.pos);
        let steer = w.steer(ui, r, pivot);
        let c = *w.cam.as_ref()?;
        let press = ui.input(|i| i.pointer.press_origin()).map(|p| [(p.x - r.rect.left()) / r.rect.width(), (p.y - r.rect.top()) / r.rect.height()]);
        let line = |w: &mut World| {
            // Z, X и C держат ось; C — это Y, как в CK.
            let a = if down(K::Z) { Some(Axis::Z) } else if down(K::X) { Some(Axis::X) } else if down(K::C) { Some(Axis::Y) } else { None };
            w.c_used |= a == Some(Axis::Y);
            a
        };
        if let (true, Some(from)) = (r.drag_started(), press) {
            let start = w.spots();
            let grabbed = || w.under(from, aspect, &[], false).is_some_and(|u| w.picked.contains(&u.0));
            let hold = if steer {
                Hold::Camera
            } else if r.drag_started_by(B::Primary) {
                // У главного объекта может не быть масштаба: тогда растёт его объём или радиус.
                let main = w.chosen().last().cloned();
                let grow = main.as_ref().and_then(|t| w.volume(t).map(|v| Grow::Volume(v.half)).or(w.radius(t).map(|r| Grow::Radius(r.1))));
                let resize = |axis: Option<usize>, start: Vec<(Key, Spot)>| match (&main, grow) {
                    (Some(t), Some(was)) => Hold::Grow { from, key: t.at.key, was, axis },
                    _ => Hold::Scale { from, start },
                };
                match hot {
                    _ if start.is_empty() => Hold::Frame { from },
                    _ if down(K::S) => resize(None, start),
                    Some(a) => match w.gizmo {
                        Gizmo::Turn => Hold::Turn { from, axis: a.index(), start },
                        Gizmo::Scale => resize(Some(a.index()), start),
                        _ => Hold::Move { from, axis: a, start },
                    },
                    None if grabbed() || down(K::Z) || down(K::X) || down(K::C) => {
                        let axis = line(w).unwrap_or(Axis::Plane(2));
                        Hold::Move { from, axis, start }
                    }
                    None => Hold::Frame { from },
                }
            } else if r.drag_started_by(B::Secondary) && !start.is_empty() {
                let axis = line(w).unwrap_or(Axis::Z).index();
                Hold::Turn { from, axis, start }
            } else {
                Hold::Camera
            };
            w.hold = Some(hold);
        }
        let mut act = None;
        let snap = w.snap();
        let main = |s: &Vec<(Key, Spot)>| s.len().saturating_sub(1);
        if let Some(hold) = w.hold.clone() {
            // Пока идёт правка, камеру двигают те же клавиши, и предмет остаётся под указателем.
            let new = match &hold {
                Hold::Move { from, axis, start } => start.last().map(|(_, s)| {
                    let f = tools::axes(s, w.local);
                    tools::shift(start, main(start), tools::drag(&c, aspect, *from, m, s.pos, *axis, &f), *axis, &f, &snap)
                }),
                Hold::Turn { from, axis, start } => Some(tools::rotate(start, main(start), (m[0] - from[0]) * aspect * h * 0.5 * w.handling.turn, *axis, w.local, &snap)),
                Hold::Scale { from, start } => Some(tools::scale(start, ((m[0] - from[0]) * aspect * 2.0).exp())),
                _ => None,
            };
            if let Some(n) = new {
                w.moved = n;
            }
            if let Hold::Grow { from, key, was, axis } = &hold {
                let spot = w.chosen().last().map(|t| w.spot(t)).unwrap_or_default();
                let far = ((m[0] - from[0]) * aspect * 2.0).exp();
                let new = match (was, axis) {
                    // За стрелку тянут одну сторону: грань едет за указателем.
                    (Grow::Volume(h), Some(i)) => {
                        let f = tools::axes(&spot, true);
                        let d = tools::drag(&c, aspect, *from, m, spot.pos, [Axis::X, Axis::Y, Axis::Z][*i], &f);
                        let d: f32 = (0..3).map(|k| d[k] * f[*i][k]).sum();
                        let mut h = *h;
                        h[*i] = (h[*i] + d).max(1.0);
                        if snap.grid > 0.0 { h[*i] = ((h[*i] * 2.0 / snap.grid).round() * snap.grid / 2.0).max(1.0) }
                        Grow::Volume(h)
                    }
                    (Grow::Volume(h), None) => Grow::Volume(h.map(|x| if x > 1.0 { (x * far).max(1.0) } else { x })),
                    (Grow::Radius(r), _) => {
                        let base = w.chosen().last().and_then(|t| t.look.bulb).map_or(0.0, |b| b.radius);
                        Grow::Radius(((base + r).max(8.0) * far - base).round())
                    }
                };
                w.grown = Some((*key, new));
            }
            if !r.dragged() {
                w.hold = None;
                match hold {
                    Hold::Move { start, .. } | Hold::Turn { start, .. } | Hold::Scale { start, .. } => {
                        if ui.input(|i| i.key_pressed(K::Escape)) || w.moved == start {
                            w.moved.clear();
                        } else {
                            act = Some(Do::Move(w.moved.clone()));
                        }
                    }
                    Hold::Frame { from } => {
                        let (lo, hi) = ([from[0].min(m[0]), from[1].min(m[1])], [from[0].max(m[0]), from[1].max(m[1])]);
                        let s = w.stage.clone()?;
                        let mut got: Vec<Key> = s.things.iter().filter(|t| w.shown(t) && w.pickable(t)).filter(|t| {
                            let q = w.shape(t).corners(&w.at(t));
                            let mid: V3 = std::array::from_fn(|i| (q[0][i] + q[7][i]) / 2.0);
                            c.project(mid, aspect).is_some_and(|(p, _)| (0..2).all(|i| (lo[i]..=hi[i]).contains(&p[i])))
                        }).map(|t| t.at.key).collect();
                        if mods.command {
                            got.retain(|k| !w.picked.contains(k));
                            w.picked.extend(got);
                        } else {
                            w.picked = got;
                        }
                    }
                    Hold::Grow { key, was, .. } => match w.grown {
                        Some((_, g)) if g != was && !ui.input(|i| i.key_pressed(K::Escape)) => act = Some(Do::Resize(key, g)),
                        _ => w.grown = None,
                    },
                    Hold::Camera => {}
                }
            }
        }
        let right = w.right_click(r);
        if r.clicked() || r.double_clicked() || right {
            if self.palette.paint && self.palette.open && r.clicked() && !mods.command && w.want_ref.is_none() && !w.choose {
                if let Some(h) = w.surface(m, aspect) {
                    self.paint(h.0, h.1);
                }
                return act;
            }
            let hit = w.under(m, aspect, &[], false).map(|u| u.0);
            if w.choose {
                (w.snap_to, w.choose) = (hit, false);
                w.grid_on |= hit.is_some();
            } else if let (Some((target, only)), false) = (w.want_ref.clone(), right) {
                let fits = |k: Key| only.is_none_or(|o| w.stage.as_ref().and_then(|s| s.thing(k)).is_some_and(|t| t.look.sig == o));
                match hit {
                    Some(k) if fits(k) => {
                        w.want_ref = None;
                        self.picked(target, k);
                    }
                    Some(_) => self.say(t!("Здесь нужен объект другого рода"), true),
                    None => {}
                }
            } else if r.double_clicked() {
                return hit.map(Do::Open);
            } else if right {
                // Меню относится к тому, по чему щёлкнули.
                if let Some(k) = hit.filter(|k| !w.picked.contains(k)) {
                    w.picked = vec![k];
                }
            } else {
                match hit {
                    Some(k) if mods.command => match w.picked.iter().position(|p| *p == k) {
                        Some(i) => drop(w.picked.remove(i)),
                        None => w.picked.push(k),
                    },
                    Some(k) => w.picked = vec![k],
                    None if !mods.command => w.picked.clear(),
                    None => {}
                }
            }
        }
        act
    }

    /// Снаружи сцена едет за камерой: соседние ячейки подгружаются сами.
    fn follow(&mut self) {
        let w = &mut self.world;
        if w.hold.as_ref().is_some_and(|h| !matches!(h, Hold::Camera)) {
            return;
        }
        if let (Some(Area::Outside(k, g)), Some(c)) = (w.area, &w.cam) {
            let m = middle(g);
            // Запас в четверть ячейки, чтобы на границе сцена не прыгала туда и обратно.
            if (0..2).any(|i| (c.target[i] - m[i]).abs() > CELL * 0.75) {
                let g = Spot { pos: c.target, ..Default::default() }.grid();
                w.area = Some(Area::Outside(k, g));
                // Список ячеек идёт за камерой.
                if self.general.follow { if let Some(c) = self.s.grid_cell(k, g) { (self.cells_view.world, self.cells_view.cell) = (Some(k), Some(c)) } }
            }
        }
    }

    fn world_keys(&mut self, ui: &mut Ui, height: f32) -> Option<Do> {
        let keys = self.bound();
        let ctx = ui.ctx().clone();
        let unhide = self.general.unhide;
        let on = |c: Cmd| keys.hit(&ctx, c);
        let hit = |m: Modifiers, k: K| ui.input_mut(|i| i.consume_key(m, k));
        let (n, c) = (Modifiers::NONE, Modifiers::COMMAND);
        if on(Cmd::PasteSame) { return Some(Do::Paste(true)) }
        if on(Cmd::CarrySame) { return Some(Do::Carry(true)) }
        if on(Cmd::Carry) { return Some(Do::Carry(false)) }
        // Копирование и вставку система присылает отдельными событиями.
        let event = |f: fn(&egui::Event) -> bool| ui.input(|i| i.events.iter().any(f));
        if event(|e| matches!(e, egui::Event::Copy)) || hit(c, K::C) { return Some(Do::Copy(false)) }
        if event(|e| matches!(e, egui::Event::Cut)) || hit(c, K::X) { return Some(Do::Copy(true)) }
        if event(|e| matches!(e, egui::Event::Paste(_))) || hit(c, K::V) { return Some(Do::Paste(false)) }
        if on(Cmd::Nav) { self.world.tool = Tool::Nav; return None }
        if on(Cmd::Land) { self.world.tool = Tool::Land; return None }
        if on(Cmd::Clone) { return Some(Do::Clone) }
        if on(Cmd::Erase) { return Some(Do::Erase) }
        if on(Cmd::Deeds) { return Some(Do::Deeds) }
        if on(Cmd::Find) { self.world.find.get_or_insert_default().focus = true }
        if on(Cmd::FindNext) { self.find_next(1) }
        if on(Cmd::FindBack) { self.find_next(-1) }
        let w = &mut self.world;
        if on(Cmd::ShowAll) { return Some(Do::ShowAll) }
        if on(Cmd::GridFrom) { (w.snap_to, w.choose) = (None, w.snap_to.is_none() && !w.choose) }
        if on(Cmd::Angle) { w.angle_on ^= true }
        if on(Cmd::Grid) { w.grid_on ^= true }
        if on(Cmd::Focus) {
            let all = w.chosen();
            w.focus(&all);
        }
        if on(Cmd::Drop) { return Some(Do::Drop) }
        if on(Cmd::Water) { w.water ^= true }
        for (k, g) in [(Cmd::Move, Gizmo::Move), (Cmd::Turn, Gizmo::Turn), (Cmd::Scale, Gizmo::Scale)] {
            if on(k) { w.gizmo = if w.gizmo == g { Gizmo::None } else { g } }
        }
        if on(Cmd::Cycle) { return Some(Do::Cycle) }
        if on(Cmd::LocalAxes) { w.local ^= true }
        if on(Cmd::Deselect) { w.picked.clear() }
        if on(Cmd::Markers) { w.classes = set_markers(w.classes, !markers(w.classes)) }
        if on(Cmd::Radii) { w.radii ^= true }
        if on(Cmd::Light) { w.lit ^= true }
        if on(Cmd::Borders) { w.borders ^= true }
        if on(Cmd::Animate) { w.animate ^= true }
        if on(Cmd::Wire) { w.wire ^= true }
        if on(Cmd::Grass) { w.sight.grass ^= true }
        if on(Cmd::Sky) { w.sight.sky ^= true }
        if on(Cmd::Solids) { w.collisions ^= true }
        if on(Cmd::Alone) { w.alone ^= true }
        if on(Cmd::Refresh) {
            w.asked = None;
            if unhide { return Some(Do::ShowAll) }
        }
        if hit(n, K::Escape) {
            (w.choose, w.want_ref) = (false, None);
            if w.falling.take().is_some() {
                w.moved.clear();
                if let Some(c) = &w.crew { c.drop(vec![], vec![]) }
            }
        }
        let turn = std::f32::consts::FRAC_PI_2;
        if let Some(k) = &mut w.cam {
            if on(Cmd::Top) { (k.yaw, k.pitch) = (0.0, 1.55) }
            if on(Cmd::Flat) { k.fov = if k.fov > 0.0 { 0.0 } else { w.handling.fov.to_radians() } }
            // C отпущена и не служила осью: следующий вид — спереди, справа, сзади, слева, сверху.
            if ui.input(|i| i.key_released(K::C)) && !std::mem::take(&mut w.c_used) {
                let side = if k.pitch > 1.5 { 0 } else { ((k.yaw / turn).round() as i32).rem_euclid(4) + 1 };
                (k.yaw, k.pitch) = if side == 4 { (0.0, 1.55) } else { (side as f32 * turn, 0.0) };
            }
        }
        // Стрелки сдвигают выбранное на шаг сетки, как их видно на экране.
        let by = if w.grid_on { w.grid } else { w.handling.step };
        let mut go = [0.0f32; 3];
        for (k, x, y, z) in [(K::ArrowRight, 1.0, 0.0, 0.0), (K::ArrowLeft, -1.0, 0.0, 0.0), (K::ArrowUp, 0.0, 1.0, 0.0), (K::ArrowDown, 0.0, -1.0, 0.0), (K::PageUp, 0.0, 0.0, 1.0), (K::PageDown, 0.0, 0.0, -1.0)] {
            if hit(n, k) { go = add(go, [x, y, z]) }
        }
        let _ = height;
        if go != [0.0; 3] {
            let yaw = (w.cam.as_ref()?.yaw / turn).round() * turn;
            let (sn, cs) = yaw.sin_cos();
            let d = [(go[0] * cs + go[1] * sn).round() * by, (go[1] * cs - go[0] * sn).round() * by, go[2] * by];
            let all: Vec<(Key, Spot)> = w.spots().into_iter().map(|(k, s)| (k, Spot { pos: add(s.pos, d), ..s })).collect();
            if !all.is_empty() { return Some(Do::Move(all)) }
        }
        None
    }

    fn perform(&mut self, a: Do) {
        let wake = matches!(a, Do::Wake);
        let picked = self.world.picked.clone();
        if let Do::Move(v) = &a {
            self.world.moved = v.clone();
        }
        match a {
            Do::Move(v) => {
                let r = self.s.move_to(&v);
                if self.done(r, |_| None).is_none() {
                    self.world.moved.clear();
                }
                self.world.moved_at = self.s.revision;
            }
            Do::Drop => {
                let v = self.dropped();
                if v.is_empty() {
                    self.say(t!("Под выбранным ничего нет"), true);
                } else {
                    self.perform(Do::Move(v));
                }
            }
            Do::Copy(cut) => {
                let items = self.world.spots();
                if items.is_empty() {
                    return;
                }
                self.world.held = Some(Held { from: Arc::new(self.s.share()), items });
                if cut { self.erase_picked() } else { self.say(tf!("Скопировано: {}", picked.len()), false) }
            }
            Do::Paste(same) | Do::Carry(same) => {
                let (Some(h), Some(to)) = (self.world.held.take(), self.world.site()) else { return };
                let items = if same { h.items.clone() } else { self.under_mouse(&h.items) };
                if matches!(a, Do::Carry(_)) {
                    let r = self.s.carry(&items, to);
                    if self.done(r, |_| Some(tf!("Перенесено: {}", items.len()))).is_some() {
                        self.world.picked = items.iter().map(|i| i.0).collect();
                    }
                } else {
                    let r = self.s.paste(&h.from, &items, to);
                    if let Some(v) = self.done(r, |v| Some(tf!("Вставлено: {}", v.len()))) {
                        self.pick_new(v);
                    }
                }
                self.world.held = Some(h);
            }
            Do::Clone => {
                let (items, Some(to)) = (self.world.spots(), self.world.site()) else { return };
                if items.is_empty() {
                    return;
                }
                let from = self.s.share();
                let r = self.s.paste(&from, &items, to);
                if let Some(v) = self.done(r, |v| Some(tf!("Создано копий: {}. Они стоят на месте оригиналов", v.len()))) {
                    self.pick_new(v);
                }
            }
            Do::Erase => self.erase_picked(),
            Do::Open(k) => {
                self.world.picked.retain(|p| *p != k);
                self.world.picked.push(k);
                self.open(k);
                self.tab = Tab::Fields;
                self.show_pane(dock::Pane::Record);
            }
            Do::Base(k) => {
                if let Some(b) = self.s.placed(k).and_then(|p| p.base) {
                    self.goto(b);
                    self.show_pane(dock::Pane::Record);
                }
            }
            Do::Place(keys, m) => self.place_new(&keys, Some(m)),
            Do::Physics | Do::Wake => match self.world.falling.take() {
                Some(_) => {
                    if let Some(c) = &self.world.crew {
                        c.drop(vec![], vec![]);
                    }
                    // Кто не сдвинулся, тот в плагин не попадает.
                    let was: Vec<(Key, Spot)> = self.world.chosen().iter().map(|t| (t.at.key, t.at.spot)).collect();
                    let same = |a: &Spot, b: &Spot| (0..3).all(|i| (a.pos[i] - b.pos[i]).abs() < 0.05) && { let (x, y) = (fk_core::place::matrix(a.rot), fk_core::place::matrix(b.rot)); (0..9).all(|i| (x[i / 3][i % 3] - y[i / 3][i % 3]).abs() < 2e-3) };
                    self.world.moved.retain(|m| !was.iter().any(|w| w.0 == m.0 && same(&w.1, &m.1)));
                    let v = self.world.moved.clone();
                    if !v.is_empty() {
                        self.perform(Do::Move(v));
                    }
                }
                None => {
                    let all = self.world.spots();
                    if all.is_empty() {
                        return;
                    }
                    let poise = self.s.poise(&all.iter().map(|s| s.0).collect::<Vec<_>>());
                    let count = |p: Poise| poise.iter().filter(|x| **x == p).count();
                    let (held, sleep) = (count(Poise::Held), count(Poise::Asleep));
                    let of = |p: Poise| all.iter().zip(&poise).filter(move |x| *x.1 == p).map(|x| *x.0);
                    // Единственный выбранный предмет просят уронить нарочно.
                    let asleep: Vec<Key> = if wake || all.len() == 1 { vec![] } else { of(Poise::Asleep).map(|s| s.0).collect() };
                    if held == all.len() {
                        self.say(t!("Эти предметы держит стойка, полка или флаг «Don't Havok Settle»: в игре они не падают"), true);
                        return;
                    }
                    if held + asleep.len() == all.len() {
                        self.say(t!("Все выбранные предметы стоят так, как их поставили авторы: физика их не трогает. Shift+щелчок по «Физика» разбудит их"), true);
                        return;
                    }
                    if let Some(c) = &self.world.crew {
                        c.drop(of(Poise::Free).chain(of(Poise::Asleep)).collect(), asleep.clone());
                        self.world.falling = Some(false);
                    }
                    if held + asleep.len() > 0 {
                        self.say(tf!("Падают: {}. На месте: {held} держат стойки, {} спят, пока их не заденут", all.len() - held - asleep.len(), if asleep.is_empty() { 0 } else { sleep }), false);
                    }
                }
            },
            Do::Pile => self.open_pile(),
            Do::Seam => self.smooth_seams(),
            Do::Unpile(k) => self.unpile(k),
            Do::Deeds => { self.deeds.get_or_insert_default(); }
            Do::Persist(on) => {
                let r = self.s.set_persistent(&picked, on);
                self.done(r, |_| Some(if on { t!("Объекты стали постоянными") } else { t!("Объекты стали временными") }.into()));
            }
            Do::JoinDoors => {
                let r = self.s.join_doors(picked[0], picked[1]);
                self.done(r, |_| Some(t!("Двери соединены").into()));
            }
            Do::Solid(s) => match s.base() {
                Some(b) => self.place_volume(s, b),
                None => {
                    let sig = if s == Solid::Acoustic { *b"ASPC" } else { *b"ACTI" };
                    self.picker = Some(Picker::new(Target::Solid(s), &[sig]));
                }
            },
            Do::Resize(k, g) => {
                self.world.grown = Some((k, g));
                let r = match g {
                    Grow::Volume(h) => self.s.resize(k, h),
                    Grow::Radius(x) => self.s.set_radius(k, x),
                };
                if self.done(r, |_| None).is_none() {
                    self.world.grown = None;
                }
                self.world.moved_at = self.s.revision;
            }
            Do::Layer(k, n) => {
                let r = self.s.set_layer(k, n);
                self.done(r, |_| None);
            }
            Do::Link(true) => self.picker = Some(Picker::new(Target::Chain(picked), &[*b"KYWD"])),
            Do::Link(false) => {
                let r = self.s.link(&picked, None);
                self.done(r, |_| Some(t!("Объекты связаны").into()));
            }
            Do::Enable(not) => {
                let (last, rest) = picked.split_last().unwrap();
                let r = self.s.set_enable_parent(rest, *last, not);
                self.done(r, |_| Some(tf!("Включаются вместе с последним: {}", rest.len())));
            }
            Do::Activate => {
                let (last, rest) = picked.split_last().unwrap();
                let r = self.s.add_activate_parent(rest, *last);
                self.done(r, |_| Some(tf!("Активируются вместе с последним: {}", rest.len())));
            }
            Do::JoinRooms => {
                let r = self.s.join_rooms(*picked.last().unwrap());
                self.done(r, |_| Some(t!("Портал связан с комнатами").into()));
            }
            Do::Arrival => {
                let p = self.world.aim();
                let yaw = self.world.cam.map_or(0.0, |c| c.yaw.rem_euclid(std::f32::consts::TAU));
                let r = self.s.set_arrival(*picked.last().unwrap(), &Spot { pos: p, rot: [0.0, 0.0, yaw], scale: 1.0 });
                self.done(r, |_| Some(t!("Место появления изменено; вошедший смотрит туда же, куда камера").into()));
            }
            Do::FarSide => {
                if let Some(f) = picked.last().and_then(|k| self.s.placed(*k)?.door).and_then(|d| self.s.placed(d.0)) {
                    self.open_cell(f.cell, Some(f.key));
                }
            }
            Do::Swap(b) => {
                let r = self.s.swap_base(&picked, b);
                self.done(r, |_| Some(tf!("Заменено: {}", picked.len())));
            }
            Do::Cycle => {
                let w = &mut self.world;
                let (h, g) = (Arc::make_mut(&mut w.hidden), Arc::make_mut(&mut w.ghosts));
                // Решает первый: все выбранные переходят в одно состояние.
                let Some(first) = picked.first() else { return };
                if g.contains(first) {
                    picked.iter().for_each(|k| {
                        g.remove(k);
                        h.insert(*k);
                    });
                    w.picked.clear();
                } else {
                    g.extend(&picked);
                }
            }
            Do::ShowAll => (self.world.hidden, self.world.ghosts) = Default::default(),
        }
    }
    /// Новый объём встаёт перед камерой; размеры потом тянутся мышью.
    pub(super) fn place_volume(&mut self, solid: Solid, base: Key) {
        let Some(to) = self.world.site() else {
            self.say(t!("Сначала откройте ячейку в окне мира"), true);
            return;
        };
        // Меню закрыло собой место под указателем: ставим в середину кадра.
        self.world.last_mouse = None;
        let mut p = self.world.aim();
        p[2] += if solid == Solid::Room { 0.0 } else { solid.volume().half[2] };
        let r = self.s.place_solid(solid, base, to, Spot { pos: p, ..Default::default() });
        if let Some(k) = self.done(r, |_| Some(t!("Объём поставлен. Стрелки ручки «Размер» (2) меняют его стороны").into())) {
            // Комнаты и порталы обычно спрятаны: новый объём должно быть видно.
            let class = self.s.look(base).class;
            self.world.classes |= 1 << class as u32;
            self.world.gizmo = Gizmo::Scale;
            self.pick_new(vec![k]);
        }
    }
    /// Выбрать то, что появится в сцене после правки.
    pub(super) fn pick_new(&mut self, v: Vec<Key>) {
        self.into_layer(&v);
        self.world.picked = v;
        // Сцена с новыми объектами ещё собирается: до неё выбор не сбрасывается.
        if let (Some(s), k) = (&mut self.world.stage, &self.world.picked) {
            let mut n = (**s).clone();
            let new: Vec<fk_core::stage::Thing> = k.iter().filter(|k| s.thing(**k).is_none()).filter_map(|k| self.s.placed(*k)).map(|at| Thing { on: self.s.starts_on(&at), look: at.base.and_then(|b| n.things.iter().find(|t| t.at.base == Some(b))).map_or_else(|| Arc::new(self.s.look(at.base.unwrap_or(0))), |t| t.look.clone()), at }).collect();
            n.things.extend(new);
            *s = Arc::new(n);
        }
    }
    pub(super) fn erase_picked(&mut self) {
        let k = self.world.picked.clone();
        if k.is_empty() {
            return;
        }
        let near = self.s.dependents(&k).len();
        let (r, bury) = (self.s.erase(&k), self.s.rules.bury);
        if self.done(r, |e| {
            let mut t = tf!("Удалено: {}", e.gone);
            if e.off > 0 {
                let how = if bury { t!("отключены и убраны под землю") } else { t!("помечены удалёнными") };
                t += &tf!(". Объекты других плагинов ({}) {how}", e.off);
            }
            Some(if near > 0 { tf!("{t}. На них ссылались записи: {near}") } else { t })
        }).is_some() {
            self.world.picked.clear();
        }
    }
    /// Скопированное, поставленное под указатель мыши: главный объект — в точку, остальные — как были вокруг него.
    fn under_mouse(&self, items: &[(Key, Spot)]) -> Vec<(Key, Spot)> {
        let Some(main) = items.last().map(|i| i.1.pos) else { return vec![] };
        let p = self.world.aim();
        items.iter().map(|(k, s)| (*k, Spot { pos: std::array::from_fn(|i| s.pos[i] - main[i] + p[i]), ..*s })).collect()
    }
    /// Опустить выбранное на то, что под ним.
    fn dropped(&self) -> Vec<(Key, Spot)> {
        let w = &self.world;
        let Some(s) = &w.stage else { return vec![] };
        let others: Vec<(Arc<Shape>, Transform)> = s.things.iter().filter(|t| w.shown(t) && !t.look.class.marker() && t.look.class != Class::Actor && !w.picked.contains(&t.at.key)).map(|t| (w.shape(t), w.at(t))).collect();
        let zero = Transform::default();
        let list: Vec<pick::Body> = others.iter().map(|o| (&*o.0, &o.1)).chain(w.ground.iter().map(|g| (&*g.1, &zero))).collect();
        w.chosen().iter().filter_map(|t| {
            let d = pick::fall((&w.shape(t), &w.at(t)), &list)?;
            let mut s = w.spot(t);
            s.pos[2] -= d;
            Some((t.at.key, s))
        }).collect()
    }
    /// Поставить новые объекты: под указателем или перед камерой.
    pub(super) fn place_new(&mut self, bases: &[Key], at: Option<Pt>) {
        let Some(to) = self.world.site() else {
            self.say(t!("Сначала откройте ячейку в окне мира"), true);
            return;
        };
        if let Some(m) = at {
            self.world.last_mouse = Some(m);
        }
        let mut p = self.world.aim();
        let mut new = vec![];
        for b in bases {
            let low = self.world.low(*b);
            let r = self.s.place(*b, to, Spot { pos: [p[0], p[1], p[2] + low], ..Default::default() });
            match self.done(r, |_| Some(t!("Объект поставлен").into())) {
                Some(k) => new.push(k),
                None => break,
            }
            // Несколько записей встают в ряд.
            p[0] += 96.0;
        }
        if !new.is_empty() {
            self.pick_new(new);
        }
    }
}

/// Видны ли маркеры: достаточно одного рода.
fn markers(classes: u32) -> bool {
    classes >> Class::Marker as u32 & 1 != 0
}
fn set_markers(mut classes: u32, on: bool) -> u32 {
    for c in Class::ALL.into_iter().filter(|c| c.marker() && !matches!(c, Class::Room | Class::Portal)) {
        if on { classes |= 1 << c as u32 } else { classes &= !(1 << c as u32) }
    }
    classes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_survive_and_bad_ones_are_repaired() {
        let mut w = World::default();
        (w.grid_on, w.grid, w.classes) = (true, 32.0, 5);
        let t = ron::to_string(&w.prefs()).unwrap();
        let mut n = World::default();
        n.set_prefs(&ron::from_str(&t).unwrap());
        assert_eq!(n.prefs(), w.prefs());
        // Файл прежней версии, без части полей, и файл с нулевой сеткой.
        assert_eq!(ron::from_str::<Prefs>("(grid:16.0)").unwrap(), Prefs { grid: 16.0, ..Default::default() });
        n.set_prefs(&Prefs { grid: 0.0, angle: f32::NAN, ..Default::default() });
        assert_eq!((n.grid, n.angle), (1.0, 45.0));
        // M прячет все маркеры, но комнаты и порталы сами не показывает.
        let all = set_markers(Prefs::default().classes, true);
        assert_eq!((all, markers(set_markers(all, false)), all >> Class::Room as u32 & 1), (Prefs::default().classes, false, 0));
    }
}
