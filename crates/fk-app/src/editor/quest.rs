//! Окно квеста: вкладки как в Creation Kit.
use super::graph::Graph;
use super::*;
use fk_core::fragments::Slot;
use fk_core::quest::Parts;
use fk_core::tree::Val;

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum QTab {
    Data,
    Stages,
    Objectives,
    Aliases,
    Dialog,
    Scenes,
    Packages,
    Scripts,
}

pub struct QuestWin {
    pub key: Option<Key>,
    pub tab: QTab,
    pub(super) sel: usize,
    pub(super) empty: bool,
    pub(super) parts: Option<(Key, u64, bool, Parts)>,
    pub graph: Graph,
    pub(super) scene: Option<Key>,
    /// Выбранное в сцене: действие или фаза.
    pub(super) pick: ScenePick,
    pub(super) drag: Option<(usize, bool, i64, i64, f32)>,
}
#[derive(PartialEq, Clone, Copy, Default)]
pub enum ScenePick {
    #[default]
    None,
    Action(usize),
    Phase(usize),
    Actor(usize),
}
impl QuestWin {
    /// Готовые списки пора построить заново.
    pub(super) fn forget(&mut self) {
        self.parts = None;
    }
}
impl Default for QuestWin {
    fn default() -> QuestWin {
        QuestWin { key: None, tab: QTab::Stages, sel: 0, empty: true, parts: None, graph: Graph::default(), scene: None, pick: ScenePick::None, drag: None }
    }
}

pub(super) fn child<'a>(n: &'a tree::Node, k: &str) -> Option<&'a tree::Node> {
    n.children.iter().find(|c| c.key == k)
}
pub(super) fn int(n: &tree::Node, k: &str) -> i64 {
    child(n, k).and_then(|c| if let Some(Val::Int(i)) = c.val() { Some(*i) } else { None }).unwrap_or(0)
}
pub(super) fn txt(n: &tree::Node, k: &str) -> String {
    match child(n, k).and_then(|c| c.val()) {
        Some(Val::Str(s)) => s.clone(),
        Some(Val::LStr(_, Some(s))) => s.clone(),
        _ => String::new(),
    }
}
/// Одна строка без переводов, не длиннее `n` знаков.
pub(super) fn short(s: &str, n: usize) -> String {
    let s = s.replace(['\r', '\n'], " ");
    if s.chars().count() > n { s.chars().take(n - 1).chain(['…']).collect() } else { s }
}
fn set(p: String, v: i64) -> EOp {
    EOp::Set(p, EVal::Val(Val::Int(v)))
}

impl Editor {
    pub fn open_quest(&mut self, k: Key) {
        let Some(q) = self.s.quest_of(k) else { return self.say(t!("У записи не указан квест"), true) };
        if self.qw.key != Some(q) {
            self.qw = QuestWin { key: Some(q), tab: self.qw.tab, ..Default::default() };
        }
        match self.s.sig_of(k) {
            Some(s) if matches!(&s, b"DIAL" | b"INFO" | b"DLBR") => {
                self.qw.tab = QTab::Dialog;
                self.qw.graph.focus = Some(if s == *b"INFO" { self.s.parent(k).map_or(k, |p| p.0) } else { k });
            }
            Some(s) if s == *b"SCEN" => {
                self.qw.tab = QTab::Scenes;
                self.qw.scene = Some(k);
            }
            Some(s) if s == *b"PACK" => self.qw.tab = QTab::Packages,
            _ => {}
        }
        self.go(Mode::Quest);
    }
    pub(super) fn parts(&mut self, q: Key) -> Parts {
        let ready = matches!(self.refs, RefState::Ready(_));
        if self.qw.parts.as_ref().is_none_or(|p| (p.0, p.1) != (q, self.s.revision)) {
            // Без индекса ссылок придётся просмотреть все записи: в большой сборке это заметно, поэтому результат хранится.
            let r = if let RefState::Ready(r) = &self.refs { Some(&**r) } else { None };
            self.qw.parts = Some((q, self.s.revision, ready, self.s.quest_parts(q, r)));
        }
        self.qw.parts.as_ref().unwrap().3.clone()
    }

