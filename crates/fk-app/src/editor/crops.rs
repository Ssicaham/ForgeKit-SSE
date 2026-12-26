//! Окно «Объекты региона»: список того, что в нём растёт, предпросмотр и расстановка.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::stage::Area;
use fk_core::strew::{flag, Crop, Plan, Seed};
use fk_render::strokes::Strokes;
use std::collections::BTreeMap;

/// Что поставила программа: регион → базовый объект и место. По ним повторная расстановка узнаёт свои объекты и не
/// трогает те, что поставлены или сдвинуты вручную.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Traces(BTreeMap<String, Vec<(String, [f32; 3])>>);

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Reach {
    /// Квадрат ячеек вокруг открытой.
    #[default]
    Open,
    Middle,
    Whole,
}
#[derive(Default)]
pub struct Crops {
    pub open: bool,
    plan: Option<Plan>,
    stamp: Option<(Key, u64)>,
    pub cur: usize,
    pub grain: u32,
    pub reach: Reach,
    /// Убирать ли прежние объекты, поставленные отсюда же.
    pub keep_old: bool,
    pub show: bool,
    pub seeds: Option<Vec<Seed>>,
    /// Для чего посчитан предпросмотр.
    made: Option<(Key, u64, u32, Reach, Area)>,
    job: Option<(Key, u64, u32, Reach, Area, Job<anyhow::Result<Vec<Seed>>>)>,
}
const COLORS: [[f32; 4]; 6] = [[0.35, 1.0, 0.45, 1.0], [1.0, 0.6, 0.2, 1.0], [0.4, 0.75, 1.0, 1.0], [1.0, 0.4, 0.8, 1.0], [1.0, 1.0, 0.35, 1.0], [0.7, 0.6, 1.0, 1.0]];

impl Crops {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn draw(&self, out: &mut Strokes) {
        if !self.open || !self.show {
            return;
        }
        for s in self.seeds.iter().flatten().take(20_000) {
            let (p, c) = (s.spot.pos, COLORS[s.crop % COLORS.len()]);
            let high = 90.0 * s.spot.scale;
            out.top_lines.push(([p, [p[0], p[1], p[2] + high]], c));
            let m = fk_core::place::matrix(s.spot.rot);
            out.top_lines.push(([p, std::array::from_fn(|i| p[i] + m[i][0] * high * 0.6)], c));
        }
    }
}
/// Убрать строку вместе с детьми и поправить номера родителей.
fn remove(v: &mut Vec<Crop>, i: usize) {
    let mut gone = vec![false; v.len()];
    gone[i] = true;
    for _ in 0..v.len() {
        for j in 0..v.len() { if v[j].parent.is_some_and(|p| gone[p]) { gone[j] = true } }
    }
    let at: Vec<Option<usize>> = { let mut n = 0; gone.iter().map(|g| (!g).then(|| { n += 1; n - 1 })).collect() };
    let mut k = 0;
    v.retain(|_| { k += 1; !gone[k - 1] });
    v.iter_mut().for_each(|c| c.parent = c.parent.and_then(|p| at[p]));
}
/// Порядок показа: дети сразу под родителем. Возвращает номер строки и вложенность.
fn tree(v: &[Crop]) -> Vec<(usize, usize)> {
    fn walk(v: &[Crop], up: Option<usize>, deep: usize, out: &mut Vec<(usize, usize)>) {
        for i in (0..v.len()).filter(|i| v[*i].parent == up) {
            if deep < 16 && !out.iter().any(|x| x.0 == i) {
                out.push((i, deep));
                walk(v, Some(i), deep + 1, out);
            }
        }
    }
    let mut out = vec![];
    walk(v, None, 0, &mut out);
    // Строка, чей родитель ссылается сам на себя, тоже должна быть видна.
    (0..v.len()).for_each(|i| if !out.iter().any(|x| x.0 == i) { out.push((i, 0)) });
    out
}

