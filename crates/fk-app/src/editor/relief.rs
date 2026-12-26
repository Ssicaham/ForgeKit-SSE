//! Окно «Карта высот»: земля всего мира одной картой. В CK это «Heightmap Editing».
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::land::STEP;
use fk_core::relief::{Area, Erosion, Grain, Laid, Lay, Noise, Relief, DOTS};
use fk_core::shift::Block;
use fk_model::chart::{Chart, Legend, Tune};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hand {
    #[default]
    Raise,
    Lower,
    Level,
    Smooth,
    Noise,
    Select,
}
impl Hand {
    const ALL: [Hand; 6] = [Hand::Raise, Hand::Lower, Hand::Level, Hand::Smooth, Hand::Noise, Hand::Select];
    fn title(self) -> &'static str {
        match self {
            Hand::Raise => t!("Поднять"),
            Hand::Lower => t!("Опустить"),
            Hand::Level => t!("На высоту"),
            Hand::Smooth => t!("Сгладить"),
            Hand::Noise => t!("Шум кистью"),
            Hand::Select => t!("Выделить участок"),
        }
    }
}
/// Что вернула долгая работа.
enum Out {
    /// Прочитанная земля мира.
    Read(Relief, f32),
    /// Новая карта и что с ней сделали.
    New(Relief, String),
    Stopped,
}
struct Work {
    what: &'static str,
    job: Job<anyhow::Result<Out>>,
    stop: Arc<AtomicBool>,
    part: Arc<AtomicU32>,
}
/// Прежние высоты участка.
struct Step {
    a: Area,
    h: Vec<f32>,
}
/// Настройки разбора файла.
#[derive(Clone, PartialEq, Debug)]
pub struct Import {
    pub path: PathBuf,
    pub chart: Arc<Chart>,
    pub tune: Tune,
    /// Растянуть на весь открытый прямоугольник или разложить точка в точку от юго-западной ячейки.
    pub stretch: bool,
}
#[derive(Default)]
pub struct Maps {
    pub open: bool,
    pub world: Option<Key>,
    /// Запад, юг, восток, север.
    pub edge: [i32; 4],
    pub map: Option<Relief>,
    was: Option<Relief>,
    sea: f32,
    work: Option<Work>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    pub hand: Hand,
    pub radius: f32,
    pub power: f32,
    pub falloff: f32,
    pub level: f32,
    pub noise: Noise,
    pub erosion: Erosion,
    pub lay: Lay,
    pub picked: Option<Area>,
    pub import: Option<Import>,
    /// Середина вида в точках карты и сколько точек экрана на одну точку земли.
    mid: [f32; 2],
    zoom: f32,
    shot: Option<(u64, egui::TextureHandle)>,
    turn: u64,
    /// Идёт мазок: карта до него и что он успел задеть.
    stroke: Option<(Vec<f32>, Area)>,
    from: Option<[f32; 2]>,
    pub said: Option<(String, bool)>,
    /// Указатель над картой: отмена относится к ней, а не к плагину.
    over: bool,
}
const MEMORY: usize = 256 << 20;

