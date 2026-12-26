//! Окно «Дальняя земля (LOD)»: плитки земли, предметов и деревьев для дальнего вида.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::log;
use fk_model::assets::Assets;
use fk_model::lodgen::{lender, Picture};
use fk_model::making::LEVELS;
pub use fk_model::making::{Course, Order, Outcome};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Default)]
pub struct Lod {
    pub open: bool,
    pub order: Order,
    /// Одна плитка: размер и ячейка.
    pub level: i32,
    pub cell: [i32; 2],
    worlds: Option<(u64, Vec<(String, Key, bool)>)>,
    work: Option<(Arc<Course>, Job<anyhow::Result<Outcome>>)>,
    pub said: Option<(String, bool)>,
    pub last: Option<Outcome>,
}
impl Lod {
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }
}

/// Картинка дерева с видеокарты: вид сбоку без перспективы. Прозрачность видна по разнице на чёрном и белом фоне.
#[cfg(windows)]
pub fn painter<'a>(a: &'a Assets, data: &Path, plugins: &[String], s: &'a Session) -> impl FnMut(Key) -> Option<Picture> + 'a {
    let mut gpu = crate::preview::device(data, plugins).map_err(|e| log::warn(tf!("деревья для дали: {e}"))).ok();
    move |k| {
        let (_, d) = s.decode_winner(k).ok()?;
        let path = match fk_core::tree::find(&d.nodes, "Model")?.val()? { fk_core::tree::Val::Str(p) => p.clone(), _ => return None };
        let n = fk_model::nif::Nif::read(&a.read(&Assets::normal(&path, "meshes")).ok()??).ok()?;
        let mut scene = fk_model::scene::Scene::new(&n);
        scene.meshes.retain(|m| !m.at.sign && !m.at.wire);
        let (lo, hi) = fk_render::camera::bounds(&scene)?;
        // Ствол стоит посередине картинки, низ — на уровне земли.
        let (half, high) = (lo[0].abs().max(hi[0].abs()).max(1.0), hi[2].max(1.0));
        let (w, h) = (((256.0 * 2.0 * half / high) as u32).clamp(32, 512).next_multiple_of(4), 256u32);
        let r = &mut gpu.as_mut()?.1;
        let model = r.load(&scene, |p| a.read(&Assets::normal(p, "textures")).ok().flatten()).ok()?;
        let size = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt();
        let mut cam = fk_render::camera::Camera { target: [0.0, (lo[1] + hi[1]) / 2.0, high / 2.0], distance: 1.0, yaw: 0.0, pitch: 0.0, fov: 0.0, radius: size };
        cam.distance = high / cam.span();
        // Камере без перспективы мешала бы ближняя граница: модель вся должна быть перед ней.
        cam.radius = size.max(cam.distance);
        let light = Default::default();
        let mut shot = |v: f32| r.frame(&model, &cam, &light, w, h, [v, v, v, 1.0]).ok();
        let (black, white) = (shot(0.0)?, shot(1.0)?);
        let dots: Vec<[u8; 4]> = black.chunks_exact(4).zip(white.chunks_exact(4)).map(|(b, w)| {
            let a = 255 - (0..3).map(|i| w[i].saturating_sub(b[i]) as u32).sum::<u32>() / 3;
            if a < 8 { return [0; 4] }
            [0, 1, 2].map(|i| (b[i] as u32 * 255 / a).min(255) as u8).into_iter().chain([a as u8]).collect::<Vec<_>>().try_into().unwrap()
        }).collect();
        if dots.iter().all(|d| d[3] == 0) { return None }
        Some(Picture { size: [high * w as f32 / h as f32, high], wide: w as usize, high: h as usize, dots })
    }
}
#[cfg(not(windows))]
pub fn painter<'a>(_: &'a Assets, _: &Path, _: &[String], _: &'a Session) -> impl FnMut(Key) -> Option<Picture> + 'a {
    |_| None
}

/// То же, что [`fk_model::making::make_lod`], а картинки деревьев делает видеокарта.
pub fn make(s: &Session, data: &Path, to: &Path, plugins: &[String], o: &Order, c: &Course) -> anyhow::Result<Outcome> {
    let a = Assets::open(data, plugins);
    // Видеокарта понадобится, только если нужны деревья.
    let mut paint = o.trees.then(|| painter(&a, data, plugins, s));
    fk_model::making::make_lod(s, data, to, plugins, o, c, &mut |k| paint.as_mut()?(k))
}