impl Editor {
    fn traces_file(&self) -> std::path::PathBuf {
        env::config_dir().join("regions").join(format!("{}.ron", self.s.active_name()))
    }
    fn traces(&self) -> Traces {
        std::fs::read_to_string(self.traces_file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default()
    }
    /// Ячейки, которых касаются области региона.
    pub(super) fn region_cells(&self, region: Key) -> Vec<(i32, i32)> {
        self.s.region(region).map(|r| r.cells()).unwrap_or_default()
    }
    fn crop_cells(&self, region: Key, reach: Reach) -> Vec<(i32, i32)> {
        let Some(Area::Outside(w, (x, y))) = self.world.area else { return vec![] };
        match reach {
            Reach::Middle => vec![(x, y)],
            Reach::Open => { let r = self.world.reach(); (y - r..=y + r).flat_map(|j| (x - r..=x + r).map(move |i| (i, j))).collect() }
            Reach::Whole => {
                let Some(r) = self.s.region(region) else { return vec![] };
                let g = |v: f32| (v / fk_core::world::CELL).floor() as i32;
                let all: std::collections::BTreeSet<(i32, i32)> = r.areas.iter().filter(|a| !a.1.is_empty()).flat_map(|(_, v)| {
                    let end = |k: usize, f: fn(f32, f32) -> f32| g(v.iter().map(|p| p[k]).reduce(f).unwrap());
                    let (x0, x1, y0, y1) = (end(0, f32::min), end(0, f32::max), end(1, f32::min), end(1, f32::max));
                    (y0..=y1).flat_map(move |j| (x0..=x1).map(move |i| (i, j)))
                }).collect();
                all.into_iter().filter(|g| self.s.grid_cell(w, *g).is_some()).collect()
            }
        }
    }
    /// Прежние объекты этого региона в этих ячейках: свои, поставленные программой и с тех пор не тронутые.
    fn crop_old(&self, region: Key, cells: &[(i32, i32)]) -> Vec<Key> {
        let Some(Area::Outside(w, _)) = self.world.area else { return vec![] };
        let name = self.s.row(region).map(|r| r.edid.to_string()).unwrap_or_default();
        let Some(mine) = self.traces().0.remove(&name) else { return vec![] };
        let near = |p: [f32; 3]| p.map(|x| (x * 4.0).round() as i64);
        let mine: std::collections::HashSet<(String, [i64; 3])> = mine.into_iter().map(|(b, p)| (b, near(p))).collect();
        cells.iter().filter_map(|g| self.s.grid_cell(w, *g)).flat_map(|c| self.s.placed_in(c)).filter(|p| key_plugin(p.key) == self.s.active.idx && !p.persistent()).filter(|p| p.base.is_some_and(|b| mine.contains(&(self.s.row(b).map(|r| r.edid.to_string()).unwrap_or_default(), near(p.spot.pos))))).map(|p| p.key).collect()
    }
    pub fn crops_open(&mut self) {
        self.world.region.crops.open = true;
        self.world.region.crops.show = true;
    }
    pub fn region_add(&mut self, region: Key, parent: Option<usize>, bases: &[Key]) -> anyhow::Result<()> {
        let mut p = self.s.plan(region).unwrap_or(Plan { priority: 50, ..Default::default() });
        for b in bases {
            let sig = self.s.sig_of(*b).unwrap_or_default();
            anyhow::ensure!(Session::grows(sig), tf!("{}: в регионе растут только деревья, растения, статика и текстуры земли", self.s.describe(*b)));
            let mut c = Crop::new(*b, parent.filter(|i| *i < p.crops.len()));
            if sig == *b"TREE" { c.flags |= flag::TREE }
            p.crops.push(c);
        }
        self.world.region.crops.cur = p.crops.len() - 1;
        self.s.seal();
        self.s.set_plan(region, &p)
    }
    /// Посчитать предпросмотр, если что-то изменилось.
    fn crops_tick(&mut self, region: Key) {
        let Some(area) = self.world.area else { return };
        let c = &mut self.world.region.crops;
        if let Some((k, rev, grain, reach, a, job)) = c.job.take() {
            match job.poll() {
                Poll::Wait => c.job = Some((k, rev, grain, reach, a, job)),
                Poll::Dead => self.say(t!("Расчёт расстановки прервался, подробности в crash.log"), true),
                Poll::Ready(r) => {
                    c.made = Some((k, rev, grain, reach, a));
                    match r { Ok(v) => c.seeds = Some(v), Err(e) => { c.seeds = None; self.say(format!("{e:#}"), true) } }
                }
            }
        }
        let c = &self.world.region.crops;
        let want = (region, self.s.revision, c.grain, c.reach, area);
        if c.job.is_some() || c.made == Some(want) || self.s.plan(region).is_none_or(|p| p.crops.is_empty()) {
            return;
        }
        let cells = self.crop_cells(region, c.reach);
        let (snap, grain) = (self.s.snapshot(), c.grain);
        let job = Job::spawn(&self.work.ctx, move || snap.seeds(region, &cells, grain));
        self.world.region.crops.job = Some((want.0, want.1, want.2, want.3, want.4, job));
    }
    pub fn crops_plant(&mut self) -> anyhow::Result<()> {
        use anyhow::{ensure, Context};
        let region = self.world.region.current.context(t!("регион не выбран"))?;
        let c = &self.world.region.crops;
        ensure!(c.made.is_some_and(|m| m.0 == region && m.1 == self.s.revision && m.2 == c.grain && m.3 == c.reach) && c.job.is_none(), t!("расстановка ещё считается"));
        let seeds = c.seeds.clone().unwrap_or_default();
        ensure!(!seeds.is_empty(), t!("расставлять нечего: проверьте склон, высоту и плотность"));
        let cells = self.crop_cells(region, c.reach);
        let gone = if c.keep_old { vec![] } else { self.crop_old(region, &cells) };
        let plan = self.s.plan(region).unwrap_or_default();
        let name = self.s.row(region).map(|r| r.edid.to_string()).unwrap_or_default();
        let base = |c: usize| plan.crops.get(c).and_then(|c| self.s.row(c.base?)).map(|r| r.edid.to_string());
        let new: Vec<(String, [f32; 3])> = seeds.iter().filter_map(|s| Some((base(s.crop)?, s.spot.pos))).collect();
        let mut t = self.traces();
        let v = t.0.entry(name).or_default();
        v.extend(new);
        // Дольше этого помнить незачем: лишние записи только замедляли бы поиск.
        let extra = v.len().saturating_sub(400_000);
        v.drain(..extra);
        let f = self.traces_file();
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, ron::to_string(&t)?)?;
        let n = seeds.len();
        self.run(t!("Расстановка объектов региона"), n, move |s| Ok((s.plant(region, &seeds, &gone)?.len(), gone.len())), |e, r| {
            e.done(r, |(n, g)| Some(if *g > 0 { tf!("Расставлено объектов: {n}. Прежних убрано: {g}") } else { tf!("Расставлено объектов: {n}") }));
            e.s.seal();
        });
        Ok(())
    }

