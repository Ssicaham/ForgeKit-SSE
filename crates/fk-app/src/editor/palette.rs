//! Палитра: любимые базовые объекты со случайным разбросом. Щелчок в окне мира ставит следующий — Object Palette из CK.
use super::*;
use fk_core::place::{angles, matrix, placed_as};
use fk_core::world::Spot;
use serde::{Deserialize, Serialize};

/// Запись палитры и то, как её ставить.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Brush {
    /// EditorID: он не зависит от порядка загрузки.
    pub edid: String,
    /// На сколько утопить в поверхность и разброс этого.
    pub sink: [f32; 2],
    /// Масштаб и его разброс.
    pub scale: [f32; 2],
    /// Разброс поворота по осям, в градусах в обе стороны.
    pub turn: [f32; 3],
    /// Наклонить по поверхности.
    pub slope: bool,
}
impl Default for Brush {
    fn default() -> Brush {
        Brush { edid: String::new(), sink: [0.0; 2], scale: [1.0, 0.0], turn: [0.0, 0.0, 180.0], slope: false }
    }
}
#[derive(Default)]
pub struct Palette {
    pub open: bool,
    /// Щелчок по пустому месту ставит объект.
    pub paint: bool,
    pub list: Vec<Brush>,
    pub on: usize,
    /// Брать случайную запись из всех, а не выбранную.
    pub mix: bool,
    loaded: bool,
    seed: u64,
    saved: String,
}

fn file() -> std::path::PathBuf {
    env::config_dir().join("palette.ron")
}

impl Palette {
    fn load(&mut self) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.saved = std::fs::read_to_string(file()).unwrap_or_default();
            if self.list.is_empty() {
                self.list = ron::from_str(&self.saved).unwrap_or_default();
            }
        }
    }
    fn save(&mut self) {
        let Ok(t) = ron::to_string(&self.list) else { return };
        if self.loaded && t != self.saved && std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(file(), &t)).is_ok() {
            self.saved = t;
        }
    }
    /// Число от −1 до 1; ряд свой у каждого запуска палитры, но не зависит от времени.
    fn dice(&mut self) -> f32 {
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
    /// Что поставить на этот раз.
    pub fn next(&mut self) -> Option<Brush> {
        let n = self.list.len();
        if self.mix && n > 0 {
            self.on = ((self.dice() + 1.0) * 0.5 * n as f32) as usize % n;
        }
        self.list.get(self.on).cloned()
    }
    /// Место объекта: `at` — точка поверхности, `normal` — куда она смотрит.
    pub fn spot(&mut self, b: &Brush, at: [f32; 3], normal: [f32; 3]) -> Spot {
        let turn = b.turn.map(|a| (a * self.dice()).to_radians());
        let mut m = matrix(turn);
        let up = if b.slope && normal[2] > 0.05 { normal } else { [0.0, 0.0, 1.0] };
        if up[2] < 0.9999 {
            // Кратчайший поворот от вертикали к нормали.
            let (x, y, c) = (-up[1], up[0], up[2]);
            let k = 1.0 / (1.0 + c);
            let r = [[1.0 - y * y * k, x * y * k, y], [x * y * k, 1.0 - x * x * k, -x], [-y, x, c]];
            m = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| r[i][k] * m[k][j]).sum()));
        }
        let sink = b.sink[0] + b.sink[1] * self.dice();
        let scale = (b.scale[0] + b.scale[1] * self.dice()).clamp(0.01, 10.0);
        Spot { pos: std::array::from_fn(|i| at[i] - up[i] * sink), rot: angles(m), scale: (scale * 100.0).round() / 100.0 }
    }
}