fn joined(a: Area, b: Area) -> Area {
    if a.is_empty() { return b }
    if b.is_empty() { return a }
    Area { x: (a.x.0.min(b.x.0), a.x.1.max(b.x.1)), y: (a.y.0.min(b.y.0), a.y.1.max(b.y.1)) }
}
fn cut(h: &[f32], wide: usize, a: Area) -> Vec<f32> {
    (a.y.0..a.y.1).flat_map(|y| h[y * wide + a.x.0..y * wide + a.x.1].iter().copied()).collect()
}
/// Цвет высоты: синий под водой, дальше зелёный, песочный, серый и белый.
fn tint(h: f32, sea: f32, lo: f32, hi: f32) -> [f32; 3] {
    let ramp = |t: f32, c: &[[f32; 3]]| { let x = t.clamp(0.0, 1.0) * (c.len() - 1) as f32; let i = (x as usize).min(c.len() - 2); std::array::from_fn(|k| c[i][k] + (c[i + 1][k] - c[i][k]) * (x - i as f32)) };
    if h < sea { return ramp((sea - h) / (sea - lo).max(1.0), &[[0.30, 0.52, 0.62], [0.12, 0.25, 0.42], [0.05, 0.10, 0.22]]) }
    ramp((h - sea) / (hi - sea).max(1.0), &[[0.36, 0.47, 0.27], [0.48, 0.53, 0.33], [0.60, 0.55, 0.42], [0.56, 0.52, 0.48], [0.72, 0.72, 0.74], [0.95, 0.95, 0.97]])
}
/// Картинка вида: север сверху, свет с северо-запада.
fn paint(r: &Relief, sea: f32, mid: [f32; 2], zoom: f32, size: [usize; 2]) -> egui::ColorImage {
    let (lo, hi) = r.span();
    let step = 1.0 / zoom;
    let at = |x: f32, y: f32| -> f32 {
        let (x, y) = (x.clamp(0.0, (r.wide - 1) as f32), y.clamp(0.0, (r.tall - 1) as f32));
        let (i, j) = ((x as usize).min(r.wide - 2), (y as usize).min(r.tall - 2));
        let (u, v) = (x - i as f32, y - j as f32);
        (r.at(i, j) * (1.0 - u) + r.at(i + 1, j) * u) * (1.0 - v) + (r.at(i, j + 1) * (1.0 - u) + r.at(i + 1, j + 1) * u) * v
    };
    let mut px = vec![0u8; size[0] * size[1] * 4];
    px.par_chunks_mut(size[0] * 4).enumerate().for_each(|(row, line)| {
        let y = mid[1] + (size[1] as f32 / 2.0 - row as f32 - 0.5) * step;
        for (col, p) in line.chunks_exact_mut(4).enumerate() {
            let x = mid[0] + (col as f32 + 0.5 - size[0] as f32 / 2.0) * step;
            if x < 0.0 || y < 0.0 || x > (r.wide - 1) as f32 || y > (r.tall - 1) as f32 { p.copy_from_slice(&[18, 18, 18, 255]); continue }
            let h = at(x, y);
            let d = step.max(1.0);
            // Наклон усилен: у настоящих склонов он небольшой, и рельеф был бы не виден.
            let (dx, dy) = ((at(x + d, y) - at(x - d, y)) / (2.0 * d * STEP), (at(x, y + d) - at(x, y - d)) / (2.0 * d * STEP));
            let n = 1.0 / (1.0 + 6.25 * (dx * dx + dy * dy)).sqrt();
            let light = (n * (0.75 + 2.5 * (dx * 0.47 - dy * 0.47))).clamp(0.15, 1.3);
            let c = tint(h, sea, lo, hi);
            let cell = (y as usize / DOTS as usize).min((r.block.size().1 - 1) as usize) * r.block.size().0 as usize + (x as usize / DOTS as usize).min((r.block.size().0 - 1) as usize);
            // Земли здесь ещё нет: такое место бледнее.
            let k = if r.real[cell] { 1.0 } else { 0.55 };
            for i in 0..3 { p[i] = (c[i] * light * k * 255.0).clamp(0.0, 255.0) as u8 }
            p[3] = 255;
        }
    });
    egui::ColorImage::from_rgba_unmultiplied(size, &px)
}

impl Maps {
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }
    pub fn block(&self) -> Block {
        let [w, s, e, n] = self.edge;
        Block::new((w, s), (e, n))
    }
    fn touched(&mut self) {
        self.turn += 1;
    }
    fn remember(&mut self, a: Area, old: Vec<f32>) {
        self.undo.push(Step { a, h: old });
        self.redo.clear();
        while self.undo.len() > 1 && self.undo.iter().map(|s| s.h.len() * 4).sum::<usize>() > MEMORY { self.undo.remove(0); }
        self.touched();
    }
    fn swap(&mut self, back: bool) {
        let from = if back { &mut self.undo } else { &mut self.redo };
        let (Some(s), Some(m)) = (from.pop(), &mut self.map) else { return };
        let now = Step { a: s.a, h: cut(&m.h, m.wide, s.a) };
        for (j, y) in (s.a.y.0..s.a.y.1).enumerate() {
            let n = s.a.x.1 - s.a.x.0;
            m.h[y * m.wide + s.a.x.0..y * m.wide + s.a.x.1].copy_from_slice(&s.h[j * n..(j + 1) * n]);
        }
        if back { self.redo.push(now) } else { self.undo.push(now) }
        self.touched();
    }
    /// Где действует команда: выделенный участок или вся карта.
    pub fn area(&self) -> Option<Area> {
        let m = self.map.as_ref()?;
        Some(self.picked.unwrap_or(Area::of(m)))
    }
    /// Ячейки, где карта отличается от прочитанной.
    pub fn changed(&self) -> usize {
        match (&self.map, &self.was) {
            (Some(m), Some(w)) if m.block == w.block => m.block.grids().collect::<Vec<_>>().par_iter().filter(|g| m.cell(**g) != w.cell(**g)).count(),
            _ => 0,
        }
    }
    /// Мазок кистью в точке карты; `dt` — сколько секунд он длится.
    fn dab(&mut self, at: [f32; 2], dt: f32) {
        let (hand, r, k, fall, level, noise) = (self.hand, self.radius / STEP, self.power, self.falloff, self.level, self.noise);
        let Some(m) = &mut self.map else { return };
        if self.stroke.is_none() { self.stroke = Some((m.h.clone(), Area { x: (0, 0), y: (0, 0) })) }
        let speed = k * dt * 60.0;
        let (lo, wide, tall) = (m.block.lo, m.wide, m.tall);
        let near = (hand == Hand::Smooth).then(|| m.h.clone());
        let a = m.brush(at, r, fall, |x, y, h, f| match hand {
            Hand::Raise => h + 24.0 * speed * f,
            Hand::Lower => h - 24.0 * speed * f,
            Hand::Level => h + (level - h) * (f * speed * 0.15).min(1.0),
            Hand::Noise => h + noise.at([(lo.0 * DOTS + x as i32) as f32 * STEP, (lo.1 * DOTS + y as i32) as f32 * STEP]) * f * speed * 0.01,
            Hand::Smooth => {
                let old = near.as_ref().unwrap();
                let (mut s, mut n) = (0.0, 0.0);
                for j in y.saturating_sub(2)..(y + 3).min(tall) { for i in x.saturating_sub(2)..(x + 3).min(wide) { s += old[j * wide + i]; n += 1.0; } }
                h + (s / n - h) * (f * speed * 0.5).min(1.0)
            }
            Hand::Select => h,
        });
        if let Some(s) = &mut self.stroke { s.1 = joined(s.1, a) }
        self.touched();
    }
    /// Отменить или повторить правку самой карты. `false` — отменять нужно в плагине.
    pub(super) fn step(&mut self, back: bool) -> bool {
        let mine = self.open && self.over && self.work.is_none() && self.map.is_some();
        if mine { self.swap(back) }
        mine
    }
    fn end_stroke(&mut self) {
        let (Some((old, a)), Some(m)) = (self.stroke.take(), &self.map) else { return };
        if !a.is_empty() { let h = cut(&old, m.wide, a); self.remember(a, h) }
    }
}

