//! Окно «Настройки»: чем правка мира отличается от Creation Kit.
use super::*;
use fk_core::place::Rules;

/// Как правила лежат в файле. Чего в нём нет, то по умолчанию.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Saved {
    bury: bool,
    keep_targets: bool,
    tidy_cells: bool,
    cut_doors: bool,
}
impl Default for Saved {
    fn default() -> Saved {
        Rules::default().into()
    }
}
impl From<Rules> for Saved {
    fn from(r: Rules) -> Saved {
        Saved { bury: r.bury, keep_targets: r.keep_targets, tidy_cells: r.tidy_cells, cut_doors: r.cut_doors }
    }
}
fn path() -> std::path::PathBuf {
    env::config_dir().join("rules.ron")
}
pub(super) fn load() -> Rules {
    let s: Saved = std::fs::read_to_string(path()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
    Rules { bury: s.bury, keep_targets: s.keep_targets, tidy_cells: s.tidy_cells, cut_doors: s.cut_doors }
}
fn save(r: Rules) -> std::io::Result<()> {
    std::fs::create_dir_all(env::config_dir())?;
    std::fs::write(path(), ron::to_string(&Saved::from(r)).unwrap())
}

/// Прочие настройки программы; лежат в `general.ron`.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct General {
    /// «Прочитать сцену заново» показывает и скрытое.
    pub unhide: bool,
    /// Список ячеек идёт за камерой.
    pub follow: bool,
    /// Как часто писать копию на случай сбоя, в секундах.
    pub copy: u32,
    /// Цвета редактора скриптов: буквы и фон.
    pub ink: [u8; 3],
    pub paper: [u8; 3],
}
impl Default for General {
    fn default() -> General {
        General { unhide: true, follow: false, copy: 15, ink: [215; 3], paper: [10; 3] }
    }
}
impl General {
    fn file() -> std::path::PathBuf {
        env::config_dir().join("general.ron")
    }
    pub(super) fn load() -> General {
        let mut g: General = std::fs::read_to_string(General::file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
        g.copy = g.copy.clamp(5, 3600);
        g
    }
    fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(env::config_dir())?;
        std::fs::write(General::file(), ron::to_string(self).unwrap())
    }
    /// Раздать цвета полям с кодом.
    pub(super) fn paint(&self, ctx: &egui::Context) {
        let c = |v: [u8; 3]| egui::Color32::from_rgb(v[0], v[1], v[2]);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sheet"), (c(self.ink), c(self.paper))));
    }
    fn ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(t!("Копия на случай сбоя: раз в"));
            named(ui.add(egui::DragValue::new(&mut self.copy).range(5..=3600).suffix(t!(" с"))), t!("Копия на случай сбоя: раз в"));
        });
        ui.horizontal(|ui| {
            ui.label(t!("Редактор скриптов: буквы"));
            named(ui.color_edit_button_srgb(&mut self.ink), t!("Цвет букв"));
            ui.label(t!("фон"));
            named(ui.color_edit_button_srgb(&mut self.paper), t!("Цвет фона"));
            let d = General::default();
            if ui.add_enabled((self.ink, self.paper) != (d.ink, d.paper), egui::Button::new(t!("Обычные цвета"))).clicked() { (self.ink, self.paper) = (d.ink, d.paper) }
        });
    }
}

impl Editor {
    pub(super) fn options_window(&mut self, ctx: &egui::Context) {
        if !self.options {
            return;
        }
        let was = self.s.rules;
        let spoken = fk_lang::lang();
        let mut wish = spoken;
        let r = &mut self.s.rules;
        let mut hand = self.world.handling.clone();
        let mut general = self.general.clone();
        egui::Window::new(t!("Настройки")).open(&mut self.options).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            crate::language_box(ui, &mut wish);
            ui.separator();
            // Все настройки сразу не помещаются на небольшом экране.
            let id = egui::Id::unique("options page");
            let mut page: usize = ui.data(|d| d.get_temp(id)).unwrap_or(0);
            ui.horizontal(|ui| for (i, name) in [t!("Камера"), t!("Окно мира"), t!("Правка мира"), t!("Программа")].into_iter().enumerate() { ui.selectable_value(&mut page, i, name); });
            ui.data_mut(|d| d.insert_temp(id, page));
            ui.separator();
            match page {
                0 => {
                    Editor::handling_ui(ui, &mut hand);
                    if ui.button(t!("Клавиши…")).on_hover_text(t!("Свои клавиши для любой команды")).clicked() { self.keymap.open = true }
                    return;
                }
                1 => return Editor::world_options(ui, &mut hand, &mut general),
                2 => {}
                _ => return general.ui(ui),
            }
            ui.strong(t!("Чем правка мира отличается от Creation Kit"));
            ui.weak(t!("Снятая галочка — поведение как в CK. Действует на следующие правки: сделанное раньше не меняется."));
            ui.add_space(6.0);
            for (on, name, yes, no) in [
                (&mut r.bury, t!("Чужой объект при удалении отключать и убирать под землю"),
                    t!("Объект другого плагина остаётся в игре выключенным. Скрипты и моды, которые о нём помнят, продолжают работать."),
                    t!("Объект получает пометку «удалён». Если на него ссылается скрипт или другой мод, игра может вылететь.")),
                (&mut r.keep_targets, t!("Делать объект постоянным, когда на него ссылаются"),
                    t!("Игра держит такой объект в памяти всегда, поэтому ссылка на него работает из любого места."),
                    t!("Постоянство нужно включать вручную. «Проверить» покажет ссылки на временные объекты.")),
                (&mut r.tidy_cells, t!("Убирать из плагина опустевшие ячейки"),
                    t!("После переноса или удаления объектов в плагине не остаются внешние ячейки, в которых ничего не изменено."),
                    t!("Такие ячейки остаются и могут спорить с правками других модов.")),
                (&mut r.cut_doors, t!("Копия двери никуда не ведёт"),
                    t!("Копию нужно соединить с её собственной парой."),
                    t!("Копия ведёт туда же, куда оригинал, а обратная дверь возвращает к оригиналу.")),
            ] {
                ui.checkbox(on, name);
                ui.indent(name, |ui| ui.weak(if *on { yes } else { no }));
                ui.add_space(4.0);
            }
            if ui.add_enabled(*r != Rules::default(), egui::Button::new(t!("Вернуть как было"))).clicked() {
                *r = Rules::default();
            }
        });
        if general != self.general {
            self.work.copy_every = Duration::from_secs(general.copy as u64);
            self.general = general;
            if let Err(e) = self.general.save() { self.say(tf!("Настройки действуют, но не записались: {e}"), true) }
        }
        if hand != self.world.handling {
            hand.asked = true;
            self.world.handling = hand;
            if let Err(e) = self.world.handling.save() { self.say(tf!("Настройки действуют, но не записались: {e}"), true) }
        }
        if wish != spoken {
            self.set_language(wish);
            if let Err(e) = env::save_language(wish) {
                self.say(tf!("Настройки действуют, но не записались: {e}"), true);
            }
        }
        if self.s.rules != was {
            if let Err(e) = save(self.s.rules) {
                self.say(tf!("Настройки действуют, но не записались: {e}"), true);
            }
        }
    }
}
