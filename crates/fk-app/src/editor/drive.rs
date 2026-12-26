//! Управление камерой окна мира: современное, как в игровых движках, или как в Creation Kit.
//!
//! Современное: правая кнопка — смотреть вокруг и лететь (WASD, Q и E), Alt+левая — облёт, средняя — сдвиг,
//! колесо — к точке под курсором. Пока камера летит, клавиши принадлежат ей: Ctrl+S не сохраняет, A не включает свет.
use super::world::{Tool, World};
use super::*;
use egui::PointerButton as B;
use fk_core::stage::Area;

type V3 = [f32; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Style {
    #[default]
    Modern,
    Ck,
}
/// Настройки камеры; лежат в `camera.ron`.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Handling {
    pub style: Style,
    /// Клавиши ручек: W, E, R и F к выбранному — или как в CK.
    pub keys: Style,
    pub look: f32,
    pub speed: f32,
    pub smooth: bool,
    pub invert: bool,
    /// Угол обзора по высоте, в градусах.
    pub fov: f32,
    pub hint: bool,
    /// Человек уже выбрал управление или закрыл вопрос.
    pub asked: bool,
}
impl Default for Handling {
    fn default() -> Handling {
        Handling { style: Style::Modern, keys: Style::Modern, look: 1.0, speed: 1.0, smooth: true, invert: false, fov: 57.0, hint: true, asked: false }
    }
}
impl Handling {
    fn file() -> std::path::PathBuf {
        env::config_dir().join("camera.ron")
    }
    pub(super) fn load() -> Handling {
        let mut h: Handling = std::fs::read_to_string(Handling::file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
        // Испорченный файл не должен остановить камеру.
        let fix = |v: &mut f32, lo: f32, hi: f32, or: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        fix(&mut h.look, 0.1, 5.0, 1.0);
        fix(&mut h.speed, 0.1, 10.0, 1.0);
        fix(&mut h.fov, 30.0, 100.0, 57.0);
        h
    }
    pub(super) fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(env::config_dir())?;
        std::fs::write(Handling::file(), ron::to_string(self).unwrap())
    }
    pub fn modern(&self) -> bool {
        self.style == Style::Modern
    }
}

/// Правая кнопка нажата над окном мира.
pub(super) struct Fly {
    /// Камера уже двинулась: до этого нажатие может оказаться простым щелчком.
    on: bool,
    moved: f32,
    speed: V3,
    /// Последний кадр, в котором окно мира было на экране.
    frame: u64,
}
/// Что управление помнит между кадрами.
#[derive(Default)]
pub struct Drive {
    pub(super) fly: Option<Fly>,
    /// Множитель скорости, набранный колесом; степень числа 1,2.
    pub pace: f32,
    /// Правую кнопку только что отпустили после полёта: это не щелчок.
    pub(super) landed: bool,
    /// Точка, вокруг которой идёт облёт.
    around: Option<V3>,
    /// Куда крутят колесо: место курсора, точка и время.
    toward: Option<(egui::Pos2, V3, f64)>,
}
/// Дальше этого смещения мыши нажатие уже не щелчок.
const SLIP: f32 = 6.0;