impl Editor {
    pub fn open_relief(&mut self) {
        let m = &mut self.maps;
        m.open = true;
        if m.radius == 0.0 { (m.radius, m.power, m.falloff, m.zoom) = (4096.0, 0.5, 1.0, 1.0) }
        if m.world.is_none() {
            if let Some(w) = self.likely_world() { self.relief_world(w) }
        }
    }
    /// Выбрать мир: прямоугольник ставится по его ячейкам.
    pub fn relief_world(&mut self, w: Key) {
        let b = self.s.world_block(w).unwrap_or(Block::new((-8, -8), (7, 7)));
        let m = &mut self.maps;
        (m.world, m.edge) = (Some(w), [b.lo.0, b.lo.1, b.hi.0, b.hi.1]);
        self.read_relief();
    }
    pub fn read_relief(&mut self) {
        let (Some(w), b) = (self.maps.world, self.maps.block()) else { return };
        let s = self.s.share();
        self.relief_job(t!("Чтение земли"), move |_, _| Ok(Out::Read(s.relief(w, &b)?, s.sea(w))));
    }
    fn relief_job(&mut self, what: &'static str, f: impl FnOnce(&AtomicBool, &AtomicU32) -> anyhow::Result<Out> + Send + 'static) {
        let (stop, part): (Arc<AtomicBool>, Arc<AtomicU32>) = Default::default();
        let (a, b) = (stop.clone(), part.clone());
        self.maps.said = None;
        self.maps.work = Some(Work { what, stop, part, job: Job::spawn(&self.work.ctx, move || f(&a, &b)) });
    }
    /// Изменить карту в фоне; `f` получает участок.
    fn relief_edit(&mut self, what: &'static str, f: impl FnOnce(&mut Relief, Area, &(dyn Fn(f32) -> bool + Sync)) -> anyhow::Result<String> + Send + 'static) {
        let (Some(mut m), Some(a)) = (self.maps.map.clone(), self.maps.area()) else { return };
        self.relief_job(what, move |stop, part| {
            let said = f(&mut m, a, &|p| { part.store((p * 1000.0) as u32, Relaxed); !stop.load(Relaxed) })?;
            Ok(if stop.load(Relaxed) { Out::Stopped } else { Out::New(m, said) })
        });
    }
    pub fn relief_noise(&mut self, replace: bool) {
        let n = self.maps.noise;
        self.relief_edit(t!("Шум"), move |m, a, _| { m.add_noise(a, &n, 1.0, replace); Ok(String::new()) });
    }
    pub fn relief_erode(&mut self) {
        let e = self.maps.erosion;
        self.relief_edit(t!("Размыв"), move |m, a, tick| { m.erode(a, &e, tick); Ok(String::new()) });
    }
    fn relief_smooth(&mut self) {
        self.relief_edit(t!("Сглаживание"), |m, a, _| { for _ in 0..4 { m.smooth(a, 0.7) } Ok(String::new()) });
    }
    fn relief_scale(&mut self, times: f32, plus: f32) {
        self.relief_edit(t!("Высоты"), move |m, a, _| {
            let w = m.wide;
            for y in a.y.0..a.y.1.min(m.tall) { for h in &mut m.h[y * w + a.x.0..y * w + a.x.1.min(w)] { *h = *h * times + plus } }
            Ok(String::new())
        });
    }
    /// Открыть файл карты: дальше его высоты и место можно поправить.
    pub fn load_chart(&mut self, path: &Path) {
        let l = Legend::beside(path);
        let guess = self.maps.map.as_ref().map(|m| (m.wide, m.tall));
        let r = Chart::read(path, l.as_ref().map(|l| l.size)).or_else(|e| Chart::read(path, guess).map_err(|_| e));
        match r {
            Ok(c) => {
                // Свою выгрузку можно вернуть туда же, откуда она взята.
                if let Some(l) = &l {
                    self.maps.edge = [l.block.lo.0, l.block.lo.1, l.block.hi.0, l.block.hi.1];
                    if self.maps.map.as_ref().is_none_or(|m| m.block != l.block) { self.read_relief() }
                }
                let (lo, hi) = c.span();
                // Дробные числа — уже высоты, если только это не доли от нуля до единицы.
                let own = c.float && !(lo >= 0.0 && hi <= 1.0);
                let tune = Tune { black: l.as_ref().map_or(if own { 0.0 } else { -4000.0 }, |l| l.black), white: l.as_ref().map_or(if own { 1.0 } else { 16_000.0 }, |l| l.white), flip: false };
                self.maps.import = Some(Import { path: path.into(), chart: Arc::new(c), tune, stretch: true });
            }
            Err(e) => self.maps.said = Some((format!("{e:#}"), true)),
        }
    }
    /// Разложить открытый файл на карту.
    pub fn apply_chart(&mut self) {
        let Some(i) = self.maps.import.take() else { return };
        // Файл пришёл целиком: землю под ним создаём всю.
        self.maps.lay.all = true;
        let name = i.path.file_name().unwrap_or_default().to_string_lossy().to_string();
        self.relief_edit(t!("Карта из файла"), move |m, _, _| {
            if i.stretch { i.chart.fill(m, &i.tune) } else {
                let (w, t) = (i.chart.wide, i.chart.tall);
                for y in 0..m.tall.min(t) {
                    let j = if i.tune.flip { y } else { t - 1 - y };
                    for x in 0..m.wide.min(w) { m.h[y * m.wide + x] = i.tune.black + i.chart.v[j * w + x] * (i.tune.white - i.tune.black) }
                }
            }
            Ok(tf!("Высоты взяты из {name}"))
        });
    }
    pub fn save_chart(&mut self, path: &Path) {
        let Some(m) = &self.maps.map else { return };
        let world = self.maps.world.and_then(|w| self.s.row(w)).map_or(String::new(), |r| r.edid.to_string());
        self.maps.said = Some(match Chart::write(path, m, &world) {
            Ok(l) => (tf!("Карта {} × {} записана: {}. Чёрный — {:.0}, белый — {:.0}", l.size.0, l.size.1, path.display(), l.black, l.white), false),
            Err(e) => (format!("{e:#}"), true),
        });
    }
    /// Записать карту в плагин одной отменой.
    pub fn lay_map(&mut self) {
        let (Some(w), Some(m), was, how) = (self.maps.world, self.maps.map.clone(), self.maps.was.clone(), self.maps.lay) else { return };
        self.run(t!("Карта высот"), usize::MAX, move |s| s.lay_relief(w, &m, was.as_ref(), how), |e, r| {
            let text = |l: &Laid| {
                if l.cells == 0 { return t!("Карта не отличается от земли мира").to_string() }
                let mut t = tf!("Земля записана: ячеек {}, из них новых {}. Отмена — Ctrl+Z", l.cells, l.new);
                if l.cut > 0 { t += &tf!(". Слишком крутых точек опущено: {}", l.cut) }
                t + t!(". Навмеш, наибольшие высоты и дальняя земля остались прежними: обновите их")
            };
            if let Some(l) = e.done(r, |l| Some(text(l))) {
                e.maps.said = Some((text(&l), false));
                // Края подведены к соседям, высоты округлены: дальше правится то, что записано.
                e.read_relief();
            }
        });
    }
    fn poll_relief(&mut self, ctx: &egui::Context) {
        let Some(w) = self.maps.work.take() else { return };
        let m = &mut self.maps;
        match w.job.poll() {
            Poll::Wait => {
                m.work = Some(w);
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            Poll::Dead => m.said = Some((t!("Работа прервалась, подробности в crash.log").into(), true)),
            Poll::Ready(Err(e)) => m.said = Some((format!("{e:#}"), true)),
            Poll::Ready(Ok(Out::Stopped)) => m.said = Some((t!("Остановлено, карта прежняя").into(), false)),
            Poll::Ready(Ok(Out::Read(r, sea))) => {
                let same = m.map.as_ref().is_some_and(|o| o.block == r.block);
                if !same {
                    m.mid = [r.wide as f32 / 2.0, r.tall as f32 / 2.0];
                    m.zoom = 0.0;
                    m.picked = None;
                }
                (m.undo, m.redo) = (vec![], vec![]);
                m.sea = sea;
                (m.was, m.map) = (Some(r.clone()), Some(r));
                m.touched();
            }
            Poll::Ready(Ok(Out::New(r, said))) => {
                if let Some(old) = m.map.replace(r) { m.remember(Area::of(&old), old.h) }
                if !said.is_empty() { m.said = Some((said, false)) }
            }
        }
    }

    pub(super) fn relief_window(&mut self, ctx: &egui::Context) {
        self.poll_relief(ctx);
        if !self.maps.open { return }
        let worlds = self.world_names();
        let (mut open, mut act): (bool, Option<fn(&mut Editor)>) = (true, None);
        let mut world = None;
        let (room, editing) = (ctx.content_rect(), self.editing());
        egui::Window::new(t!("Карта высот")).id(egui::Id::unique("relief")).open(&mut open).collapsible(true).default_size([room.width().min(1240.0) - 40.0, room.height().min(860.0) - 60.0]).default_pos(room.min + egui::vec2(20.0, 30.0)).show(ctx, |ui| {
            let m = &mut self.maps;
            let idle = m.work.is_none() && !editing;
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Мир"));
                let name = m.world.and_then(|w| worlds.iter().find(|x| x.1 == w)).map_or(t!("выберите").to_string(), |w| w.0.clone());
                named(egui::ComboBox::from_id_salt("relief world").width(200.0).selected_text(name).show_ui(ui, |ui| for (n, k, mine) in &worlds {
                    if ui.selectable_label(m.world == Some(*k), if *mine { RichText::new(n).color(ACCENT) } else { RichText::new(n) }).clicked() { world = Some(*k) }
                }).response, t!("Мир карты высот"));
                ui.label(t!("Ячейки: X"));
                for (i, n) in [(0, t!("Запад")), (2, t!("Восток"))] { named(ui.add(egui::DragValue::new(&mut m.edge[i]).range(-128..=127)), n).on_hover_text(n); }
                ui.label("Y");
                for (i, n) in [(1, t!("Юг")), (3, t!("Север"))] { named(ui.add(egui::DragValue::new(&mut m.edge[i]).range(-128..=127)), n).on_hover_text(n); }
                if ui.add_enabled(idle && m.world.is_some(), egui::Button::new(t!("Прочитать"))).on_hover_text(t!("Взять землю этого прямоугольника. Несохранённая карта пропадёт")).clicked() { act = Some(Editor::read_relief) }
                ui.separator();
                if ui.add_enabled(idle && m.map.is_some(), egui::Button::new(t!("Из файла…"))).on_hover_text(t!("PNG, TIFF или RAW: 8, 16 или 32 бита")).clicked() {
                    act = Some(|e| if let Some(p) = rfd::FileDialog::new().add_filter(t!("Карта высот"), &["png", "tif", "tiff", "raw", "r16", "r32"]).pick_file() { e.load_chart(&p) });
                }
                if ui.add_enabled(m.map.is_some(), egui::Button::new(t!("В файл…"))).on_hover_text(t!("Рядом появится .txt: какой высоте отвечают чёрный и белый")).clicked() {
                    act = Some(|e| {
                        let name = e.maps.world.and_then(|w| e.s.row(w)).map_or("heightmap".into(), |r| r.edid.to_string());
                        if let Some(p) = rfd::FileDialog::new().set_file_name(format!("{name}.png")).add_filter("PNG 16", &["png"]).add_filter("TIFF 16", &["tif"]).add_filter("RAW 16", &["raw", "r16"]).add_filter("RAW f32", &["r32"]).save_file() { e.save_chart(&p) }
                    });
                }
                ui.separator();
                if ui.add_enabled(idle && !m.undo.is_empty(), egui::Button::new("↶")).on_hover_text(t!("Отменить на карте")).clicked() { m.swap(true) }
                if ui.add_enabled(idle && !m.redo.is_empty(), egui::Button::new("↷")).on_hover_text(t!("Повторить на карте")).clicked() { m.swap(false) }
                if ui.add_enabled(idle && m.map.is_some(), egui::Button::new(RichText::new(t!("Записать в плагин")).strong())).on_hover_text(t!("Одной отменой. Текстуры и цвета земли не меняются")).clicked() { act = Some(Editor::lay_map) }
            });
            if let Some(w) = &m.work {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(w.what);
                    let p = w.part.load(Relaxed);
                    if p > 0 { ui.add(egui::ProgressBar::new(p as f32 / 1000.0).desired_width(200.0)); }
                    if ui.button(t!("Остановить")).clicked() { w.stop.store(true, Relaxed) }
                });
            } else if let Some((t, bad)) = &m.said { ui.colored_label(if *bad { ERR } else { OKC }, t); }
            ui.separator();
            egui::Panel::left("relief tools").resizable(false).exact_size(264.0).show(ui, |ui| egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| { if let Some(f) = tools(ui, m, idle) { act = Some(f) } }));
            canvas(ui, m, idle);
        });
        self.maps.open = open;
        if let Some(w) = world { self.relief_world(w) }
        if let Some(f) = act { f(self) }
    }
    /// Миры по именам; правленные активным плагином — первыми.
    pub(super) fn world_names(&mut self) -> Vec<(String, Key, bool)> {
        self.lod_worlds()
    }
}
fn row(ui: &mut Ui, t: &str, w: impl egui::Widget) {
    ui.label(t);
    named(ui.add(w), t);
    ui.end_row();
}
fn tools(ui: &mut Ui, m: &mut Maps, idle: bool) -> Option<fn(&mut Editor)> {
    let mut act: Option<fn(&mut Editor)> = None;
    if let Some(i) = &mut m.import {
        ui.strong(i.path.file_name().unwrap_or_default().to_string_lossy().to_string());
        ui.weak(tf!("{} × {} точек", i.chart.wide, i.chart.tall));
        egui::Grid::new("import").num_columns(2).show(ui, |ui| {
            row(ui, if i.chart.float { t!("Высота нуля") } else { t!("Высота чёрного") }, egui::DragValue::new(&mut i.tune.black).speed(16.0));
            row(ui, if i.chart.float { t!("Высота единицы") } else { t!("Высота белого") }, egui::DragValue::new(&mut i.tune.white).speed(16.0));
        });
        ui.checkbox(&mut i.stretch, t!("Растянуть на весь прямоугольник")).on_hover_text(t!("Без галочки точка файла ложится в точку земли, начиная с юго-запада. На ячейку нужно 32 точки"));
        ui.checkbox(&mut i.tune.flip, t!("Верх файла — юг"));
        ui.horizontal(|ui| {
            if ui.add_enabled(idle, egui::Button::new(t!("Взять эти высоты"))).clicked() { act = Some(Editor::apply_chart) }
            if ui.button(t!("Отмена")).clicked() { act = Some(|e| e.maps.import = None) }
        });
        ui.separator();
    }
    ui.strong(t!("Кисть"));
    ui.horizontal_wrapped(|ui| for h in Hand::ALL { ui.selectable_value(&mut m.hand, h, h.title()); });
    egui::Grid::new("brush").num_columns(2).show(ui, |ui| {
        row(ui, t!("Радиус"), egui::Slider::new(&mut m.radius, 256.0..=65_536.0).logarithmic(true).max_decimals(0));
        row(ui, t!("Сила"), egui::Slider::new(&mut m.power, 0.05..=2.0).max_decimals(2));
        row(ui, t!("Мягкость края"), egui::Slider::new(&mut m.falloff, 0.0..=1.0).max_decimals(2));
        if m.hand == Hand::Level { row(ui, t!("Высота"), egui::DragValue::new(&mut m.level).speed(16.0)) }
    });
    if let Some(a) = m.picked {
        ui.horizontal(|ui| {
            ui.label(tf!("Участок {} × {} точек", a.x.1 - a.x.0, a.y.1 - a.y.0));
            if ui.button(t!("Снять")).clicked() { m.picked = None }
        });
    } else {
        ui.weak(t!("Команды ниже действуют на всю карту. Участок выделяется кистью «Выделить участок»."));
    }
    ui.separator();
    ui.strong(t!("Шум"));
    let n = &mut m.noise;
    ui.horizontal(|ui| for (g, t) in [(Grain::Hills, t!("Холмы")), (Grain::Ridges, t!("Хребты")), (Grain::Mounds, t!("Бугры"))] { ui.selectable_value(&mut n.grain, g, t); });
    egui::Grid::new("noise").num_columns(2).show(ui, |ui| {
        row(ui, t!("Размер форм"), egui::Slider::new(&mut n.size, 1000.0..=400_000.0).logarithmic(true).max_decimals(0));
        row(ui, t!("Размах высот"), egui::Slider::new(&mut n.amplitude, 50.0..=40_000.0).logarithmic(true).max_decimals(0));
        row(ui, t!("Основа"), egui::DragValue::new(&mut n.base).speed(16.0));
        row(ui, t!("Подробность"), egui::Slider::new(&mut n.octaves, 1..=12));
        row(ui, t!("Шероховатость"), egui::Slider::new(&mut n.persistence, 0.05..=0.95).max_decimals(2));
        row(ui, t!("Изгиб"), egui::Slider::new(&mut n.warp, 0.0..=2.0).max_decimals(2));
        row(ui, t!("Посев"), egui::DragValue::new(&mut n.seed));
    });
    ui.horizontal(|ui| {
        if ui.button(t!("Новый посев")).clicked() { n.seed = n.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223) }
        if ui.add_enabled(idle, egui::Button::new(t!("Прибавить"))).on_hover_text(t!("Шум ложится поверх земли")).clicked() { act = Some(|e| e.relief_noise(false)) }
        if ui.add_enabled(idle, egui::Button::new(t!("Заменить"))).on_hover_text(t!("Земля становится шумом")).clicked() { act = Some(|e| e.relief_noise(true)) }
    });
    ui.separator();
    ui.strong(t!("Размыв"));
    let e = &mut m.erosion;
    egui::Grid::new("erosion").num_columns(2).show(ui, |ui| {
        row(ui, t!("Дождь"), egui::Slider::new(&mut e.iterations, 5..=400));
        row(ui, t!("Унос земли"), egui::Slider::new(&mut e.rate, 0.0..=1.0).max_decimals(2));
        row(ui, t!("Осадок"), egui::Slider::new(&mut e.sediment, 0.0..=1.0).max_decimals(2));
        row(ui, t!("Осыпь круче"), egui::Slider::new(&mut e.slope, 20.0..=90.0).max_decimals(0).suffix("°"));
    });
    ui.horizontal(|ui| {
        if ui.add_enabled(idle, egui::Button::new(t!("Размыть"))).clicked() { act = Some(Editor::relief_erode) }
        if ui.add_enabled(idle, egui::Button::new(t!("Сгладить всё"))).clicked() { act = Some(Editor::relief_smooth) }
    });
    ui.separator();
    ui.strong(t!("Высоты целиком"));
    let id = egui::Id::unique("relief scale");
    let (mut times, mut plus): (f32, f32) = ui.data(|d| d.get_temp(id)).unwrap_or((1.0, 0.0));
    ui.horizontal(|ui| {
        ui.label("×");
        named(ui.add(egui::DragValue::new(&mut times).range(0.0..=20.0).speed(0.01).max_decimals(2)), t!("Во сколько раз"));
        ui.label("+");
        named(ui.add(egui::DragValue::new(&mut plus).speed(16.0).max_decimals(0)), t!("На сколько"));
        if ui.add_enabled(idle, egui::Button::new(t!("Применить"))).clicked() { act = Some(|e| { let id = egui::Id::unique("relief scale"); let v = e.work.ctx.as_ref().and_then(|c| c.data(|d| d.get_temp::<(f32, f32)>(id))).unwrap_or((1.0, 0.0)); e.relief_scale(v.0, v.1) }) }
    });
    ui.data_mut(|d| d.insert_temp(id, (times, plus)));
    ui.separator();
    ui.strong(t!("Запись"));
    ui.checkbox(&mut m.lay.create, t!("Создавать землю, где её нет"));
    ui.add_enabled(m.lay.create, egui::Checkbox::new(&mut m.lay.all, t!("Во всём прямоугольнике"))).on_hover_text(t!("Иначе — только там, где карта изменилась"));
    ui.checkbox(&mut m.lay.lean, t!("Подвести края к соседней земле")).on_hover_text(t!("Без этого на границе прямоугольника земля соседей поднимется или опустится до карты"));
    act.filter(|_| m.map.is_some())
}
fn canvas(ui: &mut Ui, m: &mut Maps, idle: bool) {
    let size = ui.available_size().max(egui::vec2(120.0, 120.0));
    let foot = 22.0;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(size.x, size.y - foot), egui::Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Карта мира")));
    let Some(map) = &m.map else {
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t!("Выберите мир"), egui::FontId::proportional(14.0), ui.visuals().weak_text_color());
        return;
    };
    if m.zoom <= 0.0 { m.zoom = (rect.width() / map.wide as f32).min(rect.height() / map.tall as f32) * 0.96 }
    let (wide, tall, block) = (map.wide as f32, map.tall as f32, map.block);
    let to = |m: &Maps, p: egui::Pos2| [m.mid[0] + (p.x - rect.center().x) / m.zoom, m.mid[1] - (p.y - rect.center().y) / m.zoom];
    let (wheel, delta, dt, space, primary) = ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.delta(), i.stable_dt.min(0.05), i.key_down(K::Space), i.pointer.primary_down()));
    if let Some(p) = r.hover_pos() {
        if wheel != 0.0 {
            // Точка под указателем остаётся под ним.
            let was = to(m, p);
            m.zoom = (m.zoom * (wheel * 0.004).exp()).clamp(0.02, 40.0);
            let now = to(m, p);
            (0..2).for_each(|i| m.mid[i] += was[i] - now[i]);
        }
    }
    let pan = r.dragged_by(egui::PointerButton::Middle) || r.dragged_by(egui::PointerButton::Secondary) || (space && r.dragged_by(egui::PointerButton::Primary));
    if pan { m.mid = [m.mid[0] - delta.x / m.zoom, m.mid[1] + delta.y / m.zoom] }
    m.mid = [m.mid[0].clamp(0.0, wide), m.mid[1].clamp(0.0, tall)];
    let at = r.interact_pointer_pos().or(r.hover_pos()).map(|p| to(m, p));
    if let (Some(p), true, false) = (at, idle, pan) {
        if m.hand == Hand::Select {
            if r.drag_started_by(egui::PointerButton::Primary) { m.from = Some(p) }
            if let Some(f) = m.from.filter(|_| r.dragged_by(egui::PointerButton::Primary)) {
                let end = |i: usize, n: f32| (f[i].min(p[i]).round().clamp(0.0, n) as usize, f[i].max(p[i]).round().clamp(0.0, n) as usize);
                let a = Area { x: end(0, wide), y: end(1, tall) };
                m.picked = (!a.is_empty()).then_some(a);
            }
        } else if r.is_pointer_button_down_on() && primary {
            m.dab(p, dt.max(1.0 / 120.0));
            ui.ctx().request_repaint();
        }
    }
    if m.stroke.is_some() && !primary { m.end_stroke() }
    m.over = r.contains_pointer();
    let map = m.map.as_ref().unwrap();
    let px = ui.ctx().pixels_per_point().min(2.0);
    let shot = [((rect.width() * px) as usize).clamp(16, 4096), ((rect.height() * px) as usize).clamp(16, 4096)];
    let stamp = [m.turn, m.mid[0].to_bits() as u64, m.mid[1].to_bits() as u64, m.zoom.to_bits() as u64, shot[0] as u64, shot[1] as u64, m.sea.to_bits() as u64].iter().fold(7u64, |a, x| (a ^ x).wrapping_mul(0x100_0000_01B3).rotate_left(17));
    if m.shot.as_ref().is_none_or(|s| s.0 != stamp) {
        let img = paint(map, m.sea, m.mid, m.zoom * px, shot);
        match &mut m.shot {
            Some((s, t)) => { *s = stamp; t.set(img, Default::default()) }
            None => m.shot = Some((stamp, ui.ctx().load_texture("relief", img, Default::default()))),
        }
    }
    let p = ui.painter_at(rect);
    p.image(m.shot.as_ref().unwrap().1.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    let on = |x: f32, y: f32| rect.center() + egui::vec2((x - m.mid[0]) * m.zoom, (m.mid[1] - y) * m.zoom);
    // Сетка ячеек; издалека — каждая четвёртая, восьмая и так далее.
    let mut every = 1;
    while DOTS as f32 * m.zoom * (every as f32) < 28.0 { every *= 2 }
    let line = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(36));
    let bold = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 220, 120, 110));
    for (lo, hi, up) in [(block.lo.0, block.hi.0 + 1, true), (block.lo.1, block.hi.1 + 1, false)] {
        for c in (lo..=hi).filter(|c| c % every == 0) {
            let v = ((c - lo) * DOTS) as f32;
            let s = if c == 0 { bold } else { line };
            if up { p.line_segment([on(v, 0.0), on(v, tall - 1.0)], s); } else { p.line_segment([on(0.0, v), on(wide - 1.0, v)], s); }
        }
    }
    if let Some(a) = m.picked {
        p.rect_stroke(egui::Rect::from_two_pos(on(a.x.0 as f32, a.y.0 as f32), on(a.x.1 as f32, a.y.1 as f32)), 0.0, egui::Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
    }
    let mut foot = tf!("Высоты от {:.0} до {:.0}", map.span().0, map.span().1);
    if let Some(q) = at.filter(|q| q[0] >= 0.0 && q[1] >= 0.0 && q[0] < wide && q[1] < tall) {
        if m.hand != Hand::Select { p.circle_stroke(on(q[0], q[1]), m.radius / STEP * m.zoom, egui::Stroke::new(1.0, egui::Color32::from_white_alpha(160))); }
        let d = map.world(q[0] as usize, q[1] as usize);
        foot = tf!("Ячейка {}, {} · место {:.0}, {:.0} · высота {:.0} · {foot}", d.0.div_euclid(DOTS), d.1.div_euclid(DOTS), q[0] * STEP + (block.lo.0 * DOTS) as f32 * STEP, q[1] * STEP + (block.lo.1 * DOTS) as f32 * STEP, map.at(q[0] as usize, q[1] as usize));
        // Alt+щелчок берёт высоту под указателем.
        if r.clicked() && ui.input(|i| i.modifiers.alt) { m.level = map.at(q[0] as usize, q[1] as usize) }
    }
    ui.weak(foot + t!(" · колесо — ближе, правая кнопка — двигать, Alt+щелчок — взять высоту"));
}