impl Editor {
    pub(super) fn open_lod(&mut self) {
        self.lod.open = true;
        if self.lod.order.world.is_none() {
            // Сначала мир, открытый в окне мира, иначе первый из правленых.
            self.lod.order.world = self.world.outside();
        }
        if self.lod.level == 0 { self.lod.level = 4 }
        if let Some(fk_core::stage::Area::Outside(_, g)) = self.world.area { self.lod.cell = [g.0, g.1] }
    }
    /// Создать одну плитку: «Build Specific Chunk».
    pub fn lod_one(&mut self) {
        let o = Order { only: Some((self.lod.level, (self.lod.cell[0], self.lod.cell[1]))), ..self.lod.order.clone() };
        self.lod_start(move |s, data, names, c| make(s, data, data, names, &o, c));
    }
    /// Сетка плитки в файл и обратно.
    pub fn lod_mesh(&mut self, path: std::path::PathBuf, back: bool) {
        let Some(w) = self.lod.order.world else { return };
        let (l, g) = (self.lod.level, (self.lod.cell[0], self.lod.cell[1]));
        self.lod_start(move |s, data, names, _| {
            if back { return fk_model::making::import_mesh(s, data, data, names, w, l, g, &std::fs::read_to_string(&path)?) }
            let (_, text) = fk_model::making::export_mesh(s, data, names, w, l, g)?;
            fk_core::plugin::write_atomic(&path, text.as_bytes())?;
            Ok(Outcome { files: 1, bytes: text.len() as u64, ..Default::default() })
        });
    }
    fn lod_start(&mut self, f: impl FnOnce(&Session, &Path, &[String], &Course) -> anyhow::Result<Outcome> + Send + 'static) {
        let (s, data) = (self.s.share(), self.data());
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        let course = Arc::new(Course::default());
        let mine = course.clone();
        self.lod.said = None;
        self.lod.work = Some((course, Job::spawn(&self.work.ctx, move || f(&s, &data, &names, &mine))));
    }
    pub fn make_lod(&mut self) {
        let o = self.lod.order.clone();
        self.lod_start(move |s, data, names, c| make(s, data, data, names, &o, c));
    }
    fn poll_lod(&mut self, ctx: &egui::Context) {
        let Some((c, j)) = self.lod.work.take() else { return };
        match j.poll() {
            Poll::Wait => {
                self.lod.work = Some((c, j));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Poll::Ready(Ok(o)) => {
                let mut t = tf!("{}: файлов {}, {}", if o.stopped { t!("Остановлено") } else { t!("Готово") }, o.files, copies::size(o.bytes));
                if let Some(p) = &o.spare { t += &tf!(". Прежние файлы — в {}", p.display()) }
                log::info(tf!("дальняя земля: {t}"));
                o.notes.iter().for_each(log::warn);
                if !o.notes.is_empty() { t += &format!("\n{}", o.notes.join("\n")) }
                self.lod.said = Some((t, o.stopped || !o.notes.is_empty()));
                self.lod.last = Some(o);
            }
            Poll::Ready(Err(e)) => self.lod.said = Some((tf!("Не вышло: {e:#}"), true)),
            Poll::Dead => self.lod.said = Some((t!("Работа прервалась, подробности в crash.log").into(), true)),
        }
    }
    /// Миры по именам; третье — менял ли мир активный плагин.
    pub(super) fn lod_worlds(&mut self) -> Vec<(String, Key, bool)> {
        let rev = self.s.revision;
        if self.lod.worlds.as_ref().is_none_or(|w| w.0 != rev) {
            let mut mine: HashSet<Key> = HashSet::new();
            for k in self.s.active.records.keys() {
                // От объекта к ячейке и к миру.
                let mut k = *k;
                while let Some((up, _)) = self.s.parent(k) { k = up }
                mine.insert(k);
            }
            let mut v: Vec<(String, Key, bool)> = self.s.rows.iter().filter(|r| r.sig == *b"WRLD").map(|r| (r.edid.to_string(), r.key, mine.contains(&r.key))).collect();
            v.sort_by_cached_key(|w| (!w.2, w.0.to_lowercase()));
            self.lod.worlds = Some((rev, v));
        }
        self.lod.worlds.as_ref().unwrap().1.clone()
    }
    pub(super) fn lod_window(&mut self, ctx: &egui::Context) {
        self.poll_lod(ctx);
        if !self.lod.open {
            return;
        }
        let worlds = self.lod_worlds();
        if self.lod.order.world.is_none() { self.lod.order.world = worlds.iter().find(|w| w.2).map(|w| w.1) }
        let from = self.lod.order.world.map(|w| (w, lender(&self.s, w))).filter(|x| x.0 != x.1).map(|x| self.s.describe(x.1));
        let (mut open, mut go, mut stop) = (true, false, false);
        let mut act: Option<fn(&mut Editor)> = None;
        egui::Window::new(t!("Дальняя земля (LOD)")).open(&mut open).collapsible(false).default_width(520.0).show(ctx, |ui| {
            let l = &mut self.lod;
            ui.label(t!("Плитки, которые игра показывает там, где ячейки ещё не загружены."));
            let busy = l.work.is_some();
            ui.add_enabled_ui(!busy, |ui| {
                let o = &mut l.order;
                ui.horizontal(|ui| {
                    ui.label(t!("Мир"));
                    let name = o.world.and_then(|w| worlds.iter().find(|x| x.1 == w)).map_or(t!("выберите").to_string(), |w| w.0.clone());
                    let r = egui::ComboBox::from_id_salt("мир LOD").width(260.0).selected_text(name).show_ui(ui, |ui| {
                        for (n, k, mine) in &worlds {
                            ui.selectable_value(&mut o.world, Some(*k), if *mine { RichText::new(n).color(ACCENT) } else { RichText::new(n) });
                        }
                    });
                    named(r.response, t!("Мир для LOD"));
                });
                if let Some(f) = &from {
                    ui.colored_label(ACCENT, tf!("Этот мир берёт дальнюю землю у {f}: создавать её нужно там."));
                }
                ui.checkbox(&mut o.mine, t!("Только плитки, где активный плагин что-то менял")).on_hover_text(t!("Остальные плитки останутся такими, как в игре"));
                ui.horizontal(|ui| {
                    ui.label(t!("Ячеек в плитке"));
                    for (i, n) in LEVELS.iter().enumerate() { ui.checkbox(&mut o.levels[i], n.to_string()); }
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut o.land, t!("Земля и вода"));
                    ui.checkbox(&mut o.things, t!("Предметы")).on_hover_text(t!("Статика, у которой в записи указаны модели Distant LOD"));
                    ui.checkbox(&mut o.trees, t!("Деревья")).on_hover_text(t!("Картинки известных деревьев берутся из файлов игры, остальные рисуются по модели"));
                });
            });
            if let Some((c, _)) = &l.work {
                let (k, n) = (c.done.load(Ordering::Relaxed), c.all.load(Ordering::Relaxed));
                let what = c.what.lock().unwrap().clone();
                ui.add(egui::ProgressBar::new(if n > 0 { k as f32 / n as f32 } else { 0.0 }).text(if n > 0 { tf!("{what} {k} из {n}") } else { what }));
                if ui.button(t!("Остановить")).clicked() { stop = true }
            } else if ui.add_enabled(l.order.world.is_some() && l.order.levels.contains(&true) && from.is_none(), egui::Button::new(RichText::new(t!("Создать")).strong())).clicked() {
                go = true;
            }
            ui.separator();
            ui.collapsing(t!("Одна плитка"), |ui| {
                ui.horizontal(|ui| {
                    ui.label(t!("Ячеек в плитке"));
                    for n in LEVELS { ui.radio_value(&mut l.level, n, n.to_string()); }
                    ui.label(t!("в ней ячейка: X"));
                    named(ui.add(egui::DragValue::new(&mut l.cell[0]).range(-1024..=1023)), t!("Ячейка плитки X"));
                    ui.label("Y");
                    named(ui.add(egui::DragValue::new(&mut l.cell[1]).range(-1024..=1023)), t!("Ячейка плитки Y"));
                });
                let ready = l.work.is_none() && l.order.world.is_some() && from.is_none();
                ui.horizontal(|ui| {
                    if ui.add_enabled(ready, egui::Button::new(t!("Создать плитку"))).on_hover_text(t!("То, что отмечено выше: земля, предметы, деревья")).clicked() { act = Some(|e| e.lod_one()) }
                    if ui.add_enabled(ready, egui::Button::new(t!("Сохранить сетку…"))).on_hover_text(t!("Земля и вода плитки в файл .obj для Blender")).clicked() {
                        act = Some(|e| {
                            let name = format!("{}.{}.{}.{}.obj", e.lod.order.world.and_then(|w| e.s.row(w)).map(|r| r.edid.to_string()).unwrap_or_default(), e.lod.level, e.lod.cell[0], e.lod.cell[1]);
                            if let Some(p) = rfd::FileDialog::new().set_file_name(name).add_filter("OBJ", &["obj"]).save_file() { e.lod_mesh(p, false) }
                        });
                    }
                    if ui.add_enabled(ready, egui::Button::new(t!("Вернуть сетку…"))).on_hover_text(t!("Поставить сетку из .obj вместо посчитанной. Следующее создание плитки её заменит")).clicked() {
                        act = Some(|e| if let Some(p) = rfd::FileDialog::new().add_filter("OBJ", &["obj"]).pick_file() { e.lod_mesh(p, true) });
                    }
                });
            });
            if ui.add_enabled(l.order.world.is_some(), egui::Button::new(t!("Предметы дальней земли…"))).on_hover_text(t!("Сколько треугольников добавляет каждый предмет, от самых тяжёлых")).clicked() { act = Some(|e| e.start_check(checks::Check::Far)) }
            if let Some((t, bad)) = &l.said {
                ui.colored_label(if *bad { ACCENT } else { OKC }, t);
            }
        });
        self.lod.open = open;
        if stop {
            if let Some((c, _)) = &self.lod.work { c.stop.store(true, Ordering::Relaxed) }
        }
        if go { self.make_lod() }
        if let Some(f) = act { f(self) }
    }
}
