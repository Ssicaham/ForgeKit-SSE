//! Регионы в окне мира: границы областей мышью. Остальное у региона — поля его записи.
use super::tools::{self, Axis};
use super::world::{Pt, Tool, V3};
use super::*;
use fk_core::sky::Region;
use fk_core::stage::Area;
use fk_render::camera::Camera;
use fk_render::strokes::Strokes;

#[derive(Default)]
pub struct RegionMode {
    /// Регионы открытого мира.
    pub all: Vec<Region>,
    stamp: Option<(Key, u64)>,
    pub current: Option<Key>,
    /// Выбранная точка: область и номер.
    pub dot: Option<(usize, usize)>,
    drag: Option<(Pt, [f32; 2])>,
    moved: Option<[f32; 2]>,
    /// Точки новой области, которую сейчас обводят.
    pub fresh: Option<Vec<[f32; 2]>>,
    others: bool,
    pub crops: super::crops::Crops,
}
impl RegionMode {
    fn region(&self) -> Option<&Region> {
        self.all.iter().find(|r| Some(r.key) == self.current)
    }
    /// Границы выбранного региона, какими они станут, если отпустить мышь.
    fn areas(&self) -> Vec<(u32, Vec<[f32; 2]>)> {
        let mut v = self.region().map(|r| r.areas.clone()).unwrap_or_default();
        if let (Some((a, i)), Some(p)) = (self.dot, self.moved) {
            if let Some(q) = v.get_mut(a).and_then(|a| a.1.get_mut(i)) {
                *q = p;
            }
        }
        v
    }
    pub fn overlay(&self, c: &Camera, height: f32, z: &dyn Fn(f32, f32) -> f32, out: &mut Strokes) {
        let at = |p: [f32; 2]| -> V3 { [p[0], p[1], z(p[0], p[1]) + 24.0] };
        // Длинная граница идёт по земле, поэтому делится на отрезки.
        let mut line = |a: [f32; 2], b: [f32; 2], k: [f32; 4]| {
            let n = ((((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() / 512.0).ceil() as usize).clamp(1, 200);
            let p = |i: usize| at(std::array::from_fn(|j| a[j] + (b[j] - a[j]) * i as f32 / n as f32));
            out.top_lines.extend((0..n).map(|i| ([p(i), p(i + 1)], k)));
        };
        if self.others {
            for r in self.all.iter().filter(|r| Some(r.key) != self.current) {
                for (_, v) in &r.areas {
                    (0..v.len()).for_each(|i| line(v[i], v[(i + 1) % v.len()], [r.color[0], r.color[1], r.color[2], 0.5]));
                }
            }
        }
        let areas = self.areas();
        for (_, v) in &areas {
            (0..v.len()).for_each(|i| line(v[i], v[(i + 1) % v.len()], [1.0, 0.9, 0.2, 1.0]));
        }
        if let Some(v) = &self.fresh {
            v.windows(2).for_each(|w| line(w[0], w[1], [0.3, 1.0, 1.0, 1.0]));
        }
        let mut mark = |p: [f32; 2], k: [f32; 4]| {
            let p = at(p);
            let r = tools::per_point(c, p, height) * 4.5;
            let (x, y, _) = c.axes();
            let q = |a: f32, b: f32| -> V3 { std::array::from_fn(|i| p[i] + x[i] * a * r + y[i] * b * r) };
            let q = [q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0)];
            out.top_faces.extend([([q[0], q[1], q[2]], k), ([q[0], q[2], q[3]], k)]);
        };
        for (a, (_, v)) in areas.iter().enumerate() {
            v.iter().enumerate().for_each(|(i, p)| mark(*p, if self.dot == Some((a, i)) { [1.0, 1.0, 1.0, 1.0] } else { [1.0, 0.75, 0.1, 1.0] }));
        }
        self.fresh.iter().flatten().for_each(|p| mark(*p, [0.3, 1.0, 1.0, 1.0]));
        self.crops.draw(out);
    }
}
/// Между какими точками вставить новую: сторона, к которой она ближе.
pub fn nearest_side(v: &[[f32; 2]], p: [f32; 2]) -> usize {
    (0..v.len()).min_by(|a, b| {
        let far = |i: usize| {
            let (s, e) = (v[i], v[(i + 1) % v.len()]);
            let d = [e[0] - s[0], e[1] - s[1]];
            let k = (((p[0] - s[0]) * d[0] + (p[1] - s[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
            (p[0] - s[0] - d[0] * k).powi(2) + (p[1] - s[1] - d[1] * k).powi(2)
        };
        far(*a).total_cmp(&far(*b))
    }).unwrap_or(0)
}

impl Editor {
    fn region_world(&self) -> Option<Key> {
        if let Some(Area::Outside(w, _)) = self.world.area { Some(w) } else { None }
    }
    pub(super) fn region_bar(&mut self, ui: &mut Ui) {
        let Some(world) = self.region_world() else {
            ui.weak(t!("Регионы есть только у миров. Откройте мир в панели «Ячейки»"));
            return;
        };
        let stamp = Some((world, self.s.revision));
        if self.world.region.stamp != stamp {
            let mut v = self.s.regions(world);
            v.sort_by_key(|r| r.name.to_lowercase());
            let r = &mut self.world.region;
            (r.all, r.stamp) = (v, stamp);
            if r.region().is_none() { r.current = None }
            if r.dot.is_some_and(|(a, i)| r.region().and_then(|r| r.areas.get(a)).is_none_or(|a| i >= a.1.len())) { r.dot = None }
        }
        let (mut open, mut finish, mut cut) = (None, false, false);
        let r = &mut self.world.region;
        ui.horizontal_wrapped(|ui| {
            let name = r.region().map_or(t!("выберите регион").to_string(), |r| r.name.clone());
            let c = egui::ComboBox::from_id_salt("region").selected_text(name).width(240.0).height(420.0).show_ui(ui, |ui| {
                for x in &r.all {
                    let on = r.current == Some(x.key);
                    if ui.selectable_label(on, tf!("{}  · областей {}{}", x.name, x.areas.len(), if x.weather.is_some() { t!(" · погода") } else { "" })).clicked() && !on {
                        open = Some(x.key);
                    }
                }
            });
            named(c.response, t!("Регион"));
            if ui.add_enabled(r.current.is_some(), egui::Button::new(t!("Запись"))).on_hover_text(t!("Погода, звуки, предметы и трава региона — в полях записи")).clicked() {
                self.current = r.current;
            }
            if ui.add_enabled(r.current.is_some(), egui::Button::new(t!("Объекты…"))).on_hover_text(t!("Что растёт в регионе: деревья, камни, кусты — и их расстановка")).clicked() { (r.crops.open, r.crops.show) = (true, true) }
            ui.separator();
            match &r.fresh {
                None => if ui.button(t!("Обвести область")).on_hover_text(t!("Правой кнопкой ставьте точки по кругу, затем «Готово»")).clicked() { (r.fresh, r.dot) = (Some(vec![]), None) },
                Some(v) => {
                    ui.weak(tf!("точек: {}; правая кнопка — следующая", v.len()));
                    finish = ui.add_enabled(v.len() >= 3, egui::Button::new(if r.current.is_some() { t!("Готово: добавить к региону") } else { t!("Готово: новый регион…") })).clicked();
                    if ui.button(t!("Отмена")).clicked() { r.fresh = None }
                }
            }
            if ui.add_enabled(r.dot.is_some(), egui::Button::new(t!("Удалить область"))).on_hover_text(t!("Ту, чья точка выбрана")).clicked() { cut = true }
            ui.checkbox(&mut r.others, t!("остальные регионы"));
            if r.fresh.is_none() && r.current.is_some() {
                ui.weak(t!("тяните точки; правая кнопка — новая точка на ближней стороне; Del — удалить"));
            }
        });
        if let Some(k) = open {
            (self.world.region.current, self.world.region.dot) = (Some(k), None);
            let mid = self.world.region.region().and_then(|r| r.areas.first()).map(|a| a.1.iter().fold([0.0; 2], |s, p| [s[0] + p[0] / a.1.len() as f32, s[1] + p[1] / a.1.len() as f32]));
            if let (Some(m), Some(c)) = (mid, &mut self.world.cam) {
                (c.target[0], c.target[1], c.pitch) = (m[0], m[1], 1.2);
                c.distance = c.distance.max(12_000.0);
                self.world.area = Some(Area::Outside(world, fk_core::world::Spot { pos: c.target, ..Default::default() }.grid()));
            }
        }
        if finish {
            match self.world.region.current {
                Some(k) => {
                    let mut v = self.world.region.areas();
                    v.push((1024, self.world.region.fresh.take().unwrap_or_default()));
                    self.region_save(k, &v);
                }
                None => self.ask = Some(Ask::new(AskKind::Region, String::new())),
            }
        }
        if let (true, Some((a, _)), Some(k)) = (cut, self.world.region.dot, self.world.region.current) {
            let mut v = self.world.region.areas();
            v.remove(a);
            self.world.region.dot = None;
            self.region_save(k, &v);
        }
    }
    fn region_save(&mut self, k: Key, v: &[(u32, Vec<[f32; 2]>)]) {
        let r = self.s.set_region_areas(k, v);
        self.done(r, |_| None);
        self.s.seal();
        self.world.region.moved = None;
    }
    pub(super) fn new_region(&mut self, name: &str) -> anyhow::Result<Option<Key>> {
        let w = self.region_world().ok_or_else(|| anyhow::anyhow!(t!("мир не открыт")))?;
        let k = self.s.create_region(w, name, self.world.region.fresh.clone().unwrap_or_default())?;
        (self.world.region.fresh, self.world.region.current) = (None, Some(k));
        Ok(Some(k))
    }
    pub(super) fn region_mouse(&mut self, ui: &mut Ui, r: &egui::Response, mouse: Option<Pt>, aspect: f32) {
        use egui::PointerButton as B;
        let Some(m) = mouse else { return };
        let w = &mut self.world;
        let steer = w.steer(ui, r, None);
        let Some(c) = w.cam else { return };
        let h = r.rect.height();
        let ground = |w: &super::world::World, m: Pt| w.soil_under(m, aspect).or_else(|| tools::on_plane(&c, aspect, m, c.target, [0.0, 0.0, 1.0])).map(|p| [p[0], p[1]]);
        let hit = |w: &super::world::World, m: Pt| {
            let mut best: Option<(f32, (usize, usize))> = None;
            for (a, (_, v)) in w.region.areas().iter().enumerate() {
                for (i, p) in v.iter().enumerate() {
                    let Some((q, _)) = c.project([p[0], p[1], w.soil_height(p[0], p[1]) + 24.0], aspect) else { continue };
                    let d = (((q[0] - m[0]) * aspect).powi(2) + (q[1] - m[1]).powi(2)).sqrt();
                    if d < 11.0 / h && best.is_none_or(|b| d < b.0) { best = Some((d, (a, i))) }
                }
            }
            best.map(|b| b.1)
        };
        let press = ui.input(|i| i.pointer.press_origin()).map(|p| [(p.x - r.rect.left()) / r.rect.width(), (p.y - r.rect.top()) / r.rect.height()]);
        if let (true, false, Some(from)) = (r.drag_started_by(B::Primary), steer, press) {
            if let Some(d) = hit(w, from) {
                w.region.dot = Some(d);
                w.region.drag = w.region.areas().get(d.0).and_then(|a| a.1.get(d.1)).map(|p| (from, *p));
            }
        }
        if let Some((from, was)) = w.region.drag {
            let p = [was[0], was[1], w.soil_height(was[0], was[1])];
            let by = tools::drag(&c, aspect, from, m, p, Axis::Plane(2), &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
            let mut to = [was[0] + by[0], was[1] + by[1]];
            if w.grid_on { to = to.map(|x| (x / w.grid).round() * w.grid) }
            w.region.moved = Some(to);
            if !r.dragged() {
                w.region.drag = None;
                if ui.input(|i| i.key_pressed(K::Escape)) || to == was {
                    w.region.moved = None;
                } else if let Some(k) = w.region.current {
                    let v = w.region.areas();
                    self.region_save(k, &v);
                }
            }
            return;
        }
        if r.clicked() {
            let d = hit(w, m);
            w.region.dot = d;
        } else if w.right_click(r) {
            let Some(p) = ground(w, m) else { return };
            if let Some(v) = &mut w.region.fresh {
                v.push(p);
                return;
            }
            let Some(k) = w.region.current else { return };
            let mut v = w.region.areas();
            // Область — та, чья сторона ближе.
            let side = |a: &[[f32; 2]]| { let i = nearest_side(a, p); let (s, e) = (a[i], a[(i + 1) % a.len()]); let mid = [(s[0] + e[0]) / 2.0, (s[1] + e[1]) / 2.0]; (i, (p[0] - mid[0]).powi(2) + (p[1] - mid[1]).powi(2)) };
            let Some((a, (i, _))) = v.iter().enumerate().filter(|a| !a.1 .1.is_empty()).map(|(n, a)| (n, side(&a.1))).min_by(|x, y| x.1 .1.total_cmp(&y.1 .1)) else { return };
            v[a].1.insert(i + 1, p);
            w.region.dot = Some((a, i + 1));
            self.region_save(k, &v);
        }
    }
    pub(super) fn region_keys(&mut self, ui: &mut Ui) {
        let hit = |m: Modifiers, k: K| ui.input_mut(|i| i.consume_key(m, k));
        let keys = self.bound();
        let ctx = ui.ctx().clone();
        if hit(Modifiers::NONE, K::Escape) {
            if self.world.region.fresh.take().is_none() { self.world.tool = Tool::Objects }
            return;
        }
        if keys.hit(&ctx, Cmd::RegionDelete) {
            if let (Some((a, i)), Some(k)) = (self.world.region.dot.take(), self.world.region.current) {
                let mut v = self.world.region.areas();
                v[a].1.remove(i);
                self.region_save(k, &v);
            }
        }
        if let (true, Some(c)) = (keys.hit(&ctx, Cmd::Top), &mut self.world.cam) { (c.yaw, c.pitch) = (0.0, 1.55) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_new_point_goes_to_the_nearest_side() {
        let v = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!([[5.0, -1.0], [12.0, 5.0], [5.0, 9.0], [1.0, 5.0]].map(|p| nearest_side(&v, p)), [0, 1, 2, 3]);
    }
}
