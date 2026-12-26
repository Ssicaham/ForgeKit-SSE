//! Окно квеста: вкладки как в Creation Kit.
use super::graph::Graph;
use super::*;
use fk_core::fragments::Slot;
use fk_core::quest::Parts;
use fk_core::tree::Val;
use std::collections::{HashMap, HashSet};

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
    /// Выбрана строка группы алиасов: (это локация, база имени).
    pub(super) alias_group: Option<(bool, String)>,
    /// Развёрнутые группы алиасов: ключ «r:база» или «l:база».
    pub(super) alias_open: std::collections::HashSet<String>,
    /// Открытое окно «Новая группа» или «Добавить в группу».
    pub(super) alias_dlg: Option<AliasDlg>,
}

/// Окно работы с группой алиасов.
pub(super) enum AliasDlg {
    New { base: String, count: u32, loc: bool, picked: std::collections::HashSet<i64>, err: Option<String> },
    Add { loc: bool, base: String, picked: std::collections::HashSet<i64>, err: Option<String> },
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
        QuestWin { key: None, tab: QTab::Stages, sel: 0, empty: true, parts: None, graph: Graph::default(), scene: None, pick: ScenePick::None, drag: None, alias_group: None, alias_open: std::collections::HashSet::new(), alias_dlg: None }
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

/// Имя алиаса без хвостовых цифр: `Slot01` → `("Slot", 1)`, `Slot_01` → `("Slot_", 1)`.
fn alias_split(name: &str) -> Option<(&str, u32)> {
    let b = name.as_bytes();
    let mut i = b.len();
    while i > 0 && b[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == b.len() || i == 0 {
        return None;
    }
    Some((&name[..i], name[i..].parse::<u32>().ok()?))
}
/// Минимум две цифры; номера от 100 сами получаются длиннее (`Slot100`).
fn alias_width(_last: u32) -> usize {
    2
}
fn alias_fmt(base: &str, n: u32, width: usize) -> String {
    format!("{base}{n:0width$}")
}
fn alias_open_key(k: &(bool, String)) -> String {
    format!("{}:{}", if k.0 { 'l' } else { 'r' }, k.1)
}
fn remap_path(path: &str, from: &str, to: &str) -> Option<String> {
    let rest = path.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('.') || rest.starts_with('[')).then(|| format!("{to}{rest}"))
}
fn remap_op(op: &EOp, from: &str, to: &str) -> Option<EOp> {
    Some(match op {
        EOp::Set(p, v) => EOp::Set(remap_path(p, from, to)?, v.clone()),
        EOp::Add(p) => EOp::Add(remap_path(p, from, to)?),
        EOp::Remove(p) => EOp::Remove(remap_path(p, from, to)?),
        EOp::AddScript(p, n) => EOp::AddScript(remap_path(p, from, to)?, n.clone()),
        EOp::AddProp(p, n, t) => EOp::AddProp(remap_path(p, from, to)?, n.clone(), *t),
    })
}

struct AliasRow<'a> {
    node: &'a tree::Node,
    path: String,
    id: i64,
    name: String,
    loc: bool,
    num: Option<u32>,
    base: Option<String>,
}
fn alias_rows<'a>(d: &'a Decoded) -> Vec<AliasRow<'a>> {
    let mut out = vec![];
    for (list, loc) in [("ReferenceAlias", false), ("LocationAlias", true)] {
        let Some(n) = tree::find(&d.nodes, list) else { continue };
        for (i, c) in n.children.iter().enumerate() {
            let name = txt(c, "AliasName");
            let (num, base) = match alias_split(&name) {
                Some((b, n)) => (Some(n), Some(b.to_string())),
                None => (None, None),
            };
            out.push(AliasRow { node: c, path: format!("{list}[{i}]"), id: int(c, "AliasID"), name, loc, num, base });
        }
    }
    out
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
            QTab::Aliases => self.quest_aliases(ui, q),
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

    /// Алиасы квеста: плоский список с автоматическими группами по имени `БазаNN`.
    fn quest_aliases(&mut self, ui: &mut Ui, q: Key) {
        let Some((_, _, p, _, dec, _)) = self.decoded(q) else { return };
        let Ok(d) = &*dec else { return };
        let rows = alias_rows(d);
        let mut groups: HashMap<(bool, String), Vec<usize>> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            if let (Some(base), Some(_)) = (&r.base, r.num) {
                groups.entry((r.loc, base.clone())).or_default().push(i);
            }
        }
        for v in groups.values_mut() {
            v.sort_by_key(|&i| (rows[i].num.unwrap_or(0), rows[i].id));
        }
        groups.retain(|_, v| v.len() >= 2);
        if self.qw.alias_group.as_ref().is_some_and(|g| !groups.contains_key(g)) {
            self.qw.alias_group = None;
        }
        self.qw.sel = self.qw.sel.min(rows.len().saturating_sub(1));

        let (mut ops, mut select, mut reset_group) = (vec![], None, false);
        let mut del_alias: Option<usize> = None;
        let mut del_group: Option<(bool, String)> = None;
        let mut open_new_group = false;
        let mut toggle_open: Option<String> = None;
        egui::Panel::left(("qlist", "Alias")).resizable(true).default_size(300.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (l, label, base) in [("ReferenceAlias", t!("+ Ссылка"), "Alias"), ("LocationAlias", t!("+ Локация"), "Location")] {
                    if ui.button(label).clicked() {
                        let have: Vec<String> = self.s.aliases(q).into_iter().map(|a| a.1).collect();
                        let name = (1..).map(|i| format!("{base}{i:02}")).find(|n| !have.contains(n)).unwrap();
                        let loc = l == "LocationAlias";
                        let n = rows.iter().filter(|r| r.loc == loc).count();
                        ops = vec![EOp::Add(l.into()), EOp::Set(format!("{l}[{n}].AliasName"), EVal::Val(Val::Str(name)))];
                        select = Some(rows.iter().take_while(|r| !r.loc).count().min(rows.len()) + if loc { rows.iter().filter(|r| r.loc).count() } else { 0 });
                        reset_group = true;
                    }
                }
                if ui.button(t!("+ Группа")).on_hover_text(t!("Несколько алиасов с общей базой и номером: Slot00, Slot01…")).clicked() {
                    open_new_group = true;
                }
                let can_del = self.qw.alias_group.is_some() || !rows.is_empty();
                if ui.add_enabled(can_del, egui::Button::new(t!("Удалить"))).clicked() {
                    if let Some(g) = &self.qw.alias_group {
                        del_group = Some(g.clone());
                    } else if rows.get(self.qw.sel).is_some() {
                        del_alias = Some(self.qw.sel);
                    }
                }
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let mut drawn: HashSet<(bool, String)> = HashSet::new();
                for (i, r) in rows.iter().enumerate() {
                    if let Some(base) = &r.base {
                        let key = (r.loc, base.clone());
                        if let Some(members) = groups.get(&key) {
                            if !drawn.insert(key.clone()) {
                                continue;
                            }
                            let ok = alias_open_key(&key);
                            let open = self.qw.alias_open.contains(&ok);
                            let selected = self.qw.alias_group.as_ref() == Some(&key);
                            ui.horizontal(|ui| {
                                let arrow = if open { "▼" } else { "►" };
                                if ui.add(egui::Button::new(arrow).frame(false).small()).on_hover_text(t!("Свернуть или развернуть")).clicked() {
                                    toggle_open = Some(ok.clone());
                                }
                                let t = format!("{} ({}){}", base, members.len(), if r.loc { t!(" · локация") } else { "" });
                                let resp = ui.add(egui::Button::selectable(selected, RichText::new(t).monospace()).truncate().min_size([(ui.available_width() - 20.0).max(60.0), 20.0].into()));
                                if resp.clicked() {
                                    self.qw.alias_open.insert(ok.clone());
                                    self.qw.alias_group = Some(key.clone());
                                }
                            });
                            if open {
                                ui.indent(("alias_members", &key), |ui| {
                                    for &m in members {
                                        let row = &rows[m];
                                        let sel = self.qw.alias_group.is_none() && self.qw.sel == m;
                                        let t = format!("{:<4} {}{}", row.id, row.name, if row.loc { t!(" · локация") } else { "" });
                                        let resp = ui.add(egui::Button::selectable(sel, RichText::new(t).monospace()).truncate().min_size([ui.available_width(), 20.0].into()));
                                        if resp.clicked() {
                                            self.qw.sel = m;
                                            self.qw.alias_group = None;
                                        }
                                    }
                                });
                            }
                            continue;
                        }
                    }
                    let sel = self.qw.alias_group.is_none() && self.qw.sel == i;
                    let t = format!("{:<4} {}{}", r.id, r.name, if r.loc { t!(" · локация") } else { "" });
                    let resp = ui.add(egui::Button::selectable(sel, RichText::new(t).monospace()).truncate().min_size([ui.available_width(), 20.0].into()));
                    if resp.clicked() {
                        self.qw.sel = i;
                        self.qw.alias_group = None;
                    }
                }
            });
        });
        if let Some(k) = toggle_open {
            if !self.qw.alias_open.remove(&k) {
                self.qw.alias_open.insert(k);
            }
        }
        if open_new_group {
            self.qw.alias_dlg = Some(AliasDlg::New { base: String::new(), count: 2, loc: false, picked: HashSet::new(), err: None });
        }
        if !ops.is_empty() {
            let r = self.s.edit(q, &ops);
            if self.done(r, |_| None).is_some() {
                self.qw.sel = select.unwrap_or(self.qw.sel);
                if reset_group {
                    self.qw.alias_group = None;
                }
            }
            return;
        }
        if let Some(i) = del_alias {
            if let Some(r) = rows.get(i) {
                let r = self.s.edit(q, &[EOp::Remove(r.path.clone())]);
                self.done(r, |_| None);
                return;
            }
        }
        if let Some((loc, base)) = del_group {
            if let Err(e) = self.alias_delete_group(q, loc, &base) {
                self.say(e, true);
            }
            return;
        }
        let selected_group = self.qw.alias_group.clone().filter(|g| groups.contains_key(g));
        if let Some(g) = selected_group {
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().shrink2(egui::vec2(8.0, 0.0))));
            egui::ScrollArea::vertical().id_salt(("qgroup", q, &g)).auto_shrink(false).show(ui, |ui| self.alias_group_panel(ui, q, p, d, &rows, &g, &groups));
        } else {
            let Some(row) = rows.get(self.qw.sel) else {
                ui.centered_and_justified(|ui| ui.weak(t!("Список пуст")));
                self.alias_dialog_ui(ui.ctx().clone(), q);
                return;
            };
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().shrink2(egui::vec2(8.0, 0.0))));
            egui::ScrollArea::vertical().id_salt(("qitem", "Alias", self.qw.sel)).auto_shrink(false).show(ui, |ui| {
                ui.checkbox(&mut self.qw.empty, t!("пустые поля"));
                let body: Vec<(&tree::Node, String)> = row.node.children.iter().map(|c| (c, format!("{}.{}", row.path, c.key))).collect();
                self.nodes_form(ui, q, p, &body, vec![]);
                self.alias_scripts(ui, q, p, d, row.id);
                ui.add_space(30.0);
            });
        }
        self.alias_dialog_ui(ui.ctx().clone(), q);
    }

    /// Правая часть для выбранной группы алиасов: общие поля и скрипты сразу у всех участников.
    fn alias_group_panel(&mut self, ui: &mut Ui, q: Key, p: u16, d: &Decoded, rows: &[AliasRow], key: &(bool, String), groups: &HashMap<(bool, String), Vec<usize>>) {
        let Some(members) = groups.get(key) else { return };
        let Some(&tmpl_idx) = members.first() else { return };
        let tmpl = &rows[tmpl_idx];
        let prefixes: Vec<String> = members.iter().map(|&i| rows[i].path.clone()).collect();
        let (mut rename_base, mut set_count, mut norm, mut open_add) = (None, None, false, false);
        ui.checkbox(&mut self.qw.empty, t!("пустые поля"));
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Базовое имя:"));
            let id = ui.scope_id().with(("alias_base", q, key.0, &key.1));
            let mut draft: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| key.1.clone());
            let r = named(ui.add(egui::TextEdit::singleline(&mut draft).desired_width(140.0)), t!("Базовое имя"));
            if r.lost_focus() && draft.trim() != key.1 {
                rename_base = Some(draft.trim().to_string());
                ui.data_mut(|d| d.remove::<String>(id));
            } else if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, draft));
            }
            ui.label(t!("Количество:"));
            let cid = ui.scope_id().with(("alias_count", q, key.0, &key.1, members.len()));
            let mut cdraft: String = ui.data_mut(|d| d.get_temp(cid)).unwrap_or_else(|| members.len().to_string());
            let r = named(ui.add(egui::TextEdit::singleline(&mut cdraft).desired_width(50.0)), t!("Количество"));
            if r.lost_focus() && cdraft.trim() != members.len().to_string() {
                if let Ok(n) = cdraft.trim().parse::<usize>() {
                    if n >= 1 {
                        set_count = Some(n);
                    }
                }
                ui.data_mut(|d| d.remove::<String>(cid));
            } else if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(cid, cdraft));
            }
            if ui.button(t!("Упорядочить")).on_hover_text(t!("Перенумеровать участников подряд с 00, не меняя их номера AliasID")).clicked() {
                norm = true;
            }
            if ui.button(t!("+ В группу…")).on_hover_text(t!("Переименовать выбранные существующие алиасы в эту группу")).clicked() {
                open_add = true;
            }
        });
        let canonical = members.iter().enumerate().all(|(j, &i)| rows[i].num == Some(j as u32));
        if canonical {
            ui.weak(tf!("Номера: 00…{:02}; правки полей применяются ко всем участникам.", members.len().saturating_sub(1)));
        } else {
            ui.colored_label(ACCENT, t!("Нумерация не 00…NN-1 подряд: нажмите «Упорядочить» или измените количество. Правки полей применяются ко всем участникам."));
        }
        if let Some(base) = rename_base {
            if let Err(e) = self.alias_rename_base(q, key.0, &key.1, &base) {
                self.say(e, true);
            } else {
                let nk = (key.0, base.clone());
                self.qw.alias_open.insert(alias_open_key(&nk));
                self.qw.alias_group = Some(nk);
            }
            return;
        }
        if let Some(n) = set_count {
            if let Err(e) = self.alias_set_count(q, key.0, &key.1, n) {
                self.say(e, true);
            }
            return;
        }
        if norm {
            let n = members.len();
            if let Err(e) = self.alias_set_count(q, key.0, &key.1, n) {
                self.say(e, true);
            }
            return;
        }
        if open_add {
            self.qw.alias_dlg = Some(AliasDlg::Add { loc: key.0, base: key.1.clone(), picked: HashSet::new(), err: None });
        }
        ui.separator();
        let nodes: Vec<(&tree::Node, String)> = tmpl.node.children.iter().filter(|c| !matches!(c.key, "AliasID" | "AliasName")).map(|c| (c, format!("{}.{}", tmpl.path, c.key))).collect();
        self.nodes_form_group(ui, q, p, &tmpl.path, &prefixes, &nodes);
        ui.separator();
        self.alias_scripts_group(ui, q, p, d, rows, members);
    }

    /// Общая форма нескольких алиасов: менять поля первого, а правки раздавать всем.
    fn nodes_form_group(&mut self, ui: &mut Ui, k: Key, p: u16, tmpl: &str, members: &[String], nodes: &[(&tree::Node, String)]) {
        let editable = self.s.sig_of(k).is_some_and(|s| schema().editable(s));
        let acts = {
            let mut f = Form { s: &self.s, plugin: p, show_empty: self.qw.empty, filter: "", acts: vec![], fixed: false, names: vec![] };
            ui.add_enabled_ui(editable, |ui| {
                ui.push_id((k, tmpl), |ui| {
                    for (n, path) in nodes {
                        f.node(ui, n, path, None);
                    }
                });
            });
            f.acts
        };
        self.apply_group_acts(k, tmpl, members, acts);
    }

    fn apply_group_acts(&mut self, k: Key, tmpl: &str, members: &[String], acts: Vec<Act>) {
        let mut ops = vec![];
        let mut follow = vec![];
        for a in acts {
            match a {
                Act::Op(list) => {
                    for m in members {
                        for o in &list {
                            if let Some(x) = remap_op(o, tmpl, m) {
                                ops.push(x);
                            }
                        }
                    }
                }
                Act::Pick { path, sigs, add } => match add {
                    Some((l, i, tail)) => {
                        let mapped: Vec<(String, usize, String)> = members.iter().filter_map(|m| remap_path(&l, tmpl, m).map(|p| (p, i, tail.clone()))).collect();
                        if !mapped.is_empty() {
                            let t = Target::GroupList(k, mapped);
                            if refs::wants_ref(&sigs) {
                                self.pick_ref(t, None);
                            } else {
                                self.picker = Some(Picker::new(t, &sigs));
                            }
                        }
                    }
                    None => {
                        let mapped: Vec<String> = members.iter().filter_map(|m| remap_path(&path, tmpl, m)).collect();
                        if !mapped.is_empty() {
                            let t = Target::GroupField(k, mapped);
                            if refs::wants_ref(&sigs) {
                                self.pick_ref(t, None);
                            } else {
                                self.picker = Some(Picker::new(t, &sigs));
                            }
                        }
                    }
                },
                Act::Script(path) => {
                    let paths: Vec<String> = members.iter().filter_map(|m| remap_path(&path, tmpl, m)).collect();
                    match &self.lib {
                        Some(l) => self.script = Some(ScriptDlg::script_many(k, paths, l)),
                        None => self.say(t!("Список скриптов ещё читается, повторите через пару секунд"), false),
                    }
                }
                Act::Prop(path, name, have) => {
                    let paths: Vec<String> = members.iter().filter_map(|m| remap_path(&path, tmpl, m)).collect();
                    match &self.lib {
                        Some(l) => self.script = Some(ScriptDlg::prop_many(k, paths, name, have, l)),
                        None => self.say(t!("Список скриптов ещё читается, повторите через пару секунд"), false),
                    }
                }
                other => follow.push(other),
            }
        }
        if !ops.is_empty() {
            let r = self.s.edit(k, &ops);
            self.done(r, |_| None);
        }
        if !follow.is_empty() {
            self.apply_acts(k, follow);
        }
    }

    /// Скрипты алиасов группы: показываем блок первого участника, правим у всех.
    fn alias_scripts_group(&mut self, ui: &mut Ui, q: Key, p: u16, d: &Decoded, rows: &[AliasRow], members: &[usize]) {
        ui.strong(t!("Скрипты алиасов"));
        let Some(sc) = d.nodes.iter().find(|n| n.key == "Scripts") else {
            if ui.button(t!("+ Скрипты алиаса")).clicked() {
                let ids: Vec<i64> = members.iter().map(|&i| rows[i].id).collect();
                let r = self.s.add_alias_scripts_many(q, &ids);
                self.done(r, |_| None);
            }
            return;
        };
        let index_of = |id: i64| sc.children.iter().enumerate().find(|(_, c)| c.key == "AliasScripts" && int(c, "Alias") == id).map(|(i, _)| i);
        let tmpl = &rows[members[0]];
        let tmpl_idx = index_of(tmpl.id);
        let missing: Vec<i64> = members.iter().map(|&i| rows[i].id).filter(|id| index_of(*id).is_none()).collect();
        if tmpl_idx.is_none() || !missing.is_empty() {
            let label = if tmpl_idx.is_none() { t!("+ Скрипты алиаса") } else { t!("+ Скрипты алиаса остальным участникам") };
            if ui.button(label).clicked() {
                let r = self.s.add_alias_scripts_many(q, &missing);
                self.done(r, |_| None);
            }
            if tmpl_idx.is_none() {
                return;
            }
        }
        let Some(ti) = tmpl_idx else { return };
        let entry = &sc.children[ti];
        let Some(s_node) = child(entry, "Scripts") else { return };
        let tmpl_prefix = format!("{}.Scripts", tree::child_path("Scripts", sc, ti, entry));
        let prefixes: Vec<String> = members.iter().filter_map(|&i| {
            let id = rows[i].id;
            let mi = index_of(id)?;
            Some(format!("{}.Scripts", tree::child_path("Scripts", sc, mi, &sc.children[mi])))
        }).collect();
        if prefixes.len() != members.len() {
            return;
        }
        let nodes = [(s_node, tmpl_prefix.clone())];
        self.nodes_form_group(ui, q, p, &tmpl_prefix, &prefixes, &nodes);
    }

    fn alias_names_used(&self, q: Key, except: &HashSet<i64>) -> HashSet<String> {
        self.s.aliases(q).into_iter().filter(|a| !except.contains(&a.0)).map(|a| a.1.to_lowercase()).collect()
    }
    fn alias_check_names(used: &HashSet<String>, names: &[String]) -> Result<(), String> {
        let mut seen = HashSet::new();
        for n in names {
            let l = n.to_lowercase();
            if used.contains(&l) {
                return Err(tf!("имя {n} уже занято другим алиасом"));
            }
            if !seen.insert(l) {
                return Err(tf!("имя {n} повторяется в группе"));
            }
        }
        Ok(())
    }
    fn alias_base_ok(base: &str) -> Result<(), String> {
        if base.trim().is_empty() || base.ends_with(|c: char| c.is_ascii_digit()) {
            return Err(t!("Имя базы не должно быть пустым и заканчиваться цифрой").into());
        }
        Ok(())
    }
    fn alias_members_of(&self, q: Key, loc: bool, base: &str) -> Vec<(i64, String, u32)> {
        let mut v: Vec<(i64, String, u32)> = self.s.aliases(q).into_iter().filter_map(|(id, name, l)| {
            if l != loc {
                return None;
            }
            let (b, n) = alias_split(&name)?;
            (b == base).then_some((id, name, n))
        }).collect();
        v.sort_by_key(|(id, _, n)| (*n, *id));
        v
    }
    fn alias_group_apply(&mut self, q: Key, renames: &[(i64, String)], removes: &[i64], adds: &[(i64, String)]) -> Result<(), String> {
        let what = tf!("{}: группа алиасов", self.s.describe(q));
        self.s.alias_group_edit(q, what, renames, removes, adds).map(|_| ()).map_err(|e| format!("{e:#}"))
    }
    fn alias_rename_base(&mut self, q: Key, loc: bool, old_base: &str, new_base: &str) -> Result<(), String> {
        Self::alias_base_ok(new_base)?;
        if new_base == old_base {
            return Ok(());
        }
        let members = self.alias_members_of(q, loc, old_base);
        if members.is_empty() {
            return Ok(());
        }
        let width = alias_width((members.len() as u32).saturating_sub(1));
        let names: Vec<String> = (0..members.len()).map(|i| alias_fmt(new_base, i as u32, width)).collect();
        let except: HashSet<i64> = members.iter().map(|m| m.0).collect();
        let used = self.alias_names_used(q, &except);
        Self::alias_check_names(&used, &names)?;
        let renames: Vec<(i64, String)> = members.iter().zip(names).filter(|(m, n)| m.1 != **n).map(|(m, n)| (m.0, n)).collect();
        self.alias_group_apply(q, &renames, &[], &[])
    }
    fn alias_set_count(&mut self, q: Key, loc: bool, base: &str, target: usize) -> Result<(), String> {
        if target == 0 {
            return Err(t!("Количество должно быть не меньше 1").into());
        }
        let members = self.alias_members_of(q, loc, base);
        if members.is_empty() {
            return Ok(());
        }
        let width = alias_width((target as u32).saturating_sub(1));
        let names: Vec<String> = (0..target).map(|i| alias_fmt(base, i as u32, width)).collect();
        let except: HashSet<i64> = members.iter().map(|m| m.0).collect();
        let used = self.alias_names_used(q, &except);
        Self::alias_check_names(&used, &names)?;
        let c = members.len();
        let renames: Vec<(i64, String)> = members.iter().take(target.min(c)).zip(names.iter()).filter(|(m, n)| m.1 != **n).map(|(m, n)| (m.0, n.clone())).collect();
        let removes: Vec<i64> = if c > target { members[target..].iter().map(|m| m.0).collect() } else { vec![] };
        let template = members[0].0;
        let adds: Vec<(i64, String)> = if target > c { names[c..].iter().map(|n| (template, n.clone())).collect() } else { vec![] };
        self.alias_group_apply(q, &renames, &removes, &adds)
    }
    fn alias_add_picked(&mut self, q: Key, loc: bool, base: &str, picked: &HashSet<i64>) -> Result<(), String> {
        let members = self.alias_members_of(q, loc, base);
        let have: HashSet<i64> = members.iter().map(|m| m.0).collect();
        let mut extra: Vec<(i64, String)> = self.s.aliases(q).into_iter().filter(|(id, _, l)| *l == loc && picked.contains(id) && !have.contains(id)).map(|(id, n, _)| (id, n)).collect();
        if extra.is_empty() {
            return Ok(());
        }
        extra.sort_by_key(|(id, _)| *id);
        let mut order: Vec<(i64, String)> = members.iter().map(|(id, n, _)| (*id, n.clone())).collect();
        order.extend(extra);
        let width = alias_width((order.len() as u32).saturating_sub(1));
        let names: Vec<String> = (0..order.len()).map(|i| alias_fmt(base, i as u32, width)).collect();
        let except: HashSet<i64> = order.iter().map(|m| m.0).collect();
        let used = self.alias_names_used(q, &except);
        Self::alias_check_names(&used, &names)?;
        let renames: Vec<(i64, String)> = order.iter().zip(names).filter(|(m, n)| m.1 != *n).map(|(m, n)| (m.0, n)).collect();
        self.alias_group_apply(q, &renames, &[], &[])
    }
    fn alias_new_group(&mut self, q: Key, base: &str, count: u32, loc: bool, picked: &HashSet<i64>) -> Result<(), String> {
        Self::alias_base_ok(base)?;
        let target = count as usize;
        let mut selected: Vec<(i64, String)> = self.s.aliases(q).into_iter().filter(|(id, name, l)| {
            *l == loc && (picked.contains(id) || alias_split(name).is_some_and(|(b, _)| b == base))
        }).map(|(id, n, _)| (id, n)).collect();
        selected.sort_by_key(|(id, _)| *id);
        if selected.len() > target {
            return Err(tf!("Выбрано алиасов больше, чем количество ({})", selected.len()));
        }
        let width = alias_width((target as u32).saturating_sub(1));
        let names: Vec<String> = (0..target).map(|i| alias_fmt(base, i as u32, width)).collect();
        let except: HashSet<i64> = selected.iter().map(|m| m.0).collect();
        let used = self.alias_names_used(q, &except);
        Self::alias_check_names(&used, &names)?;
        let what = tf!("{}: группа алиасов", self.s.describe(q));
        if selected.is_empty() {
            self.s.new_alias_group(q, what, loc, &names).map(|_| ()).map_err(|e| format!("{e:#}"))
        } else {
            let template = selected[0].0;
            let renames: Vec<(i64, String)> = selected.iter().zip(names.iter()).filter(|(m, n)| m.1 != **n).map(|(m, n)| (m.0, n.clone())).collect();
            let adds: Vec<(i64, String)> = if target > selected.len() { names[selected.len()..].iter().map(|n| (template, n.clone())).collect() } else { vec![] };
            self.s.alias_group_edit(q, what, &renames, &[], &adds).map(|_| ()).map_err(|e| format!("{e:#}"))
        }
    }
    fn alias_delete_group(&mut self, q: Key, loc: bool, base: &str) -> Result<(), String> {
        let members = self.alias_members_of(q, loc, base);
        if members.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = members.iter().map(|m| m.0).collect();
        let what = tf!("{}: удалить группу алиасов", self.s.describe(q));
        self.s.alias_group_edit(q, what, &[], &ids, &[]).map(|_| ()).map_err(|e| format!("{e:#}"))
    }

    fn alias_dialog_ui(&mut self, ctx: egui::Context, q: Key) {
        let Some(mut dlg) = self.qw.alias_dlg.take() else { return };
        let all = self.s.aliases(q);
        let title = match &dlg {
            AliasDlg::New { .. } => t!("Новая группа алиасов").to_string(),
            AliasDlg::Add { base, .. } => tf!("Добавить в группу {}", base),
        };
        let mut open = true;
        let mut commit = false;
        let mut cancel = false;
        egui::Window::new(title).id(egui::Id::unique("alias_dlg")).open(&mut open).collapsible(false).resizable(false).default_width(420.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(&ctx, |ui| match &mut dlg {
            AliasDlg::New { base, count, loc, picked, err, .. } => {
                ui.horizontal(|ui| {
                    ui.label(t!("Базовое имя:"));
                    named(ui.add(egui::TextEdit::singleline(base).desired_width(140.0)), t!("Базовое имя"));
                    ui.label(t!("Количество:"));
                    named(ui.add(egui::DragValue::new(count).range(1..=999)), t!("Количество"));
                });
                let old = *loc;
                ui.horizontal(|ui| {
                    ui.label(t!("Вид:"));
                    ui.radio_value(loc, false, t!("Ссылка"));
                    ui.radio_value(loc, true, t!("Локация"));
                });
                if *loc != old {
                    picked.clear();
                }
                let auto = all.iter().filter(|(_, n, l)| *l == *loc && alias_split(n).is_some_and(|(b, _)| b == base.trim())).count();
                ui.weak(tf!("Подхвачены по имени: {}", auto));
                ui.separator();
                ui.label(t!("Добавить ещё существующие:"));
                ui.weak(t!("если отметить, они будут переименованы в эту группу"));
                let cand: Vec<&(i64, String, bool)> = all.iter().filter(|(_, n, l)| *l == *loc && !alias_split(n).is_some_and(|(b, _)| b == base.trim())).collect();
                egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (id, n, _) in cand {
                        let mut on = picked.contains(id);
                        if ui.checkbox(&mut on, format!("{:<4} {}", id, n)).changed() {
                            if on {
                                picked.insert(*id);
                            } else {
                                picked.remove(id);
                            }
                        }
                    }
                });
                if let Some(e) = err {
                    ui.colored_label(ERR, e);
                }
                ui.horizontal(|ui| {
                    if ui.button(t!("Создать")).clicked() {
                        commit = true;
                    }
                    if ui.button(t!("Отмена")).clicked() {
                        cancel = true;
                    }
                });
            }
            AliasDlg::Add { loc, base, picked, err, .. } => {
                ui.label(tf!("Группа {}", base));
                ui.weak(t!("Отмеченные алиасы будут переименованы в эту группу с сохранением полей и скриптов."));
                let cand: Vec<&(i64, String, bool)> = all.iter().filter(|(_, n, l)| *l == *loc && !alias_split(n).is_some_and(|(b, _)| b == base)).collect();
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (id, n, _) in cand {
                        let mut on = picked.contains(id);
                        if ui.checkbox(&mut on, format!("{:<4} {}", id, n)).changed() {
                            if on {
                                picked.insert(*id);
                            } else {
                                picked.remove(id);
                            }
                        }
                    }
                });
                if let Some(e) = err {
                    ui.colored_label(ERR, e);
                }
                ui.horizontal(|ui| {
                    if ui.button(t!("Добавить в группу")).clicked() {
                        commit = true;
                    }
                    if ui.button(t!("Отмена")).clicked() {
                        cancel = true;
                    }
                });
            }
        });
        if commit {
            let res = match &dlg {
                AliasDlg::New { base, count, loc, picked, .. } => {
                    let b = base.trim().to_string();
                    self.alias_new_group(q, &b, *count, *loc, picked).map(|_| (*loc, b))
                }
                AliasDlg::Add { loc, base, picked, .. } => self.alias_add_picked(q, *loc, base, picked).map(|_| (*loc, base.clone())),
            };
            match res {
                Ok((loc, base)) => {
                    let k = (loc, base);
                    self.qw.alias_open.insert(alias_open_key(&k));
                    self.qw.alias_group = Some(k);
                }
                Err(e) => {
                    match &mut dlg {
                        AliasDlg::New { err, .. } | AliasDlg::Add { err, .. } => *err = Some(e),
                    }
                    self.qw.alias_dlg = Some(dlg);
                }
            }
        } else if open && !cancel {
            self.qw.alias_dlg = Some(dlg);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_names_split_from_end() {
        assert_eq!(alias_split("Slot01"), Some(("Slot", 1)));
        assert_eq!(alias_split("Slot_01"), Some(("Slot_", 1)));
        assert_eq!(alias_split("Bandit123"), Some(("Bandit", 123)));
        assert_eq!(alias_split("PlayerRef"), None);
        assert_eq!(alias_split("01"), None);
        assert_eq!(alias_split(""), None);
        assert_eq!((alias_width(0), alias_width(9), alias_width(10), alias_width(100)), (2, 2, 2, 2));
        assert_eq!((alias_fmt("Slot", 0, 2), alias_fmt("Slot", 7, 2), alias_fmt("Slot", 100, 2)), ("Slot00".into(), "Slot07".into(), "Slot100".into()));
    }

    #[test]
    fn group_paths_are_remapped_to_every_member() {
        let f = "ReferenceAlias[1]";
        assert_eq!(remap_path("ReferenceAlias[1].Reference", f, "ReferenceAlias[3]").as_deref(), Some("ReferenceAlias[3].Reference"));
        assert_eq!(remap_path("ReferenceAlias[1].Conditions[0].Value", f, "ReferenceAlias[3]").as_deref(), Some("ReferenceAlias[3].Conditions[0].Value"));
        assert_eq!(remap_path("ReferenceAlias[10].Reference", f, "ReferenceAlias[3]"), None);
        let op = EOp::Set("ReferenceAlias[1].Reference".into(), EVal::Val(Val::Int(5)));
        assert_eq!(remap_op(&op, f, "ReferenceAlias[2]"), Some(EOp::Set("ReferenceAlias[2].Reference".into(), EVal::Val(Val::Int(5)))));
    }
}
