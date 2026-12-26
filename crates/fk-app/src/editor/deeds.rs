//! Окно «Действия над выбранными»: одно действие сразу над всеми выбранными объектами мира.
use super::*;
use fk_core::batch::{Batch, Mark, Slot};
use fk_core::world::Placed;

/// Что умеет окно; порядок и смысл — как в «Reference Batch Action».
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deed {
    Enable,
    Link,
    Activate,
    Field(Slot),
    Reflect,
    Mark(Mark),
    Script,
    Align,
    Names,
}
impl Deed {
    pub const ALL: [Deed; 21] = [Deed::Enable, Deed::Link, Deed::Activate, Deed::Field(Slot::Owner), Deed::Field(Slot::Zone), Deed::Field(Slot::Persist), Deed::Field(Slot::RefType), Deed::Field(Slot::MultiBound), Deed::Field(Slot::Attach), Deed::Field(Slot::Leveled), Deed::Field(Slot::Emittance), Deed::Field(Slot::Light), Deed::Reflect, Deed::Mark(Mark::AutoWater), Deed::Mark(Mark::Off), Deed::Mark(Mark::Still), Deed::Mark(Mark::Once), Deed::Mark(Mark::OffMap), Deed::Script, Deed::Align, Deed::Names];
    fn title(self) -> &'static str {
        match self {
            Deed::Enable => t!("Включать вместе с объектом"),
            Deed::Link => t!("Связать с объектом (Linked Ref)"),
            Deed::Activate => t!("Активировать вместе с объектом"),
            Deed::Field(Slot::Owner) => t!("Назначить владельца"),
            Deed::Field(Slot::Zone) => t!("Назначить зону столкновений"),
            Deed::Field(Slot::Persist) => t!("Назначить постоянную локацию"),
            Deed::Field(Slot::RefType) => t!("Назначить тип в локации"),
            Deed::Field(Slot::MultiBound) => t!("Назначить MultiBound"),
            Deed::Field(Slot::Attach) => t!("Прикрепить к объекту"),
            Deed::Field(Slot::Leveled) => t!("Брать предмет из списка уровней"),
            Deed::Field(Slot::Emittance) => t!("Светиться от лампы или погоды (Emittance)"),
            Deed::Field(Slot::Light) => t!("Шаблон освещения комнаты"),
            Deed::Reflect => t!("Отражать в воде"),
            Deed::Mark(Mark::AutoWater) => t!("Отражать в обычной воде сам"),
            Deed::Mark(Mark::Off) => t!("Изначально отключён"),
            Deed::Mark(Mark::Still) => t!("Не укладывать физикой при загрузке"),
            Deed::Mark(Mark::Once) => t!("Не возрождать"),
            Deed::Mark(Mark::OffMap) => t!("Скрыть с местной карты"),
            Deed::Script => t!("Добавить скрипт"),
            Deed::Align => t!("Выровнять по объекту"),
            Deed::Names => t!("Дать EditorID по порядку"),
        }
    }
    /// Нужен другой размещённый объект.
    fn wants_ref(self) -> bool {
        matches!(self, Deed::Enable | Deed::Link | Deed::Activate | Deed::Reflect | Deed::Align) || matches!(self, Deed::Field(s) if s.sigs().is_empty())
    }
}
pub struct Deeds {
    pub what: Deed,
    /// Объект или запись, которую назначают.
    pub to: Option<Key>,
    pub word: Option<Key>,
    pub not: bool,
    pub only: bool,
    pub delay: [f32; 2],
    pub on: bool,
    pub pos: [bool; 3],
    pub turn: [bool; 3],
    pub text: String,
}
impl Default for Deeds {
    fn default() -> Deeds {
        Deeds { what: Deed::Enable, to: None, word: None, not: false, only: false, delay: [0.0; 2], on: true, pos: [true; 3], turn: [false; 3], text: String::new() }
    }
}
impl Deeds {
    /// Действие, если всё для него указано. `clear` — убрать, а не назначить.
    pub fn batch(&self, clear: bool) -> Option<Batch> {
        let text = self.text.trim();
        Some(match self.what {
            Deed::Enable if clear => Batch::Enable(None, false),
            Deed::Link if clear => Batch::Link(None, self.word),
            Deed::Field(s) if clear => Batch::Field(s, None),
            _ if clear => return None,
            Deed::Enable => Batch::Enable(Some(self.to?), self.not),
            Deed::Link => Batch::Link(Some(self.to?), self.word),
            Deed::Activate => Batch::Activate { by: self.to?, delay: self.delay, only: self.only },
            Deed::Field(s) => Batch::Field(s, Some(self.to?)),
            Deed::Reflect => Batch::Reflect(self.to?, self.not),
            Deed::Script if !text.is_empty() => Batch::Script(text.into()),
            Deed::Names if !text.is_empty() => Batch::Names(text.into()),
            Deed::Align => Batch::Align { to: self.to?, pos: self.pos, turn: self.turn },
            Deed::Mark(m) => Batch::Flag(m, self.on),
            Deed::Script | Deed::Names => return None,
        })
    }
}

