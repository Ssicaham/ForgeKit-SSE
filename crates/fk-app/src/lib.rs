//! Интерфейс ForgeKit.
#[macro_use]
extern crate fk_lang;
mod dialogs;
mod editor;
mod form;
mod jobs;
pub mod plates;
pub mod preview;
pub mod sound;
#[cfg_attr(not(windows), allow(dead_code))]
mod scenery;
mod start;
pub use fk_physics::survey;
pub mod worldview;

pub use editor::dock::{Dock, Pane};
pub use editor::drive;
pub use editor::checks;
pub use editor::deeds;
pub use editor::hunt;
pub use editor::keys;
pub use editor::layers;
pub use editor::landmode as soil;
pub use editor::lod;
pub use editor::manager;
pub use editor::relief;
pub use editor::texts;
pub use editor::voice;
pub use editor::wide;
pub use editor::navmode as nav;
pub use editor::tools::Gizmo;
pub use editor::world::Tool;
pub use editor::{Editor, Mode, Scope};
use eframe::egui;
use fk_core::session::Session;
use std::sync::mpsc::Receiver;

/// Выбор языка. Названия языков не переводятся: их должен узнать тот, кто не читает на нынешнем.
pub fn language_box(ui: &mut egui::Ui, l: &mut fk_lang::Lang) {
    ui.horizontal(|ui| {
        ui.label("Language / Язык");
        let mut all = [(fk_lang::Lang::English, "English"), (fk_lang::Lang::Russian, "Русский")];
        // Справа налево порядок на экране обратный.
        if ui.layout().prefer_right_to_left() {
            all.reverse();
        }
        for (x, n) in all {
            ui.selectable_value(l, x, n);
        }
    });
}

pub fn style(ctx: &egui::Context) {
    // Запасной шрифт с широким набором символов: в модах встречается что угодно.
    let mut f = egui::FontDefinitions::default();
    f.font_data.insert("dejavu".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/DejaVuSans.ttf"))));
    for list in f.families.values_mut() {
        list.push("dejavu".into());
    }
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(7.0, 2.0);
        s.interaction.tooltip_delay = 0.4;
        s.visuals.override_text_color = None;
        s.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_gray(205);
        s.visuals.weak_text_color = Some(egui::Color32::from_gray(150));
    });
}

pub fn scope_of(s: fk_core::Sig) -> Scope {
    Scope::Sig(s)
}

pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(232, 176, 92);
pub const OKC: egui::Color32 = egui::Color32::from_rgb(130, 200, 130);
pub const ERR: egui::Color32 = egui::Color32::from_rgb(240, 110, 100);

/// Имя элемента для программ чтения с экрана: у поля ввода его нет, если подпись стоит отдельно.
pub fn named(r: egui::Response, name: &str) -> egui::Response {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
    r
}

/// «5 мин назад»: точное время пользователю считать не нужно.
pub fn ago(t: std::time::SystemTime) -> String {
    let s = t.elapsed().map_or(0, |d| d.as_secs());
    match s {
        0..=59 => t!("меньше минуты назад").into(),
        60..=3599 => tf!("{} мин назад", s / 60),
        3600..=86_399 => tf!("{} ч назад", s / 3600),
        _ => tf!("{} дн. назад", s / 86_400),
    }
}

/// Загруженный плагин и, если открывали копию после сбоя, её содержимое.
pub struct Opened {
    pub session: Session,
    pub lang: String,
    pub recovered: Option<(fk_core::recovery::Slot, Vec<fk_core::recovery::Script>, std::time::SystemTime)>,
}

pub enum Screen {
    Start(start::Start),
    Loading(Receiver<Result<Opened, String>>, Box<start::Start>),
    Edit(Box<Editor>),
}

pub struct App {
    pub screen: Screen,
    styled: bool,
}

impl App {
    pub fn new(data: Option<String>, active: Option<String>, new: Option<String>) -> App {
        App { screen: Screen::Start(start::Start::new(data, active, new)), styled: false }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        if !std::mem::replace(&mut self.styled, true) {
            // Шрифты начинают действовать со следующего кадра.
            style(ui.ctx());
            ui.ctx().request_repaint();
            return;
        }
        let next = match &mut self.screen {
            Screen::Start(s) => s.ui(ui).map(|rx| Screen::Loading(rx, Box::new(s.clone()))),
            Screen::Loading(rx, st) => match rx.try_recv() {
                Ok(Ok(o)) => {
                    let mut e = Editor::new(o.session);
                    e.lang = o.lang;
                    if let Some((slot, scripts, time)) = o.recovered {
                        e.restored(slot, scripts, time);
                    }
                    Some(Screen::Edit(Box::new(e)))
                }
                Ok(Err(e)) => {
                    st.error = Some(e);
                    Some(Screen::Start((**st).clone()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.centered_and_justified(|ui| ui.heading(t!("Загрузка плагинов…")));
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                    None
                }
                Err(_) => {
                    st.error = Some(t!("внутренняя ошибка загрузки, подробности в crash.log").into());
                    Some(Screen::Start((**st).clone()))
                }
            },
            Screen::Edit(e) => e.ui(ui).then(|| Screen::Start(start::Start::new(None, None, None))),
        };
        if let Some(n) = next {
            self.screen = n;
            ui.ctx().request_repaint();
        }
    }
}
