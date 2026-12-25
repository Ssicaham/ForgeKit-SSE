//! Стыкуемые панели: каждую можно перетащить, поставить рядом с другой или вынести в отдельное окно.
use super::*;
use egui_dock::{DockArea, DockState, NodeIndex, OverlayStyle, Style, TabViewer, Translations};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Pane {
    Table,
    Record,
    Quest,
    Scripts,
    Story,
    Issues,
    Voice,
    Preview,
    Cells,
    World,
}
pub const PANES: [Pane; 10] = [Pane::Table, Pane::Record, Pane::Preview, Pane::Cells, Pane::World, Pane::Quest, Pane::Voice, Pane::Scripts, Pane::Story, Pane::Issues];
impl Pane {
    pub fn title(self) -> &'static str {
        match self {
            Pane::Table => t!("Таблица"),
            Pane::Record => t!("Запись"),
            Pane::Quest => t!("Квест"),
            Pane::Scripts => t!("Скрипты"),
            Pane::Story => t!("Менеджер сюжетов"),
            Pane::Voice => t!("Озвучка"),
            Pane::Issues => t!("Проверка"),
            Pane::Preview => t!("Просмотр"),
            Pane::Cells => t!("Ячейки"),
            Pane::World => t!("Окно мира"),
        }
    }
    /// Рабочее место: от него зависят горячие клавиши. Запись и проверка его не меняют.
    fn mode(self) -> Option<Mode> {
        Some(match self {
            Pane::Table => Mode::Table,
            Pane::Quest => Mode::Quest,
            Pane::Scripts => Mode::Scripts,
            Pane::Story => Mode::Story,
            Pane::Voice => Mode::Voice,
            Pane::World | Pane::Cells => Mode::World,
            Pane::Record | Pane::Issues | Pane::Preview => return None,
        })
    }
}
impl From<Mode> for Pane {
    fn from(m: Mode) -> Pane {
        match m {
            Mode::Table => Pane::Table,
            Mode::Quest => Pane::Quest,
            Mode::Scripts => Pane::Scripts,
            Mode::Story => Pane::Story,
            Mode::Voice => Pane::Voice,
            Mode::World => Pane::World,
        }
    }
}

pub struct Dock {
    state: DockState<Pane>,
    /// Панель, которую нужно показать после отрисовки кадра.
    want: Option<Pane>,
    focused: Option<Pane>,
    /// Последнее записанное расположение; `None` — на диск не пишем.
    saved: Option<String>,
}

/// Отступ содержимого от края окна.
const WINDOW_FRAME: egui::Vec2 = egui::vec2(7.0, 7.0);

fn layout() -> DockState<Pane> {
    let mut d = DockState::new(vec![Pane::Table, Pane::Quest, Pane::Scripts, Pane::Story]);
    let [_, right] = d.main_surface_mut().split_right(NodeIndex::root(), 0.635, vec![Pane::Record]);
    d.main_surface_mut().split_below(right, 0.62, vec![Pane::Preview]);
    d
}
fn path() -> std::path::PathBuf {
    env::config_dir().join("layout.ron")
}
/// Прочитать расположение. Незнакомое, неполное или с повторами отбрасывается.
fn parse(t: &str) -> Option<DockState<Pane>> {
    let mut d: DockState<Pane> = ron::from_str(t).ok()?;
    // Положение окон библиотека не сохраняет, но сохраняет место их содержимого.
    let windows: Vec<_> = d
        .iter_surfaces_indexed()
        .filter_map(|(i, s)| match s {
            egui_dock::Surface::Window(tree, _) => Some((i, tree.root_node()?.rect()?)),
            _ => None,
        })
        .collect();
    for (i, r) in windows {
        if let Some(w) = d.get_window_state_mut(i).filter(|_| r.is_finite() && r.is_positive()) {
            w.set_position(r.min - WINDOW_FRAME).set_size(r.size() + WINDOW_FRAME * 2.0);
        }
    }
    let all: Vec<Pane> = d.iter_all_tabs().map(|x| *x.1).collect();
    let once = all.iter().collect::<HashSet<_>>().len() == all.len();
    // Расположение могла записать другая сборка, где есть ещё не вышедшая панель.
    let known = crate::NEXT || !all.contains(&Pane::Voice);
    (once && known && all.contains(&Pane::Table)).then_some(d)
}
fn worded(mut d: DockState<Pane>) -> DockState<Pane> {
    let mut t = Translations::english();
    t.tab_context_menu.close_button = t!("Закрыть").into();
    t.tab_context_menu.eject_button = t!("В отдельное окно").into();
    t.tab_context_menu.hide_tab_bar_button = t!("Скрыть вкладки").into();
    t.tab_context_menu.show_tab_bar_button = t!("Показать вкладки").into();
    t.leaf.close_button_disabled_tooltip = t!("Здесь есть вкладка, которую закрыть нельзя").into();
    t.leaf.close_all_button = t!("Закрыть окно").into();
    t.leaf.close_all_button_disabled_tooltip = t!("Здесь есть вкладка, которую закрыть нельзя").into();
    t.leaf.minimize_button = t!("Свернуть").into();
    d.translations = t;
    d
}

