//! Земля в окне мира: высоты, текстуры и цвет кистью. Клавиша H, как в CK.
use super::tools::{self, Axis};
use super::world::{Pt, Tool, V3};
use super::*;
use crate::worldview::Fresh;
use fk_core::ground::{Brush, Dot, Ground};
use fk_core::stage::Area;
use fk_core::world::{Spot, CELL};
use fk_render::camera::Camera;
use fk_render::strokes::Strokes;

/// Что делает левая кнопка. Правая всегда красит выбранной текстурой.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Job {
    #[default]
    Height,
    Level,
    Soften,
    Rough,
    Paint,
    Tint,
    Hide,
    Flow,
}
impl Job {
    const ALL: [(Job, &'static str, &'static str); 8] = [
        (Job::Height, "Высота", "Нажмите и тяните вверх или вниз"),
        (Job::Level, "Выровнять", "Подвести к высоте точки, с которой начали"),
        (Job::Soften, "Сгладить", "Убрать изломы"),
        (Job::Rough, "Неровности", "Добавить мелкий рельеф; с Ctrl — в обратную сторону"),
        (Job::Paint, "Текстура", "Красить выбранной текстурой. Правая кнопка делает это в любом режиме"),
        (Job::Tint, "Цвет", "Красить вершины: цвет умножается на текстуру"),
        (Job::Hide, "Четверти", "Спрятать или показать четверть ячейки: на её месте обычно стоит модель"),
        (Job::Flow, "Течение", "Тяните по воде в ту сторону, куда она должна течь"),
    ];
}
struct Stroke {
    ground: Ground,
    job: Job,
    from: Pt,
    /// Где мазок начался.
    at: V3,
    /// Высоты под кистью до начала: от них считается подъём.
    base: Vec<(Dot, f32, f32)>,
    /// Сколько секунд прошло с последнего касания.
    wait: f32,
    touched: bool,
}

pub struct LandMode {
    pub job: Job,
    /// Радиус в единицах мира.
    pub radius: f32,
    pub falloff: f32,
    pub power: f32,
    /// До какой доли доводит текстуру мазок.
    pub most: f32,
    pub texture: Option<Key>,
    pub color: [u8; 3],
    stroke: Option<Stroke>,
    /// Земля, какой она стала под кистью; в плагин она уходит, когда кнопку отпустят.
    pub fresh: Option<Fresh>,
    saved_at: Option<u64>,
    textures: Option<(u64, Vec<(Key, String)>)>,
    filter: String,
    under: Option<V3>,
}
impl Default for LandMode {
    fn default() -> LandMode {
        LandMode { job: Job::Height, radius: 640.0, falloff: 0.7, power: 0.5, most: 1.0, texture: None, color: [255; 3], stroke: None, fresh: None, saved_at: None, textures: None, filter: String::new(), under: None }
    }
}
/// Кисть касается земли не чаще: иначе скорость зависела бы от видеокарты.
const TICK: f32 = 0.05;

impl LandMode {
    fn brush(&self, p: V3) -> Brush {
        Brush { at: [p[0], p[1]], radius: self.radius, falloff: self.falloff }
    }
    pub fn busy(&self) -> bool {
        self.stroke.is_some()
    }
    /// Сцена догнала правку: показывать отдельную землю больше не нужно.
    pub fn settled(&mut self, revision: u64) {
        if self.stroke.is_none() && self.saved_at.is_some_and(|s| revision >= s) {
            (self.fresh, self.saved_at) = (None, None);
        }
    }
    /// Круг кисти на земле.
    pub fn overlay(&self, height: &dyn Fn(f32, f32) -> f32, center: Option<(i32, i32)>, out: &mut Strokes) {
        const N: usize = 64;
        if self.job == Job::Hide {
            if let Some((x, y)) = center {
                for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let o = [(x as f32 + i as f32 * 0.5) * CELL, (y as f32 + j as f32 * 0.5) * CELL];
                    let q = [[0.0, 0.0], [2048.0, 0.0], [2048.0, 2048.0], [0.0, 2048.0]].map(|d: [f32; 2]| { let p = [o[0] + d[0], o[1] + d[1]]; [p[0], p[1], height(p[0], p[1]) + 8.0] });
                    out.top_lines.extend((0..4).map(|k| ([q[k], q[(k + 1) % 4]], [1.0, 0.85, 0.2, 1.0])));
                }
            }
            return;
        }
        let Some(p) = self.stroke.as_ref().filter(|s| s.job == Job::Height).map(|s| s.at).or(self.under) else { return };
        for (r, c) in [(self.radius, [1.0, 0.95, 0.3, 1.0]), (self.radius * (1.0 - self.falloff), [1.0, 0.95, 0.3, 0.45])] {
            if r < 8.0 {
                continue;
            }
            let at = |i: usize| { let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos(); let (x, y) = (p[0] + c * r, p[1] + s * r); [x, y, height(x, y) + 6.0] };
            out.top_lines.extend((0..N).map(|i| ([at(i), at(i + 1)], c)));
        }
    }
}

