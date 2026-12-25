//! Окно «Тексты»: поиск и замена по всему, что читает игрок, выгрузки как в File → Export, перевод таблицей.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::export::{self, What};
use fk_core::text::{swap, Loaded, Text};
use std::path::PathBuf;

#[derive(Default, PartialEq, Clone, Copy, Debug)]
pub enum Page {
    #[default]
    Find,
    Out,
    Translate,
}
pub struct Hit {
    pub text: Text,
    /// Что получится после замены.
    pub new: Option<String>,
    pub on: bool,
}
#[derive(PartialEq, Clone, Default)]
pub struct Ask {
    pub q: String,
    pub to: String,
    pub case: bool,
    pub whole: bool,
    pub all: bool,
}
type Asked = (Ask, u64);
#[derive(Default)]
pub struct Texts {
    pub open: bool,
    pub page: Page,
    pub ask: Ask,
    /// Выгружать всю сборку, а не только активный плагин.
    pub every: bool,
    pub hits: Vec<Hit>,
    found: Option<Asked>,
    finding: Option<(Asked, Job<Vec<Hit>>)>,
    writing: Option<Job<anyhow::Result<(usize, PathBuf)>>>,
    pub loaded: Option<Loaded>,
    pub said: Option<(String, bool)>,
}
impl Texts {
    pub fn busy(&self) -> bool {
        self.finding.is_some() || self.writing.is_some()
    }
}

fn search(s: &Session, a: &Ask) -> Vec<Hit> {
    s.texts(!a.all).into_par_iter().filter_map(|t| {
        // Поиск — это замена на то же самое: так находится ровно то, что будет заменено.
        let new = swap(&t.text, &a.q, &a.to, a.case, a.whole)?;
        Some(Hit { new: (!a.to.is_empty() && new != t.text).then_some(new), text: t, on: true })
    }).collect()
}

