//! Меню «Проверить»: отчёты, которые в CK разбросаны по меню File, View и Gameplay. Каждый — таблица, строка ведёт к записи.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::reports::{Report, Scope};
use fk_core::stage::Area;
use fk_model::assets::Assets;
use fk_model::census::{self, Stale};
use fk_model::making::Course;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Check {
    #[default]
    Missing,
    Cells,
    All,
    Stale,
    Sizes,
    Load,
    Spare,
    Locks,
    Spawns,
    Whole,
    Tones,
    Conditions,
    Navs,
    Rooms,
    Water,
    /// Несвязанные навмеши ячеек, выбранных в окне «Большой мир».
    Loose,
    /// Предметы дальней земли мира, выбранного в её окне.
    Far,
}
impl Check {
    pub const ALL: [Check; 15] = [Check::Missing, Check::Cells, Check::Whole, Check::Navs, Check::Rooms, Check::Water, Check::All, Check::Stale, Check::Sizes, Check::Load, Check::Spare, Check::Tones, Check::Locks, Check::Spawns, Check::Conditions];
    pub fn title(self) -> &'static str {
        match self {
            Check::Missing => t!("Пропавшие модели, значки и текстуры"),
            Check::Cells => t!("Ошибки в ячейках"),
            Check::All => t!("Все загруженные плагины"),
            Check::Stale => t!("Устаревшие габариты и списки текстур"),
            Check::Sizes => t!("Размеры моделей"),
            Check::Load => t!("Нагрузка открытой ячейки"),
            Check::Spare => t!("Лишнее в архиве мода"),
            Check::Locks => t!("Все замки"),
            Check::Spawns => t!("Кто появится в зонах"),
            Check::Whole => t!("Загрузить каждую ячейку"),
            Check::Tones => t!("Тон кожи лица и тела"),
            Check::Conditions => t!("Состояние вещей"),
            Check::Navs => t!("Навмеши"),
            Check::Rooms => t!("Комнаты и порталы"),
            Check::Water => t!("Стыки воды"),
            Check::Loose => t!("Навмеши, которые не связаны"),
            Check::Far => t!("Предметы дальней земли"),
        }
    }
    fn about(self) -> &'static str {
        match self {
            Check::Missing => t!("Файлов нет ни в папке Data, ни в архивах загруженных плагинов"),
            Check::Cells => t!("Двойники на одном месте, двери в никуда, объекты без основы или не в своей клетке"),
            Check::All => t!("Битые ссылки и неподходящие типы в каждом плагине, а не только в активном"),
            Check::Stale => t!("Модель сменили, а запись помнит прежнюю: предмет может пропадать у края экрана"),
            Check::Sizes => t!("Самые тяжёлые модели сверху"),
            Check::Load => t!("Сколько в ячейке треугольников и вызовов рисования. Снаружи считаются загруженные клетки"),
            Check::Spare => t!("Файлы, которые не нужны ни записям мода, ни его моделям, ни скриптам"),
            Check::Locks => t!("Двери и сундуки с замками, их сложность и ключи"),
            Check::Spawns => t!("NPC по зонам столкновений и их уровни для игрока этого уровня"),
            Check::Whole => t!("Прочитать модели, навмеш и объекты всех ячеек по очереди"),
            Check::Tones => t!("NPC, у которых тело другого цвета, чем лицо"),
            Check::Rooms => t!("Прилегают ли порталы к стенам комнат, не входят ли комнаты одна в другую и во все ли ведёт портал"),
            Check::Water => t!("Ступени и обрывы воды на границах ячеек, наклонённая и мерцающая вода"),
            Check::Navs => t!("Все навмеши: размер, куски, соседи, двери, укрытия и ошибки"),
            Check::Far => t!("Сколько треугольников добавляет каждый предмет дальней земле. Мир выбран в окне «Дальняя земля (LOD)»"),
            Check::Loose => t!("Стороны на границах ячеек и двери, которые нужно связать. Ячейки выбраны в окне «Большой мир»"),
            Check::Conditions => t!("У каких вещей в сундуках, списках и у NPC записано состояние в процентах"),
        }
    }
    /// Есть ли разница, чьи записи смотреть.
    fn scoped(self) -> bool {
        matches!(self, Check::Missing | Check::Cells | Check::Stale | Check::Sizes | Check::Locks | Check::Whole | Check::Tones | Check::Conditions | Check::Navs | Check::Rooms | Check::Water)
    }
    pub(super) fn fits(self, e: &Editor) -> bool {
        self != Check::Load || e.world.stage.is_some()
    }
}
/// Что можно исправить одной кнопкой.
#[derive(Default)]
enum Fix {
    #[default]
    None,
    Stale(Vec<Stale>),
    Tones(Vec<Key>),
}
impl Fix {
    fn len(&self) -> usize {
        match self { Fix::None => 0, Fix::Stale(v) => v.len(), Fix::Tones(v) => v.len() }
    }
}
type Out = anyhow::Result<(Report, Fix)>;
#[derive(Default)]
pub struct Checks {
    pub open: bool,
    pub what: Check,
    pub scope: Scope,
    level: i64,
    job: Option<Job<Out>>,
    pub got: Option<Report>,
    fix: Fix,
    /// Загружать только помещения.
    inside: bool,
    course: Arc<Course>,
    /// Ячейки последней проверки связей.
    cells: Vec<Key>,
    /// Какой правке соответствует таблица.
    seen: u64,
    find: String,
    /// Столбец и направление.
    sort: Option<(usize, bool)>,
    /// Строки после поиска и сортировки; пересобираются, когда меняется первое.
    view: Option<((String, Option<(usize, bool)>), Vec<usize>)>,
}
impl Checks {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn arrange(&mut self) {
        let (Some(r), key) = (&self.got, (self.find.to_lowercase(), self.sort)) else { return };
        if self.view.as_ref().is_some_and(|v| v.0 == key) { return }
        let words: Vec<&str> = key.0.split_whitespace().collect();
        let mut v: Vec<usize> = (0..r.lines.len()).filter(|i| words.is_empty() || { let t = r.lines[*i].cells.join("\n").to_lowercase(); words.iter().all(|w| t.contains(w)) }).collect();
        if let Some((c, down)) = key.1 {
            let cell = |i: usize| r.lines[i].cells.get(c).map_or("", |s| s.as_str());
            // Столбец чисел сортируется как числа.
            let num = r.lines.iter().all(|l| l.cells.get(c).is_none_or(|x| x.is_empty() || x.parse::<i64>().is_ok()));
            if num { v.sort_by_key(|i| cell(*i).parse::<i64>().unwrap_or(-1)) } else { v.sort_by_cached_key(|i| cell(*i).to_lowercase()) }
            if down { v.reverse() }
        }
        self.view = Some((key, v));
    }
}

