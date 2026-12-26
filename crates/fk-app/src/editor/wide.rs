//! Окно «Большой мир»: команды сразу для многих ячеек. В CK они разбросаны по меню World и NavMesh.
use super::*;
use fk_core::shift::{Block, Parts, Shift};
use fk_core::stage::Area;
use crate::jobs::{Job, Poll};
use crate::plates::{self, Made};
use fk_model::assets::Assets;
use fk_model::making::Course;
pub use fk_physics::field::Over;
use fk_physics::field::{grow_all, write_tops};
use std::sync::atomic::Ordering::Relaxed;

type Grid = (i32, i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Navs,
    Cells,
    Tops,
    Far,
    Plates,
}
impl Page {
    pub const ALL: [Page; 5] = [Page::Navs, Page::Cells, Page::Tops, Page::Far, Page::Plates];
    pub fn title(self) -> &'static str {
        match self {
            Page::Navs => t!("Навмеш мира"),
            Page::Cells => t!("Перенос и удаление ячеек"),
            Page::Tops => t!("Высоты и нормали"),
            Page::Far => t!("Что видно вдали"),
            Page::Plates => t!("Карты ячеек"),
        }
    }
}
/// Какие ячейки взять.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Span {
    Here,
    #[default]
    Mine,
    Block,
    Region(Key),
    World,
    /// Помещения: свои или все.
    MyRooms,
    Rooms,
}
#[derive(Default)]
pub struct Wide {
    pub open: bool,
    pub page: Page,
    pub world: Option<Key>,
    pub span: Span,
    /// Запад, юг, восток, север.
    pub edge: [i32; 4],
    pub by: [i32; 2],
    pub z: f32,
    pub parts: Parts,
    pub keep_seam: bool,
    pub over: Over,
    pub covers: bool,
    /// Удаление и чистка касаются только построенного автоматически.
    pub auto: bool,
    pub force: bool,
    /// Карты ячеек: точек по стороне и показывать ли служебные объекты.
    pub side: u32,
    pub signs: bool,
    pub shots: Option<Job<anyhow::Result<Made>>>,
    /// Вместо видеокарты в тестах.
    pub painter: Option<crate::worldview::WorldStart>,
    course: Arc<Course>,
    pub said: Option<(String, bool)>,
    seen: Option<(Key, u64, Vec<fk_core::sky::Region>)>,
}