impl Editor {
    /// Правится ли сейчас течение: тогда Ctrl+Z отменяет мазки.
    pub(super) fn flowing(&self) -> bool {
        self.world.tool == Tool::Land && self.world.soil.job == Job::Flow
    }
    fn land_world(&self) -> Option<(Key, (i32, i32))> {
        match self.world.area? {
            Area::Outside(w, g) => Some((w, g)),
            _ => None,
        }
    }
    pub(super) fn land_bar(&mut self, ui: &mut Ui) {
        let Some((world, g)) = self.land_world() else {
            ui.weak(t!("Земля есть только у внешних ячеек. Откройте мир в панели «Ячейки»"));
            return;
        };
        let rev = self.s.revision;
        if self.world.soil.textures.as_ref().is_none_or(|t| t.0 != rev) {
            let mut v: Vec<(Key, String)> = self.s.rows.iter().filter(|r| r.alive && r.sig == *b"LTEX").map(|r| (r.key, r.edid.to_string())).collect();
            v.sort_by_key(|x| x.1.to_lowercase());
            self.world.soil.textures = Some((rev, v));
        }
        let has = self.world.stage.as_ref().is_some_and(|s| s.land.iter().any(|l| l.grid == g));
        let mut make = false;
        let allowed = if self.world.soil.job == Job::Flow { self.flow_poll(); self.flow_allowed() } else { None };
        let l = &mut self.world.soil;
        ui.horizontal_wrapped(|ui| {
            for (j, t, h) in Job::ALL.map(|x| (x.0, fk_lang::tr(x.1), fk_lang::tr(x.2))) {
                if ui.selectable_label(l.job == j, t).on_hover_text(h).clicked() {
                    l.job = j;
                }
            }
            ui.separator();
            if l.job != Job::Hide {
                ui.label(t!("радиус"));
                named(ui.add(egui::DragValue::new(&mut l.radius).range(64.0..=8192.0).speed(8.0)), t!("Радиус кисти")).on_hover_text(t!("В единицах мира: между точками земли 128. Клавиши [ и ]"));
                ui.label(t!("спад"));
                let mut f = l.falloff * 100.0;
                named(ui.add(egui::DragValue::new(&mut f).range(0.0..=100.0).suffix(" %")), t!("Спад к краю")).on_hover_text(t!("0 — резкий край, 100 — от самой середины"));
                l.falloff = f / 100.0;
                if l.job != Job::Height {
                    ui.label(t!("сила"));
                    let mut p = l.power * 100.0;
                    named(ui.add(egui::DragValue::new(&mut p).range(1.0..=100.0).suffix(" %")), t!("Сила мазка"));
                    l.power = p / 100.0;
                }
            }
            ui.separator();
            if l.job == Job::Flow {
                let f = &mut self.world.flow;
                for (v, n, h) in [(&mut f.speed, t!("Скорость течения"), t!("0 — вода стоит")), (&mut f.ripple, t!("Размер ряби"), t!("Больше — крупнее"))] {
                    ui.label(n);
                    let mut p = *v * 100.0;
                    named(ui.add(egui::DragValue::new(&mut p).range(0.0..=100.0).suffix(" %")), n).on_hover_text(h);
                    *v = p / 100.0;
                }
                if f.busy() { ui.spinner(); }
                if f.unsaved() > 0 { ui.colored_label(ACCENT, tf!("не записано ячеек: {}", f.unsaved())).on_hover_text(t!("Картинки течения запишутся вместе с плагином (Ctrl+S) в Data\\Textures\\Water")); }
                if allowed == Some(false) { ui.colored_label(ERR, t!("Вид воды здесь не разрешает течение")).on_hover_text(t!("Включите у записи воды (WATR) флаг Enable Flowmap")); }
                return;
            }
            let all = &l.textures.as_ref().unwrap().1;
            let name = |k: Option<Key>| k.map_or(t!("земля по умолчанию").to_string(), |k| all.iter().find(|t| t.0 == k).map_or("?".into(), |t| t.1.clone()));
            let mut pick = l.texture;
            ui.menu_button(tf!("Текстура: {}", name(l.texture)), |ui| {
                named(ui.add(egui::TextEdit::singleline(&mut l.filter).hint_text(t!("Найти текстуру"))), t!("Поиск текстуры земли"));
                let f = l.filter.to_lowercase();
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    if ui.selectable_label(pick.is_none(), t!("земля по умолчанию")).clicked() {
                        pick = None;
                        ui.close();
                    }
                    for (k, n) in all.iter().filter(|t| t.1.to_lowercase().contains(&f)) {
                        if ui.selectable_label(pick == Some(*k), n).clicked() {
                            pick = Some(*k);
                            ui.close();
                        }
                    }
                });
            }).response.on_hover_text(t!("Красит правая кнопка мыши, в современном управлении — Shift+левая. I — взять текстуру под указателем"));
            l.texture = pick;
            ui.label(t!("до"));
            let mut m = l.most * 100.0;
            named(ui.add(egui::DragValue::new(&mut m).range(1.0..=100.0).suffix(" %")), t!("Предел доли текстуры")).on_hover_text(t!("Плотнее этого мазок не красит"));
            l.most = m / 100.0;
            if l.job == Job::Tint {
                ui.color_edit_button_srgb(&mut l.color).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Цвет вершин")));
            }
            if !has {
                ui.separator();
                make = ui.button(t!("Создать землю")).on_hover_text(tf!("Ровная земля в ячейке {}, {}", g.0, g.1)).clicked();
            }
        });
        if make {
            let r = self.s.create_land(world, g);
            self.done(r, |_| None);
        }
    }

    pub(super) fn land_mouse(&mut self, ui: &mut Ui, r: &egui::Response, mouse: Option<Pt>, aspect: f32) {
        use egui::PointerButton as B;
        let (Some(m), Some((world, _))) = (mouse, self.land_world()) else { return };
        let w = &mut self.world;
        let steer = w.steer(ui, r, None);
        let Some(c) = w.cam else { return };
        let under = w.soil_under(m, aspect);
        w.soil.under = under.filter(|_| r.hovered());
        if w.soil.job == Job::Flow {
            let at = w.water_under(m, aspect);
            w.soil.under = at.filter(|_| r.hovered());
            let on = !steer && r.dragged_by(B::Primary) && at.is_some();
            return self.flow_drag(at.filter(|_| on));
        }
        let (dt, mods) = ui.input(|i| (i.stable_dt.min(0.1), i.modifiers));
        let down = |b| ui.input(|i| i.pointer.button_down(b));
        let modern = w.handling.modern();
        // В современном управлении правая кнопка у камеры, поэтому текстуру кладёт Shift+левая.
        let start = if steer { None } else if r.drag_started_by(B::Primary) || r.clicked() { Some(if modern && mods.shift { Job::Paint } else { w.soil.job }) } else if !modern && (r.drag_started_by(B::Secondary) || r.secondary_clicked()) { Some(Job::Paint) } else { None };
        // Мазок начинается там, где нажали кнопку: пока egui решал, что это протягивание, мышь уже ушла.
        let press = ui.input(|i| i.pointer.press_origin()).map_or(m, |p| [(p.x - r.rect.left()) / r.rect.width(), (p.y - r.rect.top()) / r.rect.height()]);
        let first = start.and_then(|_| w.soil_under(press, aspect));
        if let (Some(job), None, Some(p)) = (start, &w.soil.stroke, first) {
            if job == Job::Hide {
                let g = Spot { pos: p, ..Default::default() }.grid();
                let q = ((p[1].rem_euclid(CELL) >= CELL / 2.0) as usize) * 2 + (p[0].rem_euclid(CELL) >= CELL / 2.0) as usize;
                if let Some(cell) = self.s.grid_cell(world, g) {
                    let on = self.s.hidden_quads(cell) >> q & 1 == 0;
                    let r = self.s.hide_quad(cell, q, on);
                    self.done(r, |_| None);
                }
                return;
            }
            // Правятся все открытые ячейки: кисть переходит из одной в другую.
            let grids: Vec<(i32, i32)> = w.stage.iter().flat_map(|s| s.land.iter().map(|l| l.grid)).collect();
            let ground = self.s.open_ground(world, &grids);
            let base = w.soil.brush(p).dots().into_iter().filter_map(|(d, k)| Some((d, ground.height(d)?, k))).collect();
            w.soil.stroke = Some(Stroke { ground, job, from: press, at: p, base, wait: TICK, touched: false });
        }
        let Some(mut s) = self.world.soil.stroke.take() else { return };
        let l = &self.world.soil;
        s.wait += dt;
        let mut go = false;
        match s.job {
            Job::Height => {
                let world = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                let by = tools::drag(&c, aspect, s.from, m, s.at, Axis::Z, &world)[2];
                if s.wait >= TICK / 2.0 {
                    let new: Vec<(Dot, f32)> = s.base.iter().map(|(d, h, k)| (*d, h + by * k)).collect();
                    s.ground.set_heights(&new);
                    go = true;
                }
            }
            _ if s.wait < TICK => {}
            job => if let Some(p) = under {
                let b = l.brush(p);
                match job {
                    Job::Level => s.ground.level(&b, s.at[2], l.power),
                    Job::Soften => s.ground.soften(&b, l.power),
                    Job::Rough => s.ground.roughen(&b, l.power * if mods.command { -32.0 } else { 32.0 }),
                    Job::Paint => s.ground.paint(&b, l.texture, l.most, l.power * 0.5),
                    Job::Tint => s.ground.tint(&b, l.color, l.power * 0.5),
                    Job::Height | Job::Hide | Job::Flow => {}
                }
                go = true;
            }
        }
        if go {
            s.wait = 0.0;
            s.touched |= s.ground.changed();
            let v = s.ground.lands(&self.s);
            self.world.soil.fresh = Some(Fresh(Arc::new(v)));
        }
        let cancel = ui.input(|i| i.key_pressed(K::Escape));
        if cancel {
            self.world.soil.fresh = None;
        } else if down(B::Primary) || down(B::Secondary) {
            ui.ctx().request_repaint();
            self.world.soil.stroke = Some(s);
        } else if s.touched {
            let what = Job::ALL.iter().find(|j| j.0 == s.job).map_or(t!("правка"), |j| fk_lang::tr(j.1)).to_lowercase();
            let full = s.ground.full;
            let r = self.s.save_ground(&s.ground, &what);
            let ok = self.done(r, |_| (full > 0).then(|| tf!("В четвертях ({full}) уже шесть текстур, больше шейдер игры не смешивает: там новая не легла"))).is_some();
            self.s.seal();
            self.world.soil.saved_at = Some(self.s.revision);
            if !ok {
                self.world.soil.fresh = None;
            }
        }
    }
    pub(super) fn land_keys(&mut self, ui: &mut Ui) {
        let keys = self.bound();
        let ctx = ui.ctx().clone();
        let hit = |c: Cmd| keys.hit(&ctx, c);
        if hit(Cmd::Land) { self.world.tool = Tool::Objects; return }
        if hit(Cmd::Nav) { self.world.tool = Tool::Nav; return }
        let l = &mut self.world.soil;
        if hit(Cmd::BrushLess) { l.radius = (l.radius / 1.25).max(64.0) }
        if hit(Cmd::BrushMore) { l.radius = (l.radius * 1.25).min(8192.0) }
        if hit(Cmd::BrushPick) {
            if let (Some(p), Some((w, _))) = (self.world.soil.under, self.land_world()) {
                let g = Spot { pos: p, ..Default::default() }.grid();
                if let Some(t) = self.s.open_ground(w, &[g]).texture_at([p[0], p[1]]) {
                    self.world.soil.texture = t;
                }
            }
        }
        if hit(Cmd::Borders) { self.world.borders ^= true }
        if hit(Cmd::Light) { self.world.lit ^= true }
        if hit(Cmd::Wire) { self.world.wire ^= true }
        let turn = |c: &mut Camera| (c.yaw, c.pitch) = (0.0, 1.55);
        if let (true, Some(c)) = (hit(Cmd::Top), &mut self.world.cam) { turn(c) }
    }
}