impl World {
    /// Камера держит клавиатуру.
    pub(super) fn flying(&self) -> bool {
        self.drive.fly.is_some()
    }
    /// Окно мира закрылось или спряталось во время полёта: курсор возвращается.
    pub(super) fn drop_flight(&mut self, ctx: &egui::Context) {
        if self.drive.fly.as_ref().is_some_and(|f| ctx.cumulative_frame_nr() > f.frame + 1 && f.frame > 0) {
            self.drive.fly = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
        }
    }
    /// Щелчок правой кнопкой, а не конец полёта.
    pub(super) fn right_click(&self, r: &egui::Response) -> bool {
        r.secondary_clicked() && !self.drive.landed
    }
    /// Скорость полёта: в комнате — быстрый бег, снаружи тем больше, чем выше камера над землёй.
    fn cruise(&self) -> f32 {
        let Some(c) = &self.cam else { return 0.0 };
        let e = c.eye();
        let base = match self.area {
            Some(Area::Outside(..)) => (900.0 + 1.5 * (e[2] - self.soil_height(e[0], e[1])).max(0.0)).min(20_000.0),
            _ => 450.0,
        };
        base * self.handling.speed * 1.2f32.powf(self.drive.pace)
    }
    /// Мышь современного управления. `true` — занята камерой.
    pub(super) fn steer_modern(&mut self, ui: &Ui, r: &egui::Response, pivot: Option<V3>) -> bool {
        self.drive.landed = false;
        let ctx = ui.ctx().clone();
        let h = r.rect.height();
        let (delta, raw, mods, wheel, dt, now, mouse) = ui.input(|i| {
            let raw = i.events.iter().filter_map(|e| if let egui::Event::MouseMoved(d) = e { Some(*d) } else { None }).fold(egui::Vec2::ZERO, |a, b| a + b);
            (i.pointer.delta(), raw / i.pixels_per_point, i.modifiers, i.smooth_scroll_delta.y, i.stable_dt.min(0.1), i.time, i.pointer.latest_pos())
        });
        let (left, right, pressed) = ui.input(|i| (i.pointer.button_down(B::Primary), i.pointer.button_down(B::Secondary), (i.pointer.button_pressed(B::Primary), i.pointer.button_pressed(B::Secondary))));
        let focused = ui.input(|i| i.focused);
        let to = |p: egui::Pos2| [(p.x - r.rect.left()) / r.rect.width(), (p.y - r.rect.top()) / h];
        let aspect = r.rect.width() / h;
        if self.cam.is_none() { return false }
        // Полёт.
        if r.hovered() && pressed.1 && !mods.alt && self.drive.fly.is_none() {
            self.drive.fly = Some(Fly { on: false, moved: 0.0, speed: [0.0; 3], frame: 0 });
        }
        if let Some(mut f) = self.drive.fly.take() {
            if !right || !focused {
                if f.on {
                    self.drive.landed = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
                    self.settle(aspect);
                }
                return f.on;
            }
            // Пойманный курсор стоит на месте, движение приходит от самой мыши.
            let d = if raw != egui::Vec2::ZERO { raw } else { delta };
            let down = |k: K| ui.input(|i| i.key_down(k)) as u8 as f32;
            let go = [down(K::W) - down(K::S), down(K::D) - down(K::A), down(K::E) - down(K::Q)];
            f.moved += d.length();
            f.frame = ctx.cumulative_frame_nr();
            if !f.on && (f.moved > SLIP || go != [0.0; 3]) {
                f.on = true;
                ctx.memory_mut(|m| m.stop_text_input());
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Locked));
            }
            if f.on {
                self.drive.pace = (self.drive.pace + wheel / 40.0).clamp(-16.0, 16.0);
                let quick = if mods.shift { 4.0 } else { 1.0 } * if mods.command { 0.25 } else { 1.0 };
                let v = self.cruise() * quick;
                let (look, invert, smooth) = (self.handling.look, self.handling.invert, self.handling.smooth);
                let c = self.cam.as_mut().unwrap();
                let eye = c.eye();
                let up = if invert { -1.0 } else { 1.0 };
                // Без перспективы глаза нет: вид поворачивается вокруг своей середины.
                let hub = if c.fov > 0.0 { eye } else { c.target };
                c.turn_about(hub, d.x * 0.0035 * look, d.y * 0.0035 * look * up);
                let (side, top, ahead) = c.axes();
                let ahead = if c.fov > 0.0 { ahead } else { top };
                let mut want: V3 = std::array::from_fn(|i| ahead[i] * go[0] + side[i] * go[1] + if i == 2 { go[2] } else { 0.0 });
                let len = want.iter().map(|x| x * x).sum::<f32>().sqrt();
                if len > 1e-3 { want = want.map(|x| x / len * v) } else { want = [0.0; 3] }
                let k = if smooth { 1.0 - (-dt / 0.07).exp() } else { 1.0 };
                f.speed = std::array::from_fn(|i| f.speed[i] + (want[i] - f.speed[i]) * k);
                c.target = std::array::from_fn(|i| c.target[i] + f.speed[i] * dt);
                ctx.set_cursor_icon(egui::CursorIcon::None);
                // Клавиши и буфер обмена в полёте больше никому не достаются.
                ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_))));
                ctx.request_repaint();
            }
            self.drive.fly = Some(f);
            return true;
        }
        // Облёт вокруг выбранного или точки под курсором.
        if mods.alt && pressed.0 && r.hovered() {
            self.drive.around = pivot.or_else(|| self.under(to(mouse?), aspect, &[], true).map(|u| u.1)).or(self.cam.map(|c| c.target));
        }
        if !left { self.drive.around = None }
        if let Some(p) = self.drive.around {
            let (look, up) = (self.handling.look, if self.handling.invert { -1.0 } else { 1.0 });
            self.cam.as_mut().unwrap().turn_about(p, delta.x * 0.006 * look, delta.y * 0.006 * look * up);
            return true;
        }
        if mods.alt && right && (r.dragged_by(B::Secondary) || r.hovered()) {
            self.cam.as_mut().unwrap().dolly((delta.x - delta.y) * 0.006);
            self.drive.landed = delta != egui::Vec2::ZERO;
            return true;
        }
        let over = r.hovered() || self.held();
        let space = over && ui.input(|i| i.key_down(K::Space)) && !ctx.egui_wants_keyboard_input();
        let pan = r.dragged_by(B::Middle) || space;
        if pan && delta != egui::Vec2::ZERO {
            self.cam.as_mut().unwrap().pan(delta.x / h, delta.y / h);
        }
        if let (true, Some(m)) = (r.hovered() && wheel != 0.0, mouse) {
            let eye = self.cam.unwrap().eye();
            // Точка ищется один раз на прокрутку, пока курсор стоит и до неё ещё далеко.
            let same = self.drive.toward.filter(|t| t.0.distance(m) < 2.0 && now - t.2 < 0.4 && (0..3).map(|i| (t.1[i] - eye[i]).powi(2)).sum::<f32>() > 90.0 * 90.0).map(|t| t.1);
            let p = same.or_else(|| self.under(to(m), aspect, &[], true).map(|u| u.1));
            self.drive.toward = p.map(|p| (m, p, now));
            let c = self.cam.as_mut().unwrap();
            match p { Some(p) => c.dolly_to(p, wheel * 0.004), None => c.dolly(wheel * 0.004) }
        }
        pan
    }
    /// После полёта точка вращения и сдвига — то, на что камера смотрит.
    fn settle(&mut self, aspect: f32) {
        let hit = self.under([0.5, 0.5], aspect, &[], true).map(|u| u.1);
        let Some(c) = self.cam.as_mut().filter(|c| c.fov > 0.0) else { return };
        let (e, f) = (c.eye(), c.forward());
        let far = hit.map_or(c.distance.min(1500.0), |p| (0..3).map(|i| (p[i] - e[i]) * f[i]).sum::<f32>()).clamp(48.0, 6000.0);
        c.distance = far;
        c.target = std::array::from_fn(|i| e[i] + f[i] * far);
    }
    /// Подпись в полёте: скорость и клавиши.
    pub(super) fn flight_note(&self) -> Option<String> {
        self.drive.fly.as_ref().filter(|f| f.on)?;
        let k = 1.2f32.powf(self.drive.pace);
        let k = if k < 10.0 { format!("{k:.1}") } else { format!("{k:.0}") };
        Some(tf!("скорость ×{} · колесо меняет · Shift быстрее · Ctrl медленнее", if fk_lang::lang() == fk_lang::Lang::Russian { k.replace('.', ",") } else { k }))
    }
    /// Подсказка внизу окна.
    pub(super) fn keys_note(&self) -> &'static str {
        match (self.handling.style, self.tool) {
            (Style::Ck, _) => t!("щелчок — выбрать · Shift+мышь — облёт · пробел+мышь — сдвиг камеры · колесо — ближе · F1 — все клавиши"),
            (_, Tool::Land) => t!("правая кнопка + WASD — лететь · Alt+левая — облёт · средняя — сдвиг · Shift+левая — текстура · F1 — все клавиши"),
            _ => t!("щелчок — выбрать · правая кнопка + WASD — лететь · Alt+левая — облёт · средняя — сдвиг · колесо — ближе · F1 — все клавиши"),
        }
    }
}