impl Default for Dock {
    fn default() -> Dock {
        let saved = std::fs::read_to_string(path()).unwrap_or_default();
        Dock { state: worded(parse(&saved).unwrap_or_else(layout)), want: None, focused: None, saved: Some(saved) }
    }
}
impl Dock {
    pub(super) fn translate(&mut self) {
        let d = std::mem::replace(&mut self.state, DockState::new(vec![]));
        self.state = worded(d);
    }
    /// Эта панель сейчас в работе.
    pub fn is(&self, p: Pane) -> bool {
        self.focused == Some(p)
    }
    /// Обычное расположение, которое не читается с диска и туда не пишется.
    pub fn in_memory() -> Dock {
        Dock { state: worded(layout()), want: None, focused: None, saved: None }
    }
}

struct View<'a>(&'a mut Editor);
impl TabViewer for View<'_> {
    type Tab = Pane;
    fn id(&mut self, p: &mut Pane) -> egui::Id {
        egui::Id::unique(("pane", *p))
    }
    fn title(&mut self, p: &mut Pane) -> egui::WidgetText {
        p.title().into()
    }
    fn ui(&mut self, ui: &mut Ui, p: &mut Pane) {
        match p {
            Pane::Table => self.0.table_pane(ui),
            Pane::Record => self.0.record_pane(ui),
            Pane::Quest => self.0.quest_ui(ui),
            Pane::Scripts => self.0.scripts_ui(ui),
            Pane::Story => self.0.story_ui(ui),
            Pane::Voice => self.0.voice_ui(ui),
            Pane::Issues => self.0.issues_ui(ui),
            Pane::Preview => self.0.preview_ui(ui),
            Pane::Cells => self.0.cells_ui(ui),
            Pane::World => self.0.world_ui(ui),
        }
    }
    fn is_closeable(&self, p: &Pane) -> bool {
        *p != Pane::Table
    }
    // Таблицы и формы прокручиваются сами.
    fn scroll_bars(&self, _: &Pane) -> [bool; 2] {
        [false, false]
    }
}