    pub(super) fn crops_ui(&mut self, ctx: &egui::Context) {
        if !self.world.region.crops.open {
            return;
        }
        let Some(region) = self.world.region.current else {
            self.world.region.crops.open = false;
            return;
        };
        let stamp = Some((region, self.s.revision));
        if self.world.region.crops.stamp != stamp {
            let p = self.s.plan(region);
            let c = &mut self.world.region.crops;
            (c.plan, c.stamp) = (p, stamp);
        }
        self.crops_tick(region);
        let mut plan = self.world.region.crops.plan.clone().unwrap_or(Plan { priority: 50, ..Default::default() });
        let was = plan.clone();
        let (mut open, mut add, mut cut, mut go, mut dropped) = (true, None, None, false, None);
        let mut c = std::mem::take(&mut self.world.region.crops);
        c.cur = c.cur.min(plan.crops.len().saturating_sub(1));
        let names: Vec<String> = plan.crops.iter().map(|x| x.base.and_then(|b| self.s.row(b)).map_or(t!("записи нет").into(), |r| r.edid.to_string())).collect();
        let picked: Vec<Key> = self.selected().into_iter().filter(|k| self.s.sig_of(*k).is_some_and(Session::grows)).collect();
        egui::Window::new(t!("Объекты региона")).open(&mut open).collapsible(true).default_width(520.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(t!("Приоритет"));
                named(ui.add(egui::DragValue::new(&mut plan.priority)), t!("Приоритет"));
                ui.checkbox(&mut plan.alone, t!("Вытеснять другие регионы")).on_hover_text(t!("Где регионы накладываются, растёт только этот, если его приоритет выше"));
            });
            ui.horizontal_top(|ui| {
                let (_, drop) = ui.dnd_drop_zone::<Vec<Key>, _>(egui::Frame::group(ui.style()), |ui| {
                    ui.set_width(230.0);
                    ui.set_min_height(230.0);
                    // Окно раскладывает части в ряд, а список идёт сверху вниз.
                    ui.vertical(|ui| egui::ScrollArea::vertical().max_height(320.0).id_salt("crops").show(ui, |ui| {
                        if plan.crops.is_empty() { ui.weak(t!("Перетащите сюда деревья, растения, статику или текстуры земли из таблицы записей")); }
                        for (i, deep) in tree(&plan.crops) {
                            ui.horizontal(|ui| {
                                ui.add_space(deep as f32 * 16.0);
                                let k = COLORS[i % COLORS.len()];
                                ui.colored_label(egui::Rgba::from_rgb(k[0], k[1], k[2]), "●");
                                if ui.selectable_label(c.cur == i, &names[i]).clicked() { c.cur = i }
                            });
                        }
                    }));
                });
                if let Some(k) = drop { dropped = Some(k) }
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t!("Добавить…")).clicked() { add = Some(None) }
                        if ui.add_enabled(!plan.crops.is_empty(), egui::Button::new(t!("Рядом с этим…"))).on_hover_text(t!("Растёт только вокруг выбранного объекта")).clicked() { add = Some(Some(c.cur)) }
                        if ui.add_enabled(!plan.crops.is_empty(), egui::Button::new(t!("Убрать"))).on_hover_text(t!("Вместе с теми, кто растёт рядом с ним")).clicked() { cut = Some(c.cur) }
                    });
                    if !picked.is_empty() && ui.button(tf!("Добавить выбранные в таблице ({})", picked.len())).clicked() { dropped = Some(Arc::new(picked.clone())) }
                    let Some(x) = plan.crops.get_mut(c.cur) else { return };
                    egui::Grid::new("crop").num_columns(2).show(ui, |ui| {
                        fn row<N: egui::emath::Numeric>(ui: &mut Ui, t: &str, h: &str, v: &mut N, lo: N, hi: N, end: &str) {
                            ui.label(t).on_hover_text(h);
                            named(ui.add(egui::DragValue::new(v).range(lo..=hi).suffix(end)), t);
                            ui.end_row();
                        }
                        row(ui, t!("Радиус"), t!("Сколько места занимает объект: клетка — два радиуса"), &mut x.radius, 8, 8192, "");
                        row(ui, t!("Плотность"), t!("Вероятность объекта в клетке"), &mut x.density, 0.0, 100.0, " %");
                        if x.parent.is_some() { row(ui, t!("Полоса вокруг родителя"), t!("Насколько далеко от края родителя"), &mut x.band, 0, 16384, "") }
                        row(ui, t!("Кучность"), t!("Вероятность сдвинуться к такому же"), &mut x.cluster, 0, 100, " %");
                        ui.label(t!("Склон"));
                        ui.horizontal(|ui| {
                            named(ui.add(egui::DragValue::new(&mut x.slope[0]).range(0..=90).suffix("°")), t!("Склон от"));
                            ui.label("–");
                            named(ui.add(egui::DragValue::new(&mut x.slope[1]).range(0..=90).suffix("°")), t!("Склон до"));
                        });
                        ui.end_row();
                        ui.label(t!("Высота над миром")).on_hover_text(t!("Два нуля — любая высота"));
                        ui.horizontal(|ui| {
                            named(ui.add(egui::DragValue::new(&mut x.high[0]).speed(16.0)), t!("Высота от"));
                            ui.label("–");
                            named(ui.add(egui::DragValue::new(&mut x.high[1]).speed(16.0)), t!("Высота до"));
                        });
                        ui.end_row();
                        ui.label(t!("Утопить в землю"));
                        ui.horizontal(|ui| {
                            named(ui.add(egui::DragValue::new(&mut x.sink)), t!("Утопить на"));
                            ui.label("±");
                            named(ui.add(egui::DragValue::new(&mut x.sink_var).range(0.0..=10_000.0)), t!("Разброс глубины"));
                        });
                        ui.end_row();
                        let mut size = x.size_var * 100.0;
                        let mut tick = |ui: &mut Ui, f: u8, h: &str| { let mut on = x.flags & f != 0; if ui.checkbox(&mut on, "±").on_hover_text(h).changed() { x.flags ^= f } };
                        ui.label(t!("Разброс размера"));
                        ui.horizontal(|ui| {
                            named(ui.add(egui::DragValue::new(&mut size).range(-95.0..=900.0).suffix(" %")), t!("Разброс размера"));
                            tick(ui, flag::SIZE, t!("И больше, и меньше"));
                        });
                        ui.end_row();
                        for (i, t) in [t!("Поворот X"), t!("Поворот Y"), t!("Поворот Z")].iter().enumerate() {
                            ui.label(*t);
                            ui.horizontal(|ui| {
                                named(ui.add(egui::DragValue::new(&mut x.turn[i]).range(0..=360).suffix("°")), t);
                                tick(ui, flag::TURN[i], t!("В обе стороны"));
                            });
                            ui.end_row();
                        }
                        if size != x.size_var * 100.0 { x.size_var = size / 100.0 }
                    });
                    for (f, t, h) in [(flag::SLOPE, t!("Наклонять по земле"), ""), (flag::TREE, t!("Дерево"), t!("Деревья стоят друг от друга вдвое дальше: место нужно кронам"))] {
                        let mut on = x.flags & f != 0;
                        if ui.checkbox(&mut on, t).on_hover_text(h).changed() { x.flags ^= f }
                    }
                    if x.flags & (flag::PAINT | flag::ROCK) != 0 { ui.weak(t!("Окраска земли и рост поверх скалы из этой записи не применяются, но в ней сохраняются")); }
                    ui.weak(tf!("На ровную ячейку: около {:.0}", x.per_cell()));
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Где:"));
                for (r, t) in [(Reach::Open, t!("открытые ячейки")), (Reach::Middle, t!("средняя ячейка")), (Reach::Whole, t!("весь регион"))] { ui.radio_value(&mut c.reach, r, t); }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Вариант"));
                named(ui.add(egui::DragValue::new(&mut c.grain)), t!("Вариант расстановки")).on_hover_text(t!("Другое число — другая расстановка с теми же правилами"));
                if ui.button(t!("Другой")).clicked() { c.grain = c.grain.wrapping_add(1) }
                ui.checkbox(&mut c.show, t!("Показывать"));
                let mut fresh = !c.keep_old;
                if ui.checkbox(&mut fresh, t!("Вместо прежних")).on_hover_text(t!("Убрать то, что раньше расставила программа. Поставленное или сдвинутое вручную остаётся")).changed() { c.keep_old = !fresh }
            });
            ui.horizontal(|ui| {
                let n = c.seeds.as_ref().map_or(0, |s| s.len());
                go = ui.add_enabled(n > 0 && c.job.is_none(), egui::Button::new(t!("Расставить"))).clicked();
                if c.job.is_some() { ui.spinner(); }
                ui.label(tf!("встанет объектов: {n}"));
            });
        });
        c.open = open;
        self.world.region.crops = c;
        if let Some(i) = cut {
            remove(&mut plan.crops, i);
            self.s.seal();
        }
        if plan != was {
            self.world.region.crops.plan = Some(plan.clone());
            let r = self.s.set_plan(region, &plan);
            self.done(r, |_| None);
        }
        if let Some(k) = dropped {
            let r = self.region_add(region, None, &k);
            self.done(r, |_| None);
        }
        if let Some(up) = add { self.picker = Some(Picker::new(Target::Crop(region, up), &[*b"TREE", *b"FLOR", *b"STAT", *b"MSTT", *b"LTEX"])) }
        if go {
            let r = self.crops_plant();
            self.done(r, |_| None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_a_parent_takes_its_children() {
        let c = |p| Crop::new(1, p);
        let mut v = vec![c(None), c(Some(0)), c(None), c(Some(1)), c(Some(2))];
        assert_eq!(tree(&v), [(0, 0), (1, 1), (3, 2), (2, 0), (4, 1)]);
        remove(&mut v, 0);
        assert_eq!(v.iter().map(|c| c.parent).collect::<Vec<_>>(), [None, Some(0)]);
        // Петля в файле не прячет строки и не вешает программу.
        let v = vec![c(Some(1)), c(Some(0))];
        assert_eq!(tree(&v).len(), 2);
    }
}