impl Editor {
    /// Вопрос при первом открытии окна мира.
    pub(super) fn ask_handling(&mut self, ui: &mut Ui) {
        if self.world.handling.asked { return }
        let mut pick = None;
        egui::Frame::group(ui.style()).show(ui, |ui| ui.horizontal_wrapped(|ui| {
            ui.strong(t!("Как управлять камерой?"));
            if ui.button(t!("Современно")).on_hover_text(t!("Зажмите правую кнопку: мышь смотрит вокруг, WASD — полёт. Как в Unreal и Unity")).clicked() { pick = Some(Style::Modern) }
            if ui.button(t!("Как в Creation Kit")).on_hover_text(t!("Shift+мышь — облёт, пробел+мышь — сдвиг. Клавиши и правая кнопка как в CK")).clicked() { pick = Some(Style::Ck) }
            ui.weak(t!("Поменять можно в «Правка → Настройки»."));
        }));
        if let Some(s) = pick {
            let h = &mut self.world.handling;
            (h.style, h.keys, h.asked) = (s, s, true);
            self.keep_handling();
        }
    }
    fn keep_handling(&mut self) {
        if let Err(e) = self.world.handling.save() { self.say(tf!("Настройки действуют, но не записались: {e}"), true) }
    }
    /// Раздел «Камера» в настройках.
    pub(super) fn handling_ui(ui: &mut Ui, h: &mut Handling) {
        ui.strong(t!("Окно мира: камера и клавиши"));
        ui.horizontal(|ui| {
            ui.label(t!("Камера"));
            ui.selectable_value(&mut h.style, Style::Modern, t!("Современная")).on_hover_text(t!("Зажмите правую кнопку: мышь смотрит вокруг, WASD — полёт. Как в Unreal и Unity"));
            ui.selectable_value(&mut h.style, Style::Ck, t!("Как в Creation Kit")).on_hover_text(t!("Shift+мышь — облёт, пробел+мышь — сдвиг. Клавиши и правая кнопка как в CK"));
        });
        ui.horizontal(|ui| {
            ui.label(t!("Клавиши ручек"));
            ui.selectable_value(&mut h.keys, Style::Modern, "W, E, R").on_hover_text(t!("W сдвиг, E поворот, R размер · F к выбранному · End на поверхность"));
            ui.selectable_value(&mut h.keys, Style::Ck, "E, W, 2").on_hover_text(t!("E сдвиг, W поворот, 2 размер · Shift+F к выбранному · F на поверхность"));
        });
        ui.add_enabled_ui(h.style == Style::Modern, |ui| {
            egui::Grid::new("camera").num_columns(2).show(ui, |ui| {
                let row = |ui: &mut Ui, t: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>, log: bool, tail: &str| {
                    ui.label(t);
                    named(ui.add(egui::Slider::new(v, r).logarithmic(log).max_decimals(1).suffix(tail)), t);
                    ui.end_row();
                };
                row(ui, t!("Скорость полёта"), &mut h.speed, 0.1..=10.0, true, "×");
                row(ui, t!("Чувствительность мыши"), &mut h.look, 0.1..=5.0, true, "×");
            });
            ui.checkbox(&mut h.smooth, t!("Плавный разгон и остановка"));
            ui.checkbox(&mut h.invert, t!("Вертикаль наоборот"));
        });
        ui.horizontal(|ui| {
            ui.label(t!("Угол обзора"));
            named(ui.add(egui::Slider::new(&mut h.fov, 30.0..=100.0).max_decimals(0).suffix("°")), t!("Угол обзора"));
        });
        ui.checkbox(&mut h.hint, t!("Подсказка с клавишами внизу окна мира"));
    }
}