impl Editor {
    pub(super) fn palette_ui(&mut self, ctx: &egui::Context) {
        if !self.palette.open {
            return;
        }
        self.palette.load();
        let mut open = true;
        let mut add = false;
        let chosen: Vec<Key> = self.selected().into_iter().filter(|k| self.s.sig_of(*k).and_then(placed_as).is_some()).collect();
        let from_world: Vec<Key> = self.world.picked.iter().filter_map(|k| self.s.placed(*k)?.base).collect();
        let p = &mut self.palette;
        egui::Window::new(t!("Палитра")).open(&mut open).default_size([360.0, 380.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let new = if chosen.is_empty() { &from_world } else { &chosen };
                add = ui.add_enabled(!new.is_empty(), egui::Button::new(tf!("+ Добавить ({})", new.len()))).on_hover_text(t!("Записи, выбранные в таблице, или базовые объекты выбранного в окне мира")).clicked();
                ui.checkbox(&mut p.paint, t!("ставить щелчком")).on_hover_text(t!("Щелчок в окне мира ставит объект на поверхность под указателем"));
                ui.checkbox(&mut p.mix, t!("вперемешку")).on_hover_text(t!("Каждый раз случайная запись из списка"));
            });
            let mut gone = None;
            egui::ScrollArea::vertical().max_height(180.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, b) in p.list.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("✕").on_hover_text(t!("Убрать из палитры")).clicked() {
                            gone = Some(i);
                        }
                        if ui.selectable_label(p.on == i, &b.edid).clicked() {
                            p.on = i;
                        }
                    });
                }
            });
            if let Some(i) = gone {
                p.list.remove(i);
                p.on = p.on.min(p.list.len().saturating_sub(1));
            }
            let Some(b) = p.list.get_mut(p.on) else {
                ui.weak(t!("Палитра пуста. Выберите записи в таблице и нажмите «+ Добавить»"));
                return;
            };
            ui.separator();
            egui::Grid::new("brush").num_columns(3).show(ui, |ui| {
                let num = |ui: &mut Ui, v: &mut f32, r: std::ops::RangeInclusive<f32>, s: &str, n: &str| drop(named(ui.add(egui::DragValue::new(v).speed(0.1).range(r).suffix(s).max_decimals(2)), n));
                ui.label(t!("Масштаб"));
                num(ui, &mut b.scale[0], 0.01..=10.0, "", t!("Масштаб в палитре"));
                ui.horizontal(|ui| { ui.label("±"); num(ui, &mut b.scale[1], 0.0..=5.0, "", t!("Разброс масштаба")); });
                ui.end_row();
                ui.label(t!("Утопить"));
                num(ui, &mut b.sink[0], -1000.0..=1000.0, "", t!("Утопить"));
                ui.horizontal(|ui| { ui.label("±"); num(ui, &mut b.sink[1], 0.0..=1000.0, "", t!("Разброс глубины")); });
                ui.end_row();
                ui.label(t!("Поворот ±"));
                ui.horizontal(|ui| for (i, n) in ["X", "Y", "Z"].iter().enumerate() { ui.label(*n); num(ui, &mut b.turn[i], 0.0..=180.0, "°", &tf!("Разброс поворота {n}")); });
                ui.checkbox(&mut b.slope, t!("по склону")).on_hover_text(t!("Наклонять по поверхности"));
                ui.end_row();
            });
        });
        self.palette.open = open;
        self.palette.paint &= open;
        if add {
            for k in if chosen.is_empty() { from_world } else { chosen } {
                if let Some(e) = self.s.row(k).map(|r| r.edid.to_string()).filter(|e| !e.is_empty() && !self.palette.list.iter().any(|b| b.edid == *e)) {
                    self.palette.on = self.palette.list.len();
                    self.palette.list.push(Brush { edid: e, ..Default::default() });
                }
            }
        }
        if ctx.input(|i| i.pointer.any_released()) || add {
            self.palette.save();
        }
    }
    /// Поставить следующий объект палитры на поверхность.
    pub(super) fn paint(&mut self, at: [f32; 3], normal: [f32; 3]) {
        let Some(b) = self.palette.next() else { return };
        let Some(to) = self.world.site() else { return };
        let r = self.s.resolve(&b.edid);
        let Some(base) = self.done(r, |_| None) else { return };
        let mut s = self.palette.spot(&b, at, normal);
        // Начало координат у многих моделей не внизу: на поверхность встаёт низ.
        s.pos[2] += self.world.low(base) * s.scale;
        let r = self.s.place(base, to, s);
        if let Some(k) = self.done(r, |_| Some(tf!("Поставлен {}", b.edid))) {
            self.pick_new(vec![k]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brush_keeps_to_its_limits() {
        let mut p = Palette::default();
        let b = Brush { edid: "Rock".into(), sink: [5.0, 2.0], scale: [1.5, 0.5], turn: [0.0, 0.0, 180.0], slope: false };
        let all: Vec<Spot> = (0..500).map(|_| p.spot(&b, [10.0, 20.0, 30.0], [0.0, 0.0, 1.0])).collect();
        assert!(all.iter().all(|s| (1.0..=2.0).contains(&s.scale) && (23.0..=27.0).contains(&s.pos[2]) && s.pos[0] == 10.0 && s.rot[0].abs() < 1e-5 && s.rot[1].abs() < 1e-5));
        // Разброс настоящий: углы занимают весь круг, а не одну сторону.
        let quarter = |k: usize| all.iter().filter(|s| (s.rot[2] / std::f32::consts::FRAC_PI_2) as usize % 4 == k).count();
        assert!((0..4).all(|k| quarter(k) > 80), "{:?}", (0..4).map(quarter).collect::<Vec<_>>());
        // По склону: верх предмета смотрит туда же, куда поверхность.
        let n = { let v = [0.3f32, -0.5, 0.8]; let l = v.iter().map(|x| x * x).sum::<f32>().sqrt(); v.map(|x| x / l) };
        let b = Brush { slope: true, sink: [4.0, 0.0], ..b };
        for _ in 0..20 {
            let s = p.spot(&b, [0.0; 3], n);
            let m = matrix(s.rot);
            assert!((0..3).all(|i| (m[i][2] - n[i]).abs() < 1e-3 && (s.pos[i] + n[i] * 4.0).abs() < 1e-3), "{s:?}");
        }
        p.list = ["A", "B", "C"].map(|e| Brush { edid: e.into(), ..Default::default() }).to_vec();
        p.mix = true;
        let mut seen: Vec<String> = (0..60).map(|_| p.next().unwrap().edid).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen, ["A", "B", "C"]);
        // Файл, записанный раньше, читается и без новых полей.
        assert_eq!(ron::from_str::<Vec<Brush>>("[(edid:\"X\")]").unwrap()[0].scale, [1.0, 0.0]);
    }
}