impl Editor {
    pub fn open_wide(&mut self, page: Page) {
        let first = !self.wide.open && self.wide.world.is_none();
        (self.wide.open, self.wide.page) = (true, page);
        if first {
            (self.wide.keep_seam, self.wide.auto, self.wide.covers, self.wide.side) = (true, true, true, 1024);
            if let Some(w) = self.likely_world() { self.wide_world(w) }
        }
    }
    /// Мир, с которым, скорее всего, будут работать: открытый в окне мира, иначе первый из правленных плагином.
    pub(super) fn likely_world(&mut self) -> Option<Key> {
        self.world.outside().or_else(|| self.lod_worlds().into_iter().find(|w| w.2).map(|w| w.1))
    }
    pub fn wide_world(&mut self, w: Key) {
        let b = self.s.world_block(w).unwrap_or_default();
        self.wide.edge = [b.lo.0, b.lo.1, b.hi.0, b.hi.1];
        self.wide.world = Some(w);
        if let Span::Region(_) = self.wide.span { self.wide.span = Span::Mine }
    }
    fn wide_block(&self) -> Block {
        let [w, s, e, n] = self.wide.edge;
        Block::new((w, s), (e, n))
    }
    /// Внешние ячейки, выбранные в окне.
    pub fn wide_cells(&self) -> Vec<(Grid, Key)> {
        let Some(w) = self.wide.world else { return vec![] };
        let take = |v: Vec<Grid>| v.into_iter().filter_map(|g| Some((g, self.s.grid_cell(w, g)?))).collect::<Vec<_>>();
        match self.wide.span {
            Span::Here => match self.world.area { Some(Area::Outside(o, g)) if o == w => take(vec![g]), _ => vec![] },
            Span::Mine => self.s.touched_cells(w),
            Span::Block => take(self.wide_block().grids().collect()),
            Span::Region(r) => take(self.region_cells(r)),
            Span::World => self.s.map().world(w).map(|w| w.grid.iter().map(|(g, c)| (*g, *c)).collect()).unwrap_or_default(),
            Span::MyRooms | Span::Rooms => vec![],
        }
    }
    fn wide_rooms(&self) -> Vec<Key> {
        match self.wide.span {
            Span::Rooms => self.s.map().inside,
            Span::MyRooms => self.s.touched_rooms(),
            _ => vec![],
        }
    }
    fn rooms(&self) -> bool {
        matches!(self.wide.span, Span::MyRooms | Span::Rooms)
    }
    /// Долгая работа над ячейками одной отменой; ход дела виден в окне, её можно остановить.
    fn wide_run<T: Send + 'static>(&mut self, what: &'static str, f: impl FnOnce(&mut Session, &Assets, &Course) -> anyhow::Result<T> + Send + 'static, said: impl FnOnce(&T) -> String + Send + 'static) {
        let (data, names): (_, Vec<String>) = (self.data(), self.s.base.plugins.iter().map(|p| p.name.clone()).collect());
        let course = Arc::new(Course::default());
        self.wide.course = course.clone();
        self.wide.said = None;
        self.run(what, usize::MAX, move |s| f(s, &Assets::open(&data, &names), &course), move |e, r| {
            let bad = r.as_ref().err().map(|e| format!("{e:#}"));
            e.done(r, |v| Some(said(v)));
            e.wide.said = Some(match bad { Some(t) => (t, true), None => (e.msg.as_ref().map(|m| m.0.clone()).unwrap_or_default(), false) });
            e.world.nav.clear();
        });
    }
    /// «Auto Generate WorldSpace»: построить навмеши выбранных ячеек.
    pub fn wide_grow(&mut self) {
        let (cells, rooms, over, covers) = (self.wide_cells(), self.wide_rooms(), self.wide.over, self.wide.covers);
        let (world, recipe) = (self.wide.world, self.world.nav.calc.recipe());
        self.wide_run(t!("Навмеш мира"), move |s, a, c| {
            let (n, bad, j) = grow_all(s, a, c, world, cells, rooms, &recipe, over, covers)?;
            bad.iter().for_each(|b| fk_core::log::warn(b.clone()));
            Ok((n, bad.len(), j))
        }, |(n, bad, j)| {
            let mut t = tf!("Навмеш построен в ячейках: {n}. Переходов {}, дверей {}. Отмена — Ctrl+Z", j.links, j.doors);
            if *bad > 0 { t += &tf!(". Без навмеша осталось: {bad}, причины в журнале") }
            t
        });
    }
    fn wide_keys(&self) -> Vec<Key> {
        if self.rooms() { self.wide_rooms() } else { self.wide_cells().into_iter().map(|c| c.1).collect() }
    }
    pub fn wide_join(&mut self) {
        let (keys, force) = (self.wide_keys(), self.wide.force);
        self.wide_run(t!("Связывание навмеша"), move |s, _, c| {
            c.all.store(keys.len(), Relaxed);
            s.finalize(&keys, force, &mut |i| { c.done.store(i, Relaxed); !c.stop.load(Relaxed) })
        }, |(n, j)| if *n == 0 { t!("Всё уже связано").into() } else { tf!("Связано ячеек: {n}. Новых переходов {}, убрано мёртвых {}, дверей {}", j.links, j.gone, j.doors) });
    }
    /// Удаление и чистка навмеша: 0 — навмеши, 1 — острова, 2 — укрытия.
    pub fn wide_clean(&mut self, what: usize) {
        let (keys, auto) = (self.wide_keys(), self.wide.auto);
        self.wide_run(t!("Чистка навмеша"), move |s, _, _| Ok(match what {
            0 => tf!("Удалено навмешей: {}", s.clear_navs(&keys, auto)?),
            1 => { let n = s.drop_islands(&keys, auto)?; tf!("Убрано островов: {}, навмешей изменено {}", n.1, n.0) }
            _ => tf!("Укрытия убраны у навмешей: {}", s.clear_covers(&keys, auto)?),
        }), |t| t.clone());
    }
    pub fn wide_shift(&mut self) {
        let w = &self.wide;
        let Some(world) = w.world else { return };
        let sh = Shift { world, from: self.wide_block(), by: (w.by[0], w.by[1]), z: w.z, what: w.parts, seam: w.keep_seam };
        self.wide_run(t!("Перенос ячеек"), move |s, _, _| s.shift_cells(&sh), |m| {
            let mut t = tf!("Перенесено ячеек: {}. Объектов {}, навмешей {}, земли {}. Отмена — Ctrl+Z", m.cells, m.refs, m.navs, m.lands);
            if m.flat > 0 { t += &tf!(". Чужая земля выровнена: {}", m.flat) }
            t + t!(". Свяжите навмеш и обновите наибольшие высоты")
        });
    }
    pub fn wide_clear(&mut self) {
        let Some(world) = self.wide.world else { return };
        let (b, what) = (self.wide_block(), self.wide.parts);
        self.wide_run(t!("Удаление ячеек"), move |s, _, _| s.clear_cells(world, &b, what), |(m, e)| tf!("Очищено ячеек: {}. Объектов удалено {}, отключено чужих {}, навмешей {}, земли {}. Отмена — Ctrl+Z", m.cells, e.gone, e.off, m.navs, m.lands));
    }
    /// Наибольшие высоты: с предметами, их крыши и скалы тоже считаются.
    pub fn wide_tops(&mut self, everywhere: bool) {
        let all = matches!(self.wide.span, Span::World);
        let jobs: Vec<(Key, Vec<(Grid, Key)>)> = if everywhere {
            self.s.map().worlds.iter().map(|w| (w.key, if all { w.grid.iter().map(|(g, c)| (*g, *c)).collect() } else { self.s.touched_cells(w.key) })).filter(|w: &(Key, Vec<_>)| !w.1.is_empty()).collect()
        } else {
            self.wide.world.map(|w| (w, self.wide_cells())).into_iter().filter(|w| !w.1.is_empty()).collect()
        };
        self.wide_run(t!("Наибольшие высоты"), move |s, a, c| {
            let mut n = (0, 0);
            for (w, cells) in jobs { n = (n.0 + write_tops(s, a, c, w, &cells)?, n.1 + cells.len()) }
            Ok(n)
        }, |(n, all)| tf!("Наибольшие высоты: просмотрено ячеек {all}, изменено {n}"));
    }
    /// «Create Local Maps»: снять ячейки сверху в эту папку.
    pub fn wide_shoot(&mut self, to: std::path::PathBuf) {
        let mut areas: Vec<Area> = self.wide_rooms().into_iter().map(Area::Inside).collect();
        if let Some(w) = self.wide.world { let mut v: Vec<Grid> = self.wide_cells().into_iter().map(|c| c.0).collect(); v.sort_unstable(); areas.extend(v.into_iter().map(|g| Area::Outside(w, g))) }
        let o = plates::Order { areas, side: self.wide.side, signs: self.wide.signs, water: true, to };
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).chain([self.s.active_name().to_string()]).collect();
        let start = self.wide.painter.take().unwrap_or_else(|| crate::worldview::real(self.data(), names));
        let (s, course) = (self.s.snapshot(), Arc::new(Course::default()));
        (self.wide.course, self.wide.said) = (course.clone(), None);
        self.wide.shots = Some(Job::spawn(&self.work.ctx, move || plates::shoot(&s, start, &o, &course)));
    }
    fn poll_shots(&mut self) {
        let Some(j) = self.wide.shots.take() else { return };
        self.wide.said = Some(match j.poll() {
            Poll::Wait => return self.wide.shots = Some(j),
            Poll::Ready(Ok(m)) => {
                let mut t = tf!("{}: картинок {}", if m.stopped { t!("Остановлено") } else { t!("Готово") }, m.files);
                m.bad.iter().for_each(|b| fk_core::log::warn(b.clone()));
                if let Some(b) = m.bad.first() { t += &tf!(". Не вышло: {} ({b})", m.bad.len()) }
                (t, !m.bad.is_empty())
            }
            Poll::Ready(Err(e)) => (tf!("Не вышло: {e:#}"), true),
            Poll::Dead => (t!("Работа прервалась, подробности в crash.log").into(), true),
        });
    }
    /// «Precompute Occlusion»: какие плитки дальней земли закрыты горами.
    pub fn wide_sight(&mut self) {
        let (Some(w), cells) = (self.wide.world, self.wide_cells()) else { return };
        self.wide_run(t!("Видимость дальней земли"), move |s, a, c| {
            let q = fk_model::lodgen::quads(s, a, w).ok_or_else(|| anyhow::anyhow!(t!("в мире нет ни одной ячейки с землёй")))?;
            *c.what.lock().unwrap() = t!("Смотрю поверх гор").into();
            let v = s.look_around(w, q, &cells, &|| !c.stop.load(Relaxed)).ok_or_else(|| anyhow::anyhow!(t!("Остановлено, плагин прежний")))?;
            s.set_sight(q, v)
        }, |r| tf!("Видимость посчитана у ячеек: {}, изменилась у {}. Закрыто горами {:.0} % плиток", r.cells, r.changed, r.hidden * 100.0));
    }
    pub fn wide_large(&mut self) {
        let Some(w) = self.wide.world else { return };
        self.wide_run(t!("Крупные объекты"), move |s, _, _| { let l = s.large_refs(w); s.set_large(w, &l) }, |n| tf!("Крупных объектов в списке мира: {n}"));
    }
    pub fn wide_normals(&mut self) {
        let (Some(w), cells) = (self.wide.world, self.wide_cells()) else { return };
        self.wide_run(t!("Нормали земли"), move |s, _, _| s.renew_normals(w, &cells.iter().map(|c| c.0).collect::<Vec<_>>()), |n| if *n == 0 { t!("Нормали и так верны").into() } else { tf!("Нормали пересчитаны у ячеек: {n}") });
    }

    pub(super) fn wide_window(&mut self, ctx: &egui::Context) {
        self.poll_shots();
        if !self.wide.open { return }
        let worlds = self.world_names();
        if let Some(w) = self.wide.world {
            if self.wide.seen.as_ref().is_none_or(|x| (x.0, x.1) != (w, self.s.revision)) { self.wide.seen = Some((w, self.s.revision, self.s.regions(w))) }
        }
        let busy = self.editing() || self.wide.shots.is_some();
        let here = matches!((self.world.area, self.wide.world), (Some(Area::Outside(a, _)), Some(b)) if a == b);
        let (mut open, mut world): (bool, Option<Key>) = (true, None);
        let mut act: Option<Box<dyn FnOnce(&mut Editor)>> = None;
        egui::Window::new(t!("Большой мир")).id(egui::Id::unique("wide")).open(&mut open).collapsible(true).resizable(false).default_width(560.0).default_pos(ctx.content_rect().center() - egui::vec2(280.0, 260.0)).show(ctx, |ui| {
            let w = &mut self.wide;
            // Итог прошлой работы относится к своей странице.
            ui.horizontal_wrapped(|ui| for p in Page::ALL { if ui.selectable_value(&mut w.page, p, p.title()).changed() { w.said = None } });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Мир"));
                let name = w.world.and_then(|w| worlds.iter().find(|x| x.1 == w)).map_or(t!("выберите").to_string(), |w| w.0.clone());
                named(egui::ComboBox::from_id_salt("wide world").width(220.0).selected_text(name).show_ui(ui, |ui| for (n, k, mine) in &worlds {
                    if ui.selectable_label(w.world == Some(*k), if *mine { RichText::new(n).color(ACCENT) } else { RichText::new(n) }).clicked() { world = Some(*k) }
                }).response, t!("Мир для большой работы"));
                if w.page != Page::Cells {
                    ui.label(t!("Ячейки"));
                    let regions = w.seen.as_ref().map_or(&[][..], |s| &s.2);
                    let title = |s: Span| match s {
                        Span::Here => t!("открытая в окне мира").to_string(),
                        Span::Mine => t!("правленные моим плагином").into(),
                        Span::Block => t!("прямоугольник").into(),
                        Span::Region(k) => tf!("регион {}", regions.iter().find(|r| r.key == k).map_or("", |r| &r.name)),
                        Span::World => t!("весь мир").into(),
                        Span::MyRooms => t!("помещения моего плагина").into(),
                        Span::Rooms => t!("все помещения").into(),
                    };
                    let mut list = vec![Span::Mine, Span::Block, Span::World];
                    if here { list.insert(0, Span::Here) }
                    if matches!(w.page, Page::Navs | Page::Plates) { list.extend([Span::MyRooms, Span::Rooms]) }
                    list.extend(regions.iter().map(|r| Span::Region(r.key)));
                    if !list.contains(&w.span) { w.span = Span::Mine }
                    named(egui::ComboBox::from_id_salt("wide span").width(220.0).height(360.0).selected_text(title(w.span)).show_ui(ui, |ui| for s in list { ui.selectable_value(&mut w.span, s, title(s)); }).response, t!("Какие ячейки"));
                }
            });
            if w.page == Page::Cells || w.span == Span::Block { block_ui(ui, &mut w.edge) }
            if matches!(w.span, Span::World | Span::Rooms) && !matches!(w.page, Page::Cells | Page::Plates) { ui.colored_label(ACCENT, t!("Правка затронет и чужие ячейки: они перейдут в ваш плагин.")); }
            ui.separator();
            let ready = !busy && (w.world.is_some() || matches!(w.span, Span::MyRooms | Span::Rooms) && matches!(w.page, Page::Navs | Page::Plates));
            match w.page {
                Page::Navs => navs_ui(ui, w, ready, &mut act),
                Page::Cells => cells_ui(ui, w, ready, &mut act),
                Page::Plates => {
                    ui.label(t!("Ровный вид сверху, север вверху: по картинке PNG на ячейку. Игра их не читает, карту местности она рисует сама."));
                    ui.horizontal(|ui| {
                        ui.label(t!("Точек по стороне"));
                        for n in [256, 512, 1024, 2048, 4096] { ui.radio_value(&mut w.side, n, n.to_string()); }
                    });
                    ui.checkbox(&mut w.signs, t!("Показать служебные объекты"));
                    if ui.add_enabled(ready, egui::Button::new(t!("Снять в папку…"))).clicked() { act = Some(Box::new(|e| if let Some(d) = rfd::FileDialog::new().pick_folder() { e.wide_shoot(d) })) }
                }
                Page::Far => {
                    ui.label(t!("Видимость дальней земли: игра не рисует плитки, закрытые горами. Сначала запишите наибольшие высоты: по ним видно крыши и деревья."));
                    if ui.add_enabled(ready, egui::Button::new(t!("Посчитать видимость"))).clicked() { act = Some(Box::new(|e| e.wide_sight())) }
                    ui.add_space(6.0);
                    ui.label(t!("Крупные объекты: игра показывает их целиком дальше обычных ячеек. Список бывает только у плагина-мастера (ESM) и касается всего мира."));
                    let master = self.s.active.header.h.flags & 1 != 0;
                    if ui.add_enabled(ready && master, egui::Button::new(t!("Составить список крупных объектов"))).on_disabled_hover_text(t!("Активный плагин — не мастер")).clicked() { act = Some(Box::new(|e| e.wide_large())) }
                }
                Page::Tops => {
                    ui.label(t!("Наибольшие высоты: до какой высоты в каждом месте что-нибудь есть. Считаются земля, вода и столкновения предметов."));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(ready, egui::Button::new(t!("Записать наибольшие высоты"))).clicked() { act = Some(Box::new(|e| e.wide_tops(false))) }
                        if ui.add_enabled(!busy, egui::Button::new(t!("Во всех мирах"))).on_hover_text(t!("Ячейки, правленные вашим плагином; при выборе «весь мир» — все")).clicked() { act = Some(Box::new(|e| e.wide_tops(true))) }
                    });
                    ui.add_space(6.0);
                    ui.label(t!("Нормали земли: по ним считается её освещение. Пересчёт нужен после правки другой программой."));
                    if ui.add_enabled(ready, egui::Button::new(t!("Пересчитать нормали"))).clicked() { act = Some(Box::new(|e| e.wide_normals())) }
                }
            }
            if busy {
                ui.separator();
                let c = &w.course;
                let (k, n) = (c.done.load(Relaxed), c.all.load(Relaxed));
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(c.what.lock().map(|t| t.clone()).unwrap_or_default());
                    if n > 0 { ui.add(egui::ProgressBar::new(k as f32 / n as f32).desired_width(240.0).text(tf!("{k} из {n}"))); }
                    if ui.button(t!("Остановить")).clicked() { c.stop.store(true, Relaxed) }
                });
                ctx.request_repaint_after(Duration::from_millis(120));
            } else if let Some((t, bad)) = &w.said { ui.colored_label(if *bad { ERR } else { OKC }, t); }
        });
        self.wide.open = open;
        if let Some(w) = world { self.wide_world(w) }
        if let Some(f) = act { f(self) }
    }
}
fn block_ui(ui: &mut Ui, e: &mut [i32; 4]) {
    ui.horizontal(|ui| {
        ui.label(t!("Ячейки: X"));
        for (i, n) in [(0, t!("Запад")), (2, t!("Восток"))] { named(ui.add(egui::DragValue::new(&mut e[i]).range(-1024..=1023)), n).on_hover_text(n); }
        ui.label("Y");
        for (i, n) in [(1, t!("Юг")), (3, t!("Север"))] { named(ui.add(egui::DragValue::new(&mut e[i]).range(-1024..=1023)), n).on_hover_text(n); }
        let b = Block::new((e[0], e[1]), (e[2], e[3]));
        ui.weak(tf!("ячеек: {}", b.size().0 as i64 * b.size().1 as i64));
    });
}
type Act = Option<Box<dyn FnOnce(&mut Editor)>>;
fn navs_ui(ui: &mut Ui, w: &mut Wide, ready: bool, act: &mut Act) {
    ui.strong(t!("Построить"));
    ui.horizontal(|ui| {
        ui.label(t!("Где"));
        ui.radio_value(&mut w.over, Over::Empty, t!("навмеша нет"));
        ui.radio_value(&mut w.over, Over::Auto, t!("нет или построен автоматически")).on_hover_text(t!("Сделанное вручную не меняется"));
        ui.radio_value(&mut w.over, Over::All, t!("везде заново"));
    });
    ui.checkbox(&mut w.covers, t!("Сразу найти укрытия"));
    ui.horizontal(|ui| {
        if ui.add_enabled(ready, egui::Button::new(RichText::new(t!("Построить навмеш")).strong())).clicked() { *act = Some(Box::new(|e| e.wide_grow())) }
        if ui.button(t!("Размеры…")).on_hover_text(t!("Отступ от стен, рост, ступень и точность — те же, что у построения одной ячейки")).clicked() { *act = Some(Box::new(|e| e.world.nav.calc.open = true)) }
    });
    ui.separator();
    ui.strong(t!("Связать и проверить"));
    ui.checkbox(&mut w.force, t!("Связать заново и то, что уже связано"));
    ui.horizontal(|ui| {
        if ui.add_enabled(ready, egui::Button::new(t!("Связать границы и двери"))).clicked() { *act = Some(Box::new(|e| e.wide_join())) }
        if ui.add_enabled(ready, egui::Button::new(t!("Что не связано"))).on_hover_text(t!("Таблица ячеек, которые нужно связать")).clicked() { *act = Some(Box::new(|e| e.wide_loose())) }
    });
    ui.separator();
    ui.strong(t!("Убрать"));
    ui.checkbox(&mut w.auto, t!("Только у построенного автоматически"));
    ui.horizontal(|ui| for (i, t, h) in [(0, t!("Навмеши"), t!("Чужие прячутся под землю: удалять их опасно")), (1, t!("Острова"), t!("Куски, с которых никуда не уйти")), (2, t!("Укрытия"), "")] {
        let r = ui.add_enabled(ready, egui::Button::new(t));
        if (if h.is_empty() { r } else { r.on_hover_text(h) }).clicked() { *act = Some(Box::new(move |e| e.wide_clean(i))) }
    });
}
fn cells_ui(ui: &mut Ui, w: &mut Wide, ready: bool, act: &mut Act) {
    ui.horizontal(|ui| {
        ui.label(t!("Что"));
        ui.checkbox(&mut w.parts.refs, t!("объекты"));
        ui.checkbox(&mut w.parts.navs, t!("навмеш"));
        ui.checkbox(&mut w.parts.land, t!("земля"));
        ui.checkbox(&mut w.parts.cell, t!("свойства ячеек")).on_hover_text(t!("Вода, погода, локация, имя"));
    });
    ui.separator();
    ui.strong(t!("Перенести"));
    ui.horizontal(|ui| {
        ui.label(t!("На сколько ячеек: на восток"));
        named(ui.add(egui::DragValue::new(&mut w.by[0]).range(-2048..=2048)), t!("Сдвиг на восток"));
        ui.label(t!("на север"));
        named(ui.add(egui::DragValue::new(&mut w.by[1]).range(-2048..=2048)), t!("Сдвиг на север"));
        ui.label(t!("вверх"));
        named(ui.add(egui::DragValue::new(&mut w.z).speed(8.0).range(-100_000.0..=100_000.0)), t!("Сдвиг вверх")).on_hover_text(t!("В единицах игры; вместе с землёй — шагами по 8"));
    });
    let to = Block::new((w.edge[0], w.edge[1]), (w.edge[2], w.edge[3])).moved((w.by[0], w.by[1]));
    ui.weak(tf!("Новое место: X {}…{}, Y {}…{}. Что там уже стоит, останется; земля заменится.", to.lo.0, to.hi.0, to.lo.1, to.hi.1));
    ui.add_enabled(w.parts.land, egui::Checkbox::new(&mut w.keep_seam, t!("Подвести края к соседней земле")));
    if ui.add_enabled(ready && (w.by != [0, 0] || w.z != 0.0), egui::Button::new(t!("Перенести ячейки"))).clicked() { *act = Some(Box::new(|e| e.wide_shift())) }
    ui.separator();
    ui.strong(t!("Удалить"));
    ui.weak(t!("Своё удаляется совсем. Чужие объекты отключаются, чужая земля становится ровной, чужой навмеш прячется."));
    if ui.add_enabled(ready, egui::Button::new(t!("Удалить содержимое"))).clicked() { *act = Some(Box::new(|e| e.wide_clear())) }
}
impl Editor {
    /// Таблица несвязанного открывается в окне «Проверки».
    pub fn wide_loose(&mut self) {
        let keys = self.wide_keys();
        self.start_loose(keys);
    }
}
