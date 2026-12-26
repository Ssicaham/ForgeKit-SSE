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
        egui::Window::new(t!("Настройки")).open(&mut self.options).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            crate::language_box(ui, &mut wish);
            ui.separator();
            Editor::handling_ui(ui, &mut hand);
            if ui.button(t!("Клавиши…")).on_hover_text(t!("Свои клавиши для любой команды")).clicked() { self.keymap.open = true }
            ui.separator();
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