impl Editor {
    pub(super) fn open_texts(&mut self, p: Page) {
        self.texts.open = true;
        self.texts.page = p;
    }
    fn poll_texts(&mut self) {
        if let Some((a, j)) = self.texts.finding.take() {
            match j.poll() {
                Poll::Wait => self.texts.finding = Some((a, j)),
                Poll::Ready(v) => (self.texts.hits, self.texts.found) = (v, Some(a)),
                Poll::Dead => self.texts.said = Some((t!("Поиск прервался, подробности в crash.log").into(), true)),
            }
        }
        if let Some(j) = self.texts.writing.take() {
            self.texts.said = Some(match j.poll() {
                Poll::Wait => { self.texts.writing = Some(j); return }
                Poll::Ready(Ok((n, p))) => (tf!("Выгружено строк: {n} — {}", p.display()), false),
                Poll::Ready(Err(e)) => (tf!("Не выгружено: {e:#}"), true),
                Poll::Dead => (t!("Выгрузка прервалась, подробности в crash.log").into(), true),
            });
        }
    }
    pub fn find_texts(&mut self) {
        let a = self.texts.ask.clone();
        if a.q.is_empty() { return (self.texts.hits, self.texts.found) = (vec![], None) }
        let (s, b) = (self.s.share(), a.clone());
        self.texts.said = None;
        self.texts.finding = Some(((a, self.s.revision), Job::spawn(&self.work.ctx, move || search(&s, &b))));
    }
    /// Заменить отмеченное. Чужие записи при этом переносятся в активный плагин, как при любой правке.
    pub fn replace_texts(&mut self) {
        let list: Vec<(Key, String, String)> = self.texts.hits.iter().filter(|h| h.on).filter_map(|h| Some((h.text.key, h.text.path.clone(), h.new.clone()?))).collect();
        if list.is_empty() { return }
        let n = list.len();
        self.run(t!("Замена текстов"), n, move |s| s.retext(&list), |e, r| {
            if let Some(n) = e.done(r, |n| Some(tf!("Заменено текстов: {n}. Отмена — Ctrl+Z"))) {
                e.texts.said = Some((tf!("Заменено: {n}"), false));
                e.find_texts();
            }
        });
    }
    /// Сделать таблицу в фоне и записать её.
    pub fn write_table(&mut self, to: PathBuf, make: impl FnOnce(&Session) -> String + Send + 'static) {
        let s = self.s.share();
        self.texts.said = None;
        self.texts.writing = Some(Job::spawn(&self.work.ctx, move || {
            let t = make(&s);
            export::write(&to, &t)?;
            Ok((t.lines().count().saturating_sub(1), to))
        }));
    }
    fn ask_file(name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_file_name(format!("{name}.txt")).add_filter(t!("Таблица с табуляцией"), &["txt", "tsv"]).save_file()
    }
    /// Объекты открытой ячейки: выбранные в окне мира, а если выбора нет — все.
    fn here(&self) -> Vec<Key> {
        if !self.world.picked.is_empty() { return self.world.picked.iter().copied().collect() }
        let cell = match self.world.area {
            Some(fk_core::stage::Area::Inside(c)) => Some(c),
            Some(fk_core::stage::Area::Outside(w, g)) => self.s.map().world(w).and_then(|w| w.grid.get(&g).copied()),
            None => None,
        };
        cell.map_or(vec![], |c| self.s.placed_in(c).iter().map(|p| p.key).collect())
    }
    pub fn export(&mut self, what: What, to: PathBuf) {
        let (mine, here) = (!self.texts.every, self.here());
        let have = self.voice_have();
        self.write_table(to, move |s| export::table(s, what, mine, &here, &have()));
    }
    /// Таблица записей ровно так, как она на экране.
    fn view_table(&self) -> impl FnOnce(&Session) -> String + Send + 'static {
        let (keys, cols): (Vec<Key>, _) = (self.view.iter().map(|&i| self.s.rows[i as usize].key).collect(), self.cols());
        move |s| {
            let head: Vec<&str> = ["EditorID", t!("Имя"), "FormID", t!("Плагин"), t!("Тип")].into_iter().chain(cols.iter().map(|c| fk_lang::tr(c.1))).collect();
            let mut t = fk_core::text::Table::new(&head);
            let rows: Vec<Vec<String>> = keys.par_iter().filter_map(|k| {
                let r = s.row(*k)?;
                let mut v = vec![r.edid.to_string(), r.name.to_string(), s.form_id(*k), s.versions(*k).last().map_or(String::new(), |p| s.plugin(*p).name.clone()), sig_str(r.sig)];
                if !cols.is_empty() { v.extend(cells(s, *k, cols).into_iter().map(|c| match c { Cell::Num(_, t) | Cell::Text(t) => t, Cell::Empty => String::new() })) }
                Some(v)
            }).collect();
            rows.iter().for_each(|r| t.row(r));
            t.0
        }
    }
    /// Загрузить таблицу переводчика.
    pub fn load_texts(&mut self, b: &[u8]) {
        let (list, l) = match self.s.texts_in(b) {
            Ok(x) => x,
            Err(e) => return self.texts.said = Some((tf!("Не загружено: {e:#}"), true)),
        };
        l.odd.iter().for_each(|t| fk_core::log::warn(tf!("тексты: {t}")));
        let n = list.len();
        self.texts.loaded = Some(l);
        self.texts.said = None;
        if n == 0 { return }
        self.run(t!("Загрузка текстов"), n, move |s| s.retext(&list), |e, r| {
            if let Err(x) = &r { e.texts.said = Some((tf!("Не загружено: {x:#}"), true)) }
            e.done(r, |n| Some(tf!("Загружено текстов: {n}. Отмена — Ctrl+Z")));
        });
    }

    pub(super) fn texts_window(&mut self, ctx: &egui::Context) {
        self.poll_texts();
        if !self.texts.open { return }
        let mut open = true;
        let (mut find, mut replace, mut go, mut out, mut view, mut tr_out, mut tr_in) = (false, false, None, None, false, false, false);
        let heavy = self.heavy();
        egui::Window::new(t!("Тексты и выгрузки")).open(&mut open).collapsible(false).default_width(860.0).default_height(560.0).show(ctx, |ui| {
            let t = &mut self.texts;
            ui.horizontal(|ui| for (p, n) in [(Page::Find, t!("Поиск и замена")), (Page::Out, t!("Выгрузки")), (Page::Translate, t!("Перевод"))] { ui.selectable_value(&mut t.page, p, n); });
            ui.separator();
            if let Some((x, bad)) = &t.said { ui.colored_label(if *bad { ERR } else { OKC }, x); }
            match t.page {
                Page::Find => {
                    ui.horizontal_wrapped(|ui| {
                        let r = named(ui.add(egui::TextEdit::singleline(&mut t.ask.q).hint_text(t!("Что найти")).desired_width(240.0)), t!("Что найти"));
                        find |= r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                        named(ui.add(egui::TextEdit::singleline(&mut t.ask.to).hint_text(t!("На что заменить")).desired_width(240.0)), t!("На что заменить"));
                        ui.checkbox(&mut t.ask.case, t!("Регистр"));
                        ui.checkbox(&mut t.ask.whole, t!("Слово целиком"));
                        ui.checkbox(&mut t.ask.all, t!("Во всей сборке")).on_hover_text(t!("Иначе только в активном плагине. Замена в чужой записи создаст её копию в активном"));
                    });
                    let fresh = t.found.as_ref().is_some_and(|f| f.0 == t.ask && f.1 == self.s.revision);
                    let n = t.hits.iter().filter(|h| h.on && h.new.is_some()).count();
                    ui.horizontal_wrapped(|ui| {
                        find |= ui.add_enabled(!t.ask.q.is_empty() && t.finding.is_none(), egui::Button::new(t!("Найти"))).clicked();
                        replace = ui.add_enabled(fresh && n > 0 && !heavy, egui::Button::new(tf!("Заменить отмеченные ({n})"))).on_disabled_hover_text(t!("Сначала «Найти»: список должен соответствовать полям")).clicked();
                        if t.finding.is_some() { ui.spinner(); }
                        if t.found.is_some() { ui.weak(tf!("Найдено: {}", t.hits.len())); }
                        if t.found.is_some() && !fresh { ui.colored_label(ACCENT, t!("Поля или записи изменились: найдите заново")); }
                        if !t.hits.is_empty() {
                            if ui.small_button(t!("Отметить все")).clicked() { t.hits.iter_mut().for_each(|h| h.on = true) }
                            if ui.small_button(t!("Снять все")).clicked() { t.hits.iter_mut().for_each(|h| h.on = false) }
                        }
                    });
                    let row = ui.spacing().interact_size.y;
                    let s = &self.s;
                    TableBuilder::new(ui).id_salt("тексты").striped(true).sense(egui::Sense::click()).resizable(true).auto_shrink(false).column(Column::exact(24.0)).column(Column::initial(200.0).at_least(90.0).clip(true)).column(Column::initial(120.0).at_least(60.0).clip(true)).column(Column::remainder().clip(true)).header(20.0, |mut h| for n in ["", t!("Запись"), t!("Поле"), t!("Текст")] { h.col(|ui| drop(ui.strong(n))); }).body(|b| b.rows(row, t.hits.len(), |mut r| {
                        let i = r.index();
                        let h = &mut t.hits[i];
                        let id = s.row(h.text.key).map_or_else(|| s.form_id(h.text.key), |r| if r.edid.is_empty() { format!("{} {}", sig_str(r.sig), s.form_id(r.key)) } else { r.edid.to_string() });
                        r.col(|ui| drop(named(ui.add_enabled(h.new.is_some(), egui::Checkbox::without_text(&mut h.on)), &tf!("Заменить {id} {}", h.text.path))));
                        r.col(|ui| drop(ui.add(egui::Label::new(&id).selectable(false).truncate())));
                        r.col(|ui| drop(ui.add(egui::Label::new(RichText::new(&h.text.label).weak()).selectable(false).truncate())));
                        r.col(|ui| {
                            let x = quest::short(h.new.as_ref().filter(|_| h.on).unwrap_or(&h.text.text), 400);
                            let x = if h.new.is_some() && h.on { RichText::new(x).color(OKC) } else { RichText::new(x) };
                            ui.add(egui::Label::new(x).selectable(false).truncate()).on_hover_text(&h.text.text);
                        });
                        if r.response().clicked() { go = Some(h.text.key) }
                    }));
                }
                Page::Out => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t!("Что выгружать:"));
                        ui.radio_value(&mut t.every, false, t!("активный плагин"));
                        ui.radio_value(&mut t.every, true, t!("вся сборка"));
                        if t.writing.is_some() { ui.spinner(); }
                    });
                    ui.weak(t!("Таблицы с табуляцией, UTF-8: открываются любой табличной программой. Перевод строки внутри ячейки записан как \\n."));
                    ui.add_space(4.0);
                    ui.add_enabled_ui(t.writing.is_none(), |ui| {
                        view = ui.button(tf!("Таблица записей как на экране ({})", self.view.len())).on_hover_text(t!("Строки и столбцы панели «Таблица» с текущим отбором")).clicked();
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Grid::new("выгрузки").num_columns(2).striped(true).show(ui, |ui| for (w, n, ck) in export::ALL.map(|x| (x.0, fk_lang::tr(x.1), x.2)) {
                            if ui.button(n).clicked() { out = Some((w, n)) }
                            ui.weak(match w { What::Placed => t!("Выбранные в окне мира, а без выбора — вся ячейка").to_string(), What::Forms => tf!("{ck}. Для всей сборки файл очень большой"), _ => ck.to_string() });
                            ui.end_row();
                        }));
                    });
                }
                Page::Translate => {
                    ui.label(t!("Все тексты плагина одной таблицей. Переводчик правит последний столбец TEXT, остальное трогать нельзя."));
                    ui.label(t!("При загрузке меняются только строки, где TEXT отличается от ORIGINAL, а запись с тех пор никто не правил."));
                    ui.radio_value(&mut t.every, false, t!("активный плагин"));
                    ui.radio_value(&mut t.every, true, t!("вся сборка")).on_hover_text(t!("Перевод чужих записей создаст их копии в активном плагине"));
                    ui.horizontal(|ui| {
                        tr_out = ui.add_enabled(t.writing.is_none(), egui::Button::new(t!("Выгрузить тексты…"))).clicked();
                        tr_in = ui.add_enabled(!heavy, egui::Button::new(t!("Загрузить перевод…"))).clicked();
                        if t.writing.is_some() { ui.spinner(); }
                    });
                    if let Some(l) = &t.loaded {
                        ui.separator();
                        ui.label(tf!("Изменено текстов: {}, без изменений: {}, не подошло строк: {}", l.changed, l.same, l.odd.len()));
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| l.odd.iter().take(500).for_each(|o| { ui.colored_label(ACCENT, o); }));
                    }
                }
            }
        });
        self.texts.open = open;
        if find { self.find_texts() }
        if replace { self.replace_texts() }
        if let Some(k) = go { if self.s.row(k).is_some() && self.mode == Mode::Table { self.goto(k) } else { self.open(k) } }
        if let Some((w, n)) = out { if let Some(p) = Self::ask_file(n) { self.export(w, p) } }
        if view { if let Some(p) = Self::ask_file(t!("Таблица")) { let f = self.view_table(); self.write_table(p, f) } }
        if tr_out { let mine = !self.texts.every; if let Some(p) = Self::ask_file(&tf!("{} тексты", self.s.active_name())) { self.write_table(p, move |s| s.texts_out(mine).0) } }
        if tr_in {
            if let Some(p) = rfd::FileDialog::new().add_filter(t!("Таблица"), &["txt", "tsv", "csv"]).pick_file() {
                match std::fs::read(&p) { Ok(b) => self.load_texts(&b), Err(e) => self.texts.said = Some((tf!("Файл не читается: {e}"), true)) }
            }
        }
    }
}