impl Editor {
    pub(super) fn start_loose(&mut self, cells: Vec<Key>) {
        self.checks.cells = cells;
        self.start_check(Check::Loose);
    }
    pub fn start_check(&mut self, what: Check) {
        let c = &mut self.checks;
        if c.level == 0 { c.level = 20 }
        (c.open, c.what, c.got, c.view, c.sort) = (true, what, None, None, None);
        c.fix = Fix::None;
        // Прежняя проверка, если она ещё идёт, больше не нужна.
        c.course.stop.store(true, Relaxed);
        c.course = Default::default();
        c.seen = self.s.revision;
        let chosen = c.cells.clone();
        let far = self.lod.order.world;
        let (scope, level, inside, course) = (c.scope, c.level, c.inside, c.course.clone());
        let cells: Vec<Key> = match (&self.world.stage, self.world.area) {
            (Some(s), Some(Area::Outside(..))) => s.cells.iter().map(|c| c.1).collect(),
            (_, Some(Area::Inside(c))) => vec![c],
            _ => vec![],
        };
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        let (s, data): (_, PathBuf) = (self.s.share(), self.data());
        self.checks.job = Some(Job::spawn(&self.work.ctx, move || {
            let a = || Assets::open(&data, &names);
            let r = match what {
                Check::Missing => census::missing(&s, &a(), scope),
                Check::Cells => s.cell_faults(scope),
                Check::All => s.faults_of_all(),
                Check::Stale => {
                    let keys: Vec<Key> = s.rows.iter().filter(|r| r.alive && s.in_scope(r.key, scope)).map(|r| r.key).collect();
                    let v = census::stale(&s, &a(), &keys);
                    return Ok((census::stale_report(&s, &v), Fix::Stale(v)));
                }
                Check::Sizes => census::sizes(&s, &a(), scope),
                Check::Load => census::load(&s, &a(), &cells),
                Check::Spare => census::spare(&s, &data, &names)?,
                Check::Locks => s.locks(scope),
                Check::Spawns => s.spawns(level),
                Check::Whole => census::cells(&s, &a(), scope, inside, &course),
                Check::Conditions => s.conditions(scope),
                Check::Navs => s.nav_audit(scope),
                Check::Rooms => s.room_faults(scope),
                Check::Water => s.water_faults(scope),
                Check::Loose => s.loose_report(&chosen),
                Check::Far => match far { Some(w) => fk_model::making::lod_stats(&s, &data, &names, w)?, None => anyhow::bail!(t!("мир не выбран")) },
                Check::Tones => {
                    let r = s.tones(scope);
                    let v = r.lines.iter().filter_map(|l| l.key).collect();
                    return Ok((r, Fix::Tones(v)));
                }
            };
            Ok((r, Fix::None))
        }));
    }
    pub(super) fn checks_window(&mut self, ctx: &egui::Context) {
        if !self.checks.open { return }
        if let Some(j) = self.checks.job.take() {
            match j.poll() {
                Poll::Wait => self.checks.job = Some(j),
                Poll::Dead => self.say(t!("Проверка прервалась, подробности в crash.log"), true),
                Poll::Ready(Err(e)) => self.say(format!("{e:#}"), true),
                Poll::Ready(Ok((r, v))) => (self.checks.got, self.checks.fix) = (Some(r), v),
            }
        }
        self.checks.arrange();
        let mut fits: Vec<Check> = Check::ALL.into_iter().filter(|c| c.fits(self)).collect();
        if matches!(self.checks.what, Check::Loose | Check::Far) { fits.push(self.checks.what) }
        let (mut open, mut again, mut go, mut fix) = (true, None, None, false);
        let (rev, c) = (self.s.revision, &mut self.checks);
        egui::Window::new(t!("Проверки")).id(egui::Id::unique("checks")).open(&mut open).collapsible(true).default_size([900.0, 560.0]).default_pos(ctx.content_rect().center() - egui::vec2(450.0, 300.0)).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut what = c.what;
                named(egui::ComboBox::from_id_salt("check").selected_text(what.title()).width(300.0).height(400.0).show_ui(ui, |ui| for x in &fits { ui.selectable_value(&mut what, *x, x.title()); }).response, t!("Какая проверка"));
                if what != c.what { again = Some(what) }
                if what.scoped() {
                    let was = c.scope;
                    ui.radio_value(&mut c.scope, Scope::Mine, t!("мой плагин")).on_hover_text(t!("Созданное и изменённое активным плагином"));
                    ui.radio_value(&mut c.scope, Scope::All, t!("всё загруженное"));
                    if c.scope != was { again = Some(what) }
                }
                if what == Check::Whole && ui.checkbox(&mut c.inside, t!("только помещения")).changed() { again = Some(what) }
                if what == Check::Spawns {
                    ui.label(t!("Уровень игрока"));
                    named(ui.add(egui::DragValue::new(&mut c.level).range(1..=255)), t!("Уровень игрока"));
                }
                if ui.add_enabled(c.job.is_none(), egui::Button::new(t!("Проверить снова"))).clicked() { again = Some(what) }
            });
            ui.weak(c.what.about());
            let Some(r) = &c.got else {
                if c.job.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label(t!("Идёт проверка…")); let n = c.course.all.load(Relaxed); if n > 0 { ui.label(tf!("ячеек {} из {n}", c.course.done.load(Relaxed))); } }); }
                return;
            };
            let view = c.view.as_ref().map_or(&[][..], |v| &v.1);
            ui.horizontal(|ui| {
                named(ui.add(egui::TextEdit::singleline(&mut c.find).hint_text(t!("Найти в таблице")).desired_width(200.0)), t!("Найти в таблице"));
                ui.label(tf!("Строк: {}", view.len()));
                if ui.add_enabled(!r.lines.is_empty(), egui::Button::new(t!("Копировать таблицу"))).on_hover_text(t!("С табуляцией: вставляется в Excel")).clicked() { ui.ctx().copy_text(r.text()) }
                if c.fix.len() > 0 { fix = ui.add_enabled(rev == c.seen, egui::Button::new(tf!("Обновить записи ({})", c.fix.len()))).on_hover_text(t!("Записать верные значения в активный плагин. Отмена — одним шагом")).clicked() }
                if rev != c.seen { ui.colored_label(ACCENT, t!("Плагин с тех пор изменился")); }
            });
            if r.lines.is_empty() {
                // Справочный отчёт пустым бывает не потому, что всё хорошо.
                if matches!(c.what, Check::Sizes | Check::Load | Check::Locks | Check::Spawns | Check::Conditions) { ui.weak(t!("Ничего не найдено")); } else { ui.colored_label(OKC, t!("Замечаний нет.")); }
                return;
            }
            ui.separator();
            let n = r.head.len();
            let num: Vec<bool> = (0..n).map(|i| r.lines.iter().take(50).all(|l| l.cells.get(i).is_none_or(|x| x.is_empty() || x.parse::<i64>().is_ok()))).collect();
            let mut t = TableBuilder::new(ui).striped(true).sense(egui::Sense::click()).auto_shrink(false);
            for i in 0..n { t = t.column(if i + 1 == n { Column::remainder().at_least(80.0).clip(true) } else if num[i] { Column::initial(95.0).at_least(40.0).resizable(true).clip(true) } else { Column::initial(220.0).at_least(60.0).resizable(true).clip(true) }); }
            t.header(20.0, |mut h| for (i, name) in r.head.iter().enumerate() {
                h.col(|ui| {
                    let mark = match c.sort { Some((s, down)) if s == i => if down { " ▼" } else { " ▲" }, _ => "" };
                    if ui.add(egui::Label::new(RichText::new(format!("{name}{mark}")).strong()).sense(egui::Sense::click())).clicked() { c.sort = Some((i, c.sort.is_some_and(|s| s.0 == i && !s.1) || c.sort.is_none_or(|s| s.0 != i) && num[i])) }
                });
            }).body(|b| b.rows(19.0, view.len(), |mut row| {
                let l = &r.lines[view[row.index()]];
                for x in &l.cells { row.col(|ui| { ui.add(egui::Label::new(x).truncate().selectable(false)); }); }
                if row.response().clicked() { go = l.key }
            }));
        });
        c.open = open;
        if let Some(k) = go {
            match self.s.placed(k) { Some(p) => self.show_found(fk_core::hunt::Found { cell: p.cell, key: k, base: p.base }), None => self.open(k) }
        }
        if fix {
            let (v, what) = (std::mem::take(&mut self.checks.fix), self.checks.what);
            self.run(t!("Обновление записей"), v.len(), move |s| match &v { Fix::Stale(v) => census::refresh(s, v), Fix::Tones(v) => s.fix_tones(v), Fix::None => Ok(0) }, move |e, r| {
                if e.done(r, |n| Some(tf!("Обновлено записей: {n}. Отмена — Ctrl+Z"))).is_some() { e.start_check(what) }
            });
        }
        if let Some(w) = again { self.start_check(w) }
    }
}