impl Editor {
    pub(super) fn deeds_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.deeds.take() else { return };
        let keys = self.world.picked.clone();
        let (mut open, mut go, mut pick, mut word) = (true, None, false, false);
        egui::Window::new(t!("Действия над выбранными")).id(egui::Id::unique("deeds")).open(&mut open).collapsible(false).resizable(false).default_width(420.0).default_pos(ctx.content_rect().center() - egui::vec2(210.0, 300.0)).show(ctx, |ui| {
            ui.label(tf!("Выбрано объектов: {}", keys.len()));
            let was = w.what;
            let r = egui::ComboBox::from_id_salt("deed").selected_text(w.what.title()).width(400.0).height(520.0).show_ui(ui, |ui| for d in Deed::ALL { ui.selectable_value(&mut w.what, d, d.title()); });
            named(r.response, t!("Действие"));
            if w.what != was {
                // Прежняя цель подходит только другому действию с объектом.
                if !(was.wants_ref() && w.what.wants_ref()) { w.to = None }
                (w.not, w.only, w.on) = (false, false, true);
                w.text.clear();
            }
            let d = w.what;
            let name = |k: Option<Key>| k.map_or(t!("не выбран").to_string(), |k| self.s.placed(k).map_or_else(|| self.s.describe(k), |p: Placed| if p.edid.is_empty() { tf!("{} в {:08X}", p.base.map_or(String::new(), |b| self.s.describe(b)), fk_core::session::key_id(k)) } else { p.edid }));
            ui.add_space(4.0);
            if d.wants_ref() || matches!(d, Deed::Field(_)) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(if d.wants_ref() { t!("Объект:") } else { t!("Запись:") });
                    pick = ui.button(name(w.to)).on_hover_text(t!("Выбрать")).clicked();
                    // Как в пунктах меню: цель — последний из выбранных.
                    if d.wants_ref() && keys.len() > 1 && ui.button(t!("Последний выбранный")).on_hover_text(t!("Действие получат остальные")).clicked() { w.to = keys.last().copied() }
                });
            }
            match d {
                Deed::Enable => drop(ui.checkbox(&mut w.not, t!("Наоборот: включать, когда он выключен"))),
                Deed::Reflect => drop(ui.checkbox(&mut w.not, t!("И преломлять"))),
                Deed::Link => drop(ui.horizontal(|ui| {
                    ui.label(t!("Ключевое слово:"));
                    word = ui.button(w.word.map_or(t!("без слова").to_string(), |k| self.s.describe(k))).clicked();
                    if w.word.is_some() && named(ui.small_button("✕"), t!("Без ключевого слова")).clicked() { w.word = None }
                })),
                Deed::Activate => {
                    ui.horizontal(|ui| {
                        ui.label(t!("Задержка, с: от"));
                        named(ui.add(egui::DragValue::new(&mut w.delay[0]).range(0.0..=3600.0).speed(0.05)), t!("Наименьшая задержка"));
                        ui.label(t!("до"));
                        named(ui.add(egui::DragValue::new(&mut w.delay[1]).range(0.0..=3600.0).speed(0.05)), t!("Наибольшая задержка"));
                    }).response.on_hover_text(t!("У каждого объекта своя случайная задержка из этого промежутка"));
                    ui.checkbox(&mut w.only, t!("Активируется только так"));
                }
                Deed::Align => for (t, v) in [(t!("Место"), &mut w.pos), (t!("Поворот"), &mut w.turn)] {
                    ui.horizontal(|ui| { ui.label(t); for (i, a) in ["X", "Y", "Z"].iter().enumerate() { named(ui.checkbox(&mut v[i], *a), &format!("{t} {a}")); } });
                },
                Deed::Script | Deed::Names => {
                    let t = if d == Deed::Script { t!("Имя скрипта") } else { t!("Начало имени") };
                    named(ui.add(egui::TextEdit::singleline(&mut w.text).hint_text(t)), t);
                    if d == Deed::Names && !w.text.trim().is_empty() { ui.weak(tf!("Получится: {} … {}", fk_core::batch::batch_name(w.text.trim(), 0), fk_core::batch::batch_name(w.text.trim(), keys.len().saturating_sub(1)))); }
                    if d == Deed::Script { if let (Some(l), false) = (&self.lib, w.text.trim().is_empty()) { if l.get(w.text.trim()).is_none() { ui.colored_label(ACCENT, t!("Такого скрипта в папке и архивах нет")); } } }
                }
                Deed::Mark(_) => drop(ui.horizontal(|ui| { ui.radio_value(&mut w.on, true, t!("включить")); ui.radio_value(&mut w.on, false, t!("выключить")); })),
                _ => {}
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let b = w.batch(false);
                if ui.add_enabled(b.is_some() && !keys.is_empty(), egui::Button::new(t!("Выполнить"))).clicked() { go = b }
                if let Some(b) = w.batch(true) {
                    if ui.add_enabled(!keys.is_empty(), egui::Button::new(t!("Убрать"))).on_hover_text(t!("Убрать это у выбранных объектов")).clicked() { go = Some(b) }
                }
            });
        });
        if pick {
            let only = if let Deed::Field(s) = w.what { s.sigs() } else { vec![] };
            if only.is_empty() { self.pick_ref(Target::Deed, None) } else { self.picker = Some(Picker::new(Target::Deed, &only)) }
        }
        if word { self.picker = Some(Picker::new(Target::DeedWord, &[*b"KYWD"])) }
        if open { self.deeds = Some(w) }
        if let Some(b) = go {
            let n = keys.len();
            self.run(t!("Действие над объектами"), n, move |s| s.batch(&keys, &b), |e, r| {
                let text = r.as_ref().ok().map(|o| if o.skipped > 0 { tf!("Изменено: {}, пропущено: {} — им это не подходит. Отмена — Ctrl+Z", o.changed, o.skipped) } else { tf!("Изменено: {}. Отмена — Ctrl+Z", o.changed) });
                e.done(r, |_| text);
            });
        }
    }
}