    pub(super) fn quest_ui(&mut self, ui: &mut Ui) {
        if self.qw.key.is_some_and(|k| !self.s.exists(k)) {
            self.qw = QuestWin::default();
        }
        if self.qw.key.is_none() {
            self.qw.key = self.current.and_then(|k| self.s.quest_of(k));
        }
        ui.horizontal(|ui| {
            let t = self.qw.key.map_or(t!("Выбрать квест…").to_string(), |k| self.s.describe(k));
            if ui.button(RichText::new(t).strong()).on_hover_text(t!("Выбрать другой квест")).clicked() {
                self.picker = Some(Picker::new(Target::Quest, &[*b"QUST"]));
            }
            if ui.button(t!("+ Квест")).clicked() {
                self.ask = Some(Ask::new(AskKind::Quest, String::new()));
            }
            if let Some(q) = self.qw.key {
                if ui.button(t!("Запись")).on_hover_text(t!("Показать запись квеста справа")).clicked() {
                    self.open(q);
                }
            }
        });
        let Some(q) = self.qw.key else {
            // Чаще всего нужен квест из своего плагина.
            let mine: Vec<Key> = self.s.rows.iter().filter(|r| r.alive && r.active && r.sig == *b"QUST").map(|r| r.key).collect();
            ui.add_space(8.0);
            ui.weak(if mine.is_empty() { t!("В активном плагине нет квестов: создайте новый или выберите чужой.").into() } else { tf!("Квесты активного плагина: {}", mine.len()) });
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, mine.len(), |ui, r| {
                for &k in &mine[r] {
                    if ui.link(self.s.describe(k)).clicked() {
                        self.open_quest(k);
                    }
                }
            });
            return;
        };
        let parts = self.parts(q);
        ui.horizontal_wrapped(|ui| {
            let tab = self.qw.tab;
            for (t, n) in [
                (QTab::Data, t!("Данные").to_string()), (QTab::Stages, t!("Стадии").into()), (QTab::Objectives, t!("Цели").into()), (QTab::Aliases, t!("Алиасы").into()), (QTab::Dialog, tf!("Диалоги ({})", parts.topics.len())),
                (QTab::Scenes, tf!("Сцены ({})", parts.scenes.len())), (QTab::Packages, tf!("Пакеты ({})", parts.packages.len())), (QTab::Scripts, t!("Скрипты квеста").into()),
            ] {
                ui.selectable_value(&mut self.qw.tab, t, n);
            }
            if tab != self.qw.tab {
                self.qw.sel = 0;
            }
        });
        ui.separator();
        match self.qw.tab {
            QTab::Data => self.quest_data(ui, q),
            QTab::Stages => self.quest_list(ui, q, "Stages"),
            QTab::Objectives => self.quest_list(ui, q, "Objectives"),
            QTab::Aliases => self.quest_list(ui, q, "Alias"),
            QTab::Dialog => self.graph_ui(ui, q, &parts),
            QTab::Scenes => self.scenes_ui(ui, q, &parts),
            QTab::Packages => self.packages_ui(ui, q, &parts),
            QTab::Scripts => self.quest_scripts(ui, q),
        }
    }

    /// Показать узлы записи обычной формой. `path` пустой — узел верхнего уровня.
    pub(super) fn nodes_form(&mut self, ui: &mut Ui, k: Key, p: u16, nodes: &[(&tree::Node, String)], names: Vec<String>) {
        let editable = self.s.sig_of(k).is_some_and(|s| schema().editable(s));
        let mut f = Form { s: &self.s, plugin: p, show_empty: self.qw.empty, filter: "", acts: vec![], fixed: false, names };
        ui.add_enabled_ui(editable, |ui| {
            ui.push_id(k, |ui| {
                for (n, path) in nodes {
                    f.node(ui, n, path, None);
                }
            });
        });
        let acts = f.acts;
        self.apply_acts(k, acts);
    }

    fn quest_data(&mut self, ui: &mut Ui, q: Key) {
        let Some((_, _, p, _, dec, _)) = self.decoded(q) else { return };
        let Ok(d) = &*dec else { return };
        let on = self.s.int_at(q, "General.Flags").unwrap_or(0) & fk_core::quest::START_ENABLED != 0;
        let mut x = on;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut x, "Start Game Enabled").on_hover_text(t!("Квест запускается вместе с игрой")).changed() {
                let v = self.s.int_at(q, "General.Flags").unwrap_or(0) ^ fk_core::quest::START_ENABLED;
                let r = self.s.edit(q, &[set("General.Flags".into(), v)]);
                self.done(r, |_| None);
            }
            if on {
                ui.weak(t!("файл Seq обновляется сам при каждом сохранении"));
            }
            ui.checkbox(&mut self.qw.empty, t!("пустые поля"));
        });
        let v: Vec<(&tree::Node, String)> = d.nodes.iter().filter(|n| !matches!(n.key, "Scripts" | "Stages" | "Objectives" | "ReferenceAlias" | "LocationAlias" | "Marker" | "NextAliasID")).map(|n| (n, n.key.to_string())).collect();
        egui::ScrollArea::vertical().id_salt("qdata").auto_shrink(false).show(ui, |ui| self.nodes_form(ui, q, p, &v, vec![]));
    }

    /// Список слева, выбранный элемент справа: стадии, цели, алиасы.
    fn quest_list(&mut self, ui: &mut Ui, q: Key, what: &str) {
        let Some((_, _, p, _, dec, _)) = self.decoded(q) else { return };
        let Ok(d) = &*dec else { return };
        let lists: &[&str] = if what == "Alias" { &["ReferenceAlias", "LocationAlias"] } else { std::slice::from_ref(&what) };
        let mut items: Vec<(&tree::Node, String, String)> = vec![];
        for l in lists {
            for (i, n) in tree::find(&d.nodes, l).map(|n| n.children.as_slice()).unwrap_or_default().iter().enumerate() {
                let t = match *l {
                    "Stages" => {
                        let log = child(n, "LogEntries").and_then(|l| l.children.iter().map(|e| txt(e, "LogEntry")).find(|t| !t.is_empty())).unwrap_or_default();
                        format!("{:<5} {}", child(n, "StageIndex").map_or(0, |s| int(s, "StageIndex")), short(&log, 60))
                    }
                    "Objectives" => format!("{:<5} {}", int(n, "ObjectiveIndex"), short(&txt(n, "DisplayText"), 60)),
                    _ => format!("{:<4} {}{}", int(n, "AliasID"), txt(n, "AliasName"), if *l == "LocationAlias" { t!(" · локация") } else { "" }),
                };
                items.push((n, format!("{l}[{i}]"), t));
            }
        }
        let numbers = |k: &str| -> i64 {
            items.iter().map(|(n, ..)| if k == "Stages" { child(n, "StageIndex").map_or(0, |s| int(s, "StageIndex")) } else { int(n, "ObjectiveIndex") }).max().map_or(10, |m| (m / 10 + 1) * 10)
        };
        let (mut ops, mut select) = (vec![], None);
        self.qw.sel = self.qw.sel.min(items.len().saturating_sub(1));
        egui::Panel::left(("qlist", what)).resizable(true).default_size(280.0).max_size(side(ui.available_width(), 260.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                match what {
                    "Stages" => {
                        if ui.button(t!("+ Стадия")).clicked() {
                            let n = items.len();
                            ops = vec![EOp::Add("Stages".into()), set(format!("Stages[{n}].StageIndex.StageIndex"), numbers("Stages")), EOp::Add(format!("Stages[{n}].LogEntries"))];
                            select = Some(n);
                        }
                    }
                    "Objectives" => {
                        if ui.button(t!("+ Цель")).clicked() {
                            let n = items.len();
                            ops = vec![EOp::Add("Objectives".into()), set(format!("Objectives[{n}].ObjectiveIndex"), numbers("Objectives"))];
                            select = Some(n);
                        }
                    }
                    _ => {
                        for (l, t, base) in [("ReferenceAlias", t!("+ Ссылка"), "Alias"), ("LocationAlias", t!("+ Локация"), "Location")] {
                            if ui.button(t).clicked() {
                                let have: Vec<String> = self.s.aliases(q).into_iter().map(|a| a.1).collect();
                                let name = (1..).map(|i| format!("{base}{i:02}")).find(|n| !have.contains(n)).unwrap();
                                let n = items.iter().filter(|i| i.1.starts_with(l)).count();
                                ops = vec![EOp::Add(l.into()), EOp::Set(format!("{l}[{n}].AliasName"), EVal::Val(Val::Str(name)))];
                                let refs = items.iter().filter(|i| i.1.starts_with("Ref")).count();
                                select = Some(if l == "ReferenceAlias" { refs } else { items.len() });
                            }
                        }
                    }
                }
                if let Some(i) = items.get(self.qw.sel) {
                    if ui.button(t!("Удалить")).clicked() {
                        ops = vec![EOp::Remove(i.1.clone())];
                    }
                }
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (i, (_, _, t)) in items.iter().enumerate() {
                    let r = ui.add(egui::Button::selectable(i == self.qw.sel, RichText::new(t).monospace()).truncate().min_size([ui.available_width(), 20.0].into()));
                    if r.clicked() {
                        self.qw.sel = i;
                    }
                }
            });
        });
        if !ops.is_empty() {
            let r = self.s.edit(q, &ops);
            if self.done(r, |_| None).is_some() {
                self.qw.sel = select.unwrap_or(self.qw.sel);
            }
            return;
        }
        let Some((n, path, _)) = items.get(self.qw.sel) else {
            ui.centered_and_justified(|ui| ui.weak(t!("Список пуст")));
            return;
        };
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().shrink2(egui::vec2(8.0, 0.0))));
        egui::ScrollArea::vertical().id_salt(("qitem", what, self.qw.sel)).auto_shrink(false).show(ui, |ui| {
            ui.checkbox(&mut self.qw.empty, t!("пустые поля"));
            if what == "Stages" {
                // Сам фрагмент привязан к записи журнала: показываем их рядом.
                let head: Vec<(&tree::Node, String)> = n.children.iter().filter(|c| c.key != "LogEntries").map(|c| (c, format!("{path}.{}", c.key))).collect();
                self.nodes_form(ui, q, p, &head, vec![]);
                let num = child(n, "StageIndex").map_or(0, |s| int(s, "StageIndex")) as u16;
                let logs = child(n, "LogEntries").map(|l| l.children.as_slice()).unwrap_or_default();
                for (j, l) in logs.iter().enumerate() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(tf!("Запись журнала {}", j + 1));
                        if ui.small_button("✕").on_hover_text(t!("Удалить запись журнала")).clicked() {
                            let r = self.s.edit(q, &[EOp::Remove(format!("{path}.LogEntries[{j}]"))]);
                            self.done(r, |_| None);
                        }
                    });
                    let body: Vec<(&tree::Node, String)> = l.children.iter().map(|c| (c, format!("{path}.LogEntries[{j}].{}", c.key))).collect();
                    self.nodes_form(ui, q, p, &body, vec![]);
                    self.fragment_box(ui, q, Slot::Stage(num, j as u32), t!("Код стадии"));
                }
                ui.separator();
                if ui.button(t!("+ Запись журнала")).clicked() {
                    let r = self.s.edit(q, &[EOp::Add(format!("{path}.LogEntries"))]);
                    self.done(r, |_| None);
                }
            } else {
                let body: Vec<(&tree::Node, String)> = n.children.iter().map(|c| (c, format!("{path}.{}", c.key))).collect();
                self.nodes_form(ui, q, p, &body, vec![]);
                if what == "Alias" {
                    let id = int(n, "AliasID");
                    if ui.button(t!("Где используется")).on_hover_text(t!("Условия, сцены, цели, пакеты, другие алиасы и свойства скриптов")).clicked() {
                        self.alias_seek(q, id, &txt(n, "AliasName"));
                    }
                    self.alias_scripts(ui, q, p, d, id);
                }
            }
            ui.add_space(30.0);
        });
    }

    fn alias_scripts(&mut self, ui: &mut Ui, q: Key, p: u16, d: &Decoded, id: i64) {
        ui.separator();
        let sc = d.nodes.iter().find(|n| n.key == "Scripts");
        let own = sc.and_then(|s| s.children.iter().enumerate().find(|(_, c)| c.key == "AliasScripts" && int(c, "Alias") == id));
        match own {
            Some((i, c)) => {
                let base = tree::child_path("Scripts", sc.unwrap(), i, c);
                if let Some(s) = child(c, "Scripts") {
                    self.nodes_form(ui, q, p, &[(s, format!("{base}.Scripts"))], vec![]);
                }
            }
            None => {
                if ui.button(t!("+ Скрипты алиаса")).clicked() {
                    let r = self.s.add_alias_scripts(q, id);
                    self.done(r, |_| None);
                }
            }
        }
    }

    fn packages_ui(&mut self, ui: &mut Ui, q: Key, parts: &Parts) {
        if ui.button(t!("+ Пакет")).clicked() {
            self.ask = Some(Ask::new(AskKind::Package(q), self.free_edid(q, "Package")));
        }
        let mut go = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Grid::new("packs").num_columns(2).striped(true).show(ui, |ui| {
                for &k in &parts.packages {
                    if ui.selectable_label(self.current == Some(k), self.s.describe(k)).clicked() {
                        go = Some(k);
                    }
                    ui.weak(self.s.form_of(k, "Counter.PackageTemplate").map_or(t!("без шаблона").into(), |t| tf!("шаблон: {}", self.s.row(t).map_or(String::new(), |r| r.edid.to_string()))));
                    ui.end_row();
                }
            });
        });
        if let Some(k) = go {
            self.open(k);
        }
    }

    fn quest_scripts(&mut self, ui: &mut Ui, q: Key) {
        let Some((_, _, p, _, dec, _)) = self.decoded(q) else { return };
        let Ok(d) = &*dec else { return };
        let Some(n) = d.nodes.iter().find(|n| n.key == "Scripts") else { return };
        ui.horizontal_wrapped(|ui| {
            for c in n.children.iter().filter(|c| c.key == "Script") {
                if ui.button(tf!("Открыть {}", c.label)).clicked() {
                    self.open_script(&c.label, None);
                }
            }
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.nodes_form(ui, q, p, &[(n, "Scripts".into())], vec![]));
    }

    /// Свободный EditorID: имя квеста, вид записи и номер.
    pub(super) fn free_edid(&self, q: Key, what: &str) -> String {
        let base = self.s.row(q).map(|r| r.edid.to_string()).unwrap_or_default();
        (1..).map(|i| format!("{base}{what}{i:02}")).find(|n| self.s.resolve(n).is_err()).unwrap()
    }
}