impl Editor {
    /// Перейти к рабочему месту: показать его панель, даже если её закрыли.
    pub fn go(&mut self, m: Mode) {
        self.mode = m;
        self.dock.want = Some(m.into());
    }
    /// Открыть мир: ячейки под таблицей, окно мира рядом — как окна CK.
    pub fn go_world(&mut self) {
        // Окну мира нужно место: при первом открытии правая колонка уступает ему часть своего.
        let first = self.dock.state.find_tab(&Pane::World).is_none();
        if let (true, Some(egui_dock::Node::Horizontal(s))) = (first, self.dock.state.main_surface_mut().iter_mut().next()) {
            if (0.5..0.75).contains(&s.fraction) {
                s.fraction = 0.79;
            }
        }
        for p in [Pane::World, Pane::Cells] {
            self.dock.want = Some(p);
            self.apply_want();
        }
        self.go(Mode::World);
    }
    pub fn show_pane(&mut self, p: Pane) {
        self.dock.want = Some(p);
    }
    pub(super) fn dock_ui(&mut self, ui: &mut Ui) {
        self.apply_want();
        let mut state = std::mem::replace(&mut self.dock.state, DockState::new(vec![]));
        let mut style = Style::from_egui(ui.style());
        style.overlay = OverlayStyle { selection_color: ACCENT.linear_multiply(0.35), ..style.overlay };
        DockArea::new(&mut state).style(style).show_leaf_close_all_buttons(false).show_leaf_collapse_buttons(false).show_inside(ui, &mut View(self));
        let now = state.find_active_focused().map(|x| *x.1);
        self.dock.state = state;
        if now != self.dock.focused {
            self.dock.focused = now;
            if let Some(m) = now.and_then(|p| p.mode()).filter(|_| self.dock.want.is_none()) {
                self.mode = m;
            }
        }
        self.apply_want();
        // Расположение меняют мышью: сохраняем, когда её отпустили.
        if ui.input(|i| i.pointer.any_released()) {
            self.save_layout();
        }
    }
    fn apply_want(&mut self) {
        let Some(p) = self.dock.want.take() else { return };
        let d = &mut self.dock.state;
        if d.find_tab(&p).is_none() {
            match p {
                Pane::Record => drop(d.main_surface_mut().split_right(NodeIndex::root(), 0.635, vec![p])),
                Pane::Issues => drop(d.main_surface_mut().split_below(NodeIndex::root(), 0.75, vec![p])),
                Pane::Preview if d.find_tab(&Pane::Record).is_some() => {
                    let t = d.find_tab(&Pane::Record).unwrap();
                    let _ = d.split(t.node_path(), egui_dock::Split::Below, 0.62, egui_dock::Node::leaf(p));
                }
                Pane::World | Pane::Cells if d.find_tab(&Pane::Table).is_some() => {
                    let t = d.find_tab(&Pane::Table).unwrap();
                    let (side, part) = if p == Pane::World { (egui_dock::Split::Right, 0.3) } else { (egui_dock::Split::Below, 0.5) };
                    let _ = d.split(t.node_path(), side, part, egui_dock::Node::leaf(p));
                }
                // Рядом с таблицей: там рабочие места стоят изначально.
                _ => match d.find_tab(&Pane::Table) {
                    Some(t) => {
                        let _ = d.leaf_mut(t.node_path()).map(|l| l.append_tab(p));
                    }
                    None => d.push_to_first_leaf(p),
                },
            }
        }
        if let Some(t) = d.find_tab(&p) {
            let _ = d.set_active_tab(t);
            d.set_focused_node_and_surface(t.node_path());
            self.dock.focused = Some(p);
        }
    }
    fn save_layout(&mut self) {
        let Some(old) = &self.dock.saved else { return };
        let Ok(t) = ron::to_string(&self.dock.state) else { return };
        // То, что не прочитается обратно, не пишем.
        if t != *old && parse(&t).is_some() {
            let _ = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(path(), &t));
            self.dock.saved = Some(t);
        }
    }
    pub(super) fn view_menu(&mut self, ui: &mut Ui) {
        for p in PANES.into_iter().filter(|p| crate::NEXT || *p != Pane::Voice) {
            let at = self.dock.state.find_tab(&p);
            let mut on = at.is_some();
            if ui.add_enabled(p != Pane::Table, egui::Checkbox::new(&mut on, p.title())).changed() {
                match at {
                    Some(t) => drop(self.dock.state.remove_tab(t)),
                    None => self.dock.want = Some(p),
                }
                self.save_layout();
            }
        }
        ui.separator();
        if ui.button(t!("Вернуть обычное расположение")).clicked() {
            self.dock.state = worded(layout());
            self.dock.want = Some(self.mode.into());
            self.save_layout();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_is_kept_and_bad_files_are_ignored() {
        let mut d = layout();
        let t = d.find_tab(&Pane::Scripts).unwrap();
        d.detach_tab(t, egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(300.0, 200.0)));
        let t = ron::to_string(&d).unwrap();
        let back = parse(&t).expect("расположение не прочиталось обратно");
        assert_eq!((back.surfaces_count(), back.iter_all_tabs().count()), (d.surfaces_count(), 6));
        assert!(parse("").is_none() && parse("()").is_none() && parse(&t.replace("Quest", "Table")).is_none() && parse(&t.replace("Quest", "Unknown")).is_none());
        assert!(parse(&t.replace("Table", "Issues")).is_none(), "без таблицы работать нельзя");
    }
}
