//! Окна: выбор записи, создание, массовая правка, свойства плагина, подтверждения.
use crate::{named, ERR, OKC};
use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};
use fk_core::edit::{bulk_value, parse_num, Bulk};
use fk_core::pex::Library;
use fk_core::query::{columns, Query};
use fk_core::schema::{schema, Ty};
use fk_core::session::{Key, Session};
use fk_core::tree::{self, Kind, Val};
use fk_core::{sig_str, Sig};

#[derive(Clone)]
pub enum Target {
    /// Поле записи.
    Field(Key, String),
    /// Новый элемент списка: запись, список, номер, хвост пути.
    List(Key, String, usize, String),
    /// То же поле сразу у нескольких записей (группа алиасов): пути полей.
    GroupField(Key, Vec<String>),
    /// Новый элемент списка сразу у нескольких записей: путь, номер и хвост.
    GroupList(Key, Vec<(String, usize, String)>),
    /// Окно массовой правки.
    Bulk,
    /// Какой квест показать в окне квеста.
    Quest,
    /// Чьи реплики показать в панели «Озвучка».
    Speaker,
    /// Кто говорит в графе диалогов.
    Talker,
    /// Шаблон для пакета.
    Template(Key),
    /// Тема после реплики.
    Link(Key),
    /// Квест в узел менеджера сюжетов.
    StoryQuest(Key),
    /// Новая строка в списке объектов региона; второе — строка-родитель.
    Crop(Key, Option<usize>),
    /// Новый базовый объект для этих размещённых.
    Base(Vec<Key>),
    /// Вторая дверь для этой.
    Door(Key),
    /// Ключевое слово, с которым связать эти объекты цепочкой.
    Chain(Vec<Key>),
    /// Цель и ключевое слово в окне «Действия над выбранными».
    Deed,
    DeedWord,
    /// Базовый объект для нового объёма.
    Solid(fk_core::place::Solid),
}

pub struct Picker {
    pub target: Target,
    pub sigs: Vec<Sig>,
    pub q: String,
    any: bool,
    view: Vec<u32>,
    key: Option<(String, bool, u64)>,
    cur: usize,
    focus: bool,
    /// Нужна не запись, а размещённый объект: открыть другое окно.
    pub world: bool,
}
impl Picker {
    pub fn new(target: Target, sigs: &[Sig]) -> Picker {
        Picker { target, sigs: sigs.to_vec(), q: String::new(), any: false, view: vec![], key: None, cur: 0, focus: true, world: false }
    }
    /// `Some(None)` — закрыть, `Some(Some(k))` — выбрано.
    pub fn ui(&mut self, ctx: &egui::Context, s: &Session) -> Option<Option<Key>> {
        let mut out = None;
        let key = (self.q.clone(), self.any, s.revision);
        if self.key.as_ref() != Some(&key) {
            let all = self.any || self.sigs.is_empty();
            let sigs = &self.sigs;
            self.view = Query::parse(&self.q).run(s, &|x| all || sigs.contains(&x));
            // Точное начало EditorID важнее совпадения в середине.
            let q = self.q.to_lowercase();
            self.view.sort_by_cached_key(|&i| {
                let r = &s.rows[i as usize];
                (!r.lower.starts_with(&q), r.lower.clone())
            });
            self.key = Some(key);
            self.cur = 0;
        }
        let mut open = true;
        let types: Vec<String> = self.sigs.iter().map(|x| sig_str(*x)).collect();
        egui::Window::new(t!("Выбор записи")).open(&mut open).collapsible(false).default_size([680.0, 460.0]).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            let (up, down, enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.q).hint_text(t!("EditorID, имя или FormID")).desired_width(330.0));
                if std::mem::take(&mut self.focus) {
                    r.request_focus();
                }
                if !self.sigs.is_empty() {
                    ui.checkbox(&mut self.any, t!("любой тип")).on_hover_text(t!("По умолчанию показаны только подходящие типы"));
                }
                // Свойства скриптов и связи принимают и объекты, стоящие в мире.
                if matches!(self.target, Target::Field(..) | Target::List(..)) && (self.sigs.is_empty() || self.sigs.contains(b"REFR")) {
                    self.world = ui.button(t!("Объект мира…")).on_hover_text(t!("Выбрать размещённый объект")).clicked();
                }
                ui.weak(format!("{} · {}", if types.is_empty() { t!("любой тип").into() } else { types.iter().take(5).cloned().collect::<Vec<_>>().join(", ") }, self.view.len()));
            });
            if down {
                self.cur = (self.cur + 1).min(self.view.len().saturating_sub(1));
            }
            if up {
                self.cur = self.cur.saturating_sub(1);
            }
            if enter {
                out = self.view.get(self.cur).map(|&i| Some(s.rows[i as usize].key));
            }
            if esc {
                out = Some(None);
            }
            let mut t = TableBuilder::new(ui).id_salt("pick").striped(true).sense(egui::Sense::click()).column(Column::exact(50.0)).column(Column::initial(270.0).clip(true).resizable(true)).column(Column::remainder().clip(true)).column(Column::exact(80.0)).min_scrolled_height(340.0);
            if up || down {
                t = t.scroll_to_row(self.cur, None);
            }
            t.body(|b| {
                b.rows(20.0, self.view.len(), |mut r| {
                    let i = r.index();
                    let x = &s.rows[self.view[i] as usize];
                    r.set_selected(i == self.cur);
                    r.col(|ui| {
                        ui.weak(sig_str(x.sig));
                    });
                    r.col(|ui| {
                        ui.add(egui::Label::new(&*x.edid).selectable(false));
                    });
                    r.col(|ui| {
                        ui.add(egui::Label::new(&*x.name).selectable(false));
                    });
                    r.col(|ui| {
                        ui.monospace(s.form_id(x.key));
                    });
                    let resp = r.response();
                    if resp.clicked() {
                        self.cur = i;
                    }
                    if resp.double_clicked() {
                        out = Some(Some(x.key));
                    }
                });
            });
            ui.weak(t!("Enter или двойной щелчок — выбрать, Esc — закрыть"));
        });
        if !open {
            out = Some(None);
        }
        out
    }
}

pub struct Create {
    pub sig: Sig,
    /// Для расы: чьи скелет, движения и броню взять, и дополнять ли списки причёсок.
    pub basis: Option<Key>,
    pub heads: bool,
    pub edid: String,
    pub focus: bool,
    pub err: Option<String>,
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Assign,
    Add,
    Mul,
    Prefix,
    Suffix,
    Replace,
}

pub struct BulkDlg {
    pub keys: Vec<Key>,
    lists: bool,
    fields: Vec<(String, String)>,
    list_fields: Vec<(String, String, Vec<Sig>)>,
    field: usize,
    list: usize,
    pub form: Option<Key>,
    add: bool,
    filter: String,
    mode: Mode,
    a: String,
    b: String,
    pub err: Option<String>,
    preview: Option<(String, Vec<(String, String, Result<String, String>)>, usize)>,
}

pub enum BulkAct {
    Apply(String, Bulk),
    List(String, Key, bool),
    Pick(Vec<Sig>),
    Close,
}

impl BulkDlg {
    pub fn new(s: &Session, keys: Vec<Key>) -> BulkDlg {
        let mut fields: Vec<(String, String)> = vec![];
        let mut lists = vec![];
        // Поля берём у нескольких записей: у первой необязательное поле может отсутствовать.
        for &k in keys.iter().take(40) {
            let Ok((_, d)) = s.decode_winner(k) else { continue };
            fn go(n: &tree::Node, path: String, label: String, out: &mut Vec<(String, String)>) {
                match &n.kind {
                    Kind::Leaf(t, v) if !matches!(v, Val::Bytes(_) | Val::None) && !matches!(t, Ty::CondOp | Ty::CondFn) && path != "EditorID" => out.push((path, label)),
                    Kind::Struct => {
                        for c in n.children.iter().filter(|c| !c.key.is_empty() && !matches!(c.key, "Script" | "Property")) {
                            go(c, format!("{path}.{}", c.key), format!("{label} → {}", c.label), out);
                        }
                    }
                    _ => {}
                }
            }
            for n in &d.nodes {
                let mut v = vec![];
                go(n, n.key.into(), n.label.to_string(), &mut v);
                for f in v {
                    if !fields.contains(&f) {
                        fields.push(f);
                    }
                }
            }
            if let Some(sig) = s.sig_of(k) {
                for (key, sigs) in list_targets(sig) {
                    let l = d.nodes.iter().find(|n| n.key == key).map(|n| n.label.to_string()).unwrap_or_default();
                    if !lists.iter().any(|x: &(String, String, Vec<Sig>)| x.0 == key) {
                        lists.push((key.to_string(), l, sigs));
                    }
                }
            }
        }
        // Начинаем с главного поля типа: урон, защита, стоимость…
        let main = keys.first().and_then(|k| s.sig_of(*k)).and_then(|x| columns(x).first()).map_or("", |c| c.0);
        let field = fields.iter().position(|f| f.0 == main).unwrap_or(0);
        BulkDlg { keys, lists: false, fields, list_fields: lists, field, list: 0, form: None, add: true, filter: String::new(), mode: Mode::Assign, a: String::new(), b: String::new(), err: None, preview: None }
    }

    fn op(&self) -> Result<Bulk, String> {
        let n = |t: &str| parse_num(t).map_err(|e| e.to_string());
        Ok(match self.mode {
            Mode::Assign => Bulk::Assign(self.a.clone()),
            Mode::Add => Bulk::Add(n(&self.a)?),
            Mode::Mul => Bulk::Mul(n(&self.a)?),
            Mode::Prefix => Bulk::Prefix(self.a.clone()),
            Mode::Suffix => Bulk::Suffix(self.a.clone()),
            Mode::Replace => Bulk::Replace(self.a.clone(), self.b.clone()),
        })
    }

    fn make_preview(&self, s: &Session, path: &str) -> (Vec<(String, String, Result<String, String>)>, usize) {
        let mut v = vec![];
        let mut n = 0;
        for &k in &self.keys {
            let Ok((p, d)) = s.decode_winner(k) else { continue };
            let Some(Kind::Leaf(ty, old)) = tree::find(&d.nodes, path).map(|n| &n.kind) else { continue };
            n += 1;
            if v.len() >= 6 {
                continue;
            }
            let o = match old {
                Val::LStr(_, t) => Val::Str(t.clone().unwrap_or_default()),
                x => x.clone(),
            };
            let new = match self.op() {
                Ok(Bulk::Assign(t)) if matches!(ty, Ty::Form(_)) => if t.trim().is_empty() { Ok("—".into()) } else { s.resolve(&t).map(|k| s.describe(k)) },
                Ok(op) => bulk_value(ty, &o, &op).map(|x| x.map(|x| s.fmt_val(p, ty, &x)).unwrap_or_else(|| t!("без изменений").into())),
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            v.push((s.row(k).map(|r| r.edid.to_string()).unwrap_or_default(), s.fmt_val(p, ty, old), new.map_err(|e| e.to_string())));
        }
        (v, n)
    }

    pub fn ui(&mut self, ctx: &egui::Context, s: &Session) -> Option<BulkAct> {
        let mut out = None;
        let mut open = true;
        egui::Window::new(tf!("Массовая правка · записей: {}", self.keys.len())).id(egui::Id::unique("bulk")).open(&mut open).collapsible(false).resizable(false).default_width(620.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.lists, false, t!("Значение поля"));
                ui.add_enabled_ui(!self.list_fields.is_empty(), |ui| ui.selectable_value(&mut self.lists, true, t!("Списки (ключевые слова, перки…)")));
            });
            ui.separator();
            if self.lists {
                self.lists_ui(ui, s, &mut out);
            } else {
                self.field_ui(ui, s, &mut out);
            }
            if let Some(e) = &self.err {
                ui.colored_label(ERR, e);
            }
        });
        if !open {
            out = Some(BulkAct::Close);
        }
        out
    }

    fn lists_ui(&mut self, ui: &mut Ui, s: &Session, out: &mut Option<BulkAct>) {
        let (key, label, sigs) = &self.list_fields[self.list.min(self.list_fields.len() - 1)];
        let mut pick = self.list;
        ui.horizontal(|ui| {
            ui.label(t!("Список:"));
            let r = egui::ComboBox::from_id_salt("bl").selected_text(label).width(260.0).show_ui(ui, |ui| {
                for (i, l) in self.list_fields.iter().enumerate() {
                    ui.selectable_value(&mut pick, i, &l.1);
                }
            });
            named(r.response, t!("Список"));
            ui.radio_value(&mut self.add, true, t!("добавить"));
            ui.radio_value(&mut self.add, false, t!("убрать"));
        });
        ui.horizontal(|ui| {
            ui.label(t!("Запись:"));
            let t = self.form.map(|k| s.describe(k)).unwrap_or_else(|| t!("выбрать…").into());
            if ui.button(t).clicked() {
                *out = Some(BulkAct::Pick(sigs.clone()));
            }
        });
        ui.add_space(8.0);
        if ui.add_enabled(self.form.is_some(), egui::Button::new(t!("Применить"))).clicked() {
            *out = Some(BulkAct::List(key.clone(), self.form.unwrap(), self.add));
        }
        if pick != self.list {
            self.list = pick;
            self.form = None;
        }
    }

    fn field_ui(&mut self, ui: &mut Ui, s: &Session, out: &mut Option<BulkAct>) {
        if self.fields.is_empty() {
            ui.weak(t!("У выбранных записей нет полей, доступных для массовой правки."));
            return;
        }
        ui.horizontal(|ui| {
            ui.label(t!("Поле:"));
            let r = egui::ComboBox::from_id_salt("bf").selected_text(&self.fields[self.field].1).width(420.0).height(360.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t!("Поиск поля")));
                let q = self.filter.to_lowercase();
                for (i, (p, l)) in self.fields.iter().enumerate() {
                    if (l.to_lowercase().contains(&q) || p.to_lowercase().contains(&q)) && ui.selectable_label(i == self.field, l).on_hover_text(p).clicked() {
                        self.field = i;
                        ui.close();
                    }
                }
            });
            named(r.response, t!("Поле"));
        });
        ui.horizontal(|ui| {
            for (m, t) in [(Mode::Assign, t!("задать")), (Mode::Add, t!("прибавить")), (Mode::Mul, t!("умножить на")), (Mode::Prefix, t!("текст в начало")), (Mode::Suffix, t!("текст в конец")), (Mode::Replace, t!("заменить текст"))] {
                ui.radio_value(&mut self.mode, m, t);
            }
        });
        ui.horizontal(|ui| {
            ui.label(if self.mode == Mode::Replace { t!("Что:") } else { t!("Значение:") });
            named(ui.add(egui::TextEdit::singleline(&mut self.a).desired_width(220.0)), t!("Значение"));
            if self.mode == Mode::Replace {
                ui.label(t!("на:"));
                named(ui.add(egui::TextEdit::singleline(&mut self.b).desired_width(220.0)), t!("Заменить на"));
            }
        });
        let path = self.fields[self.field].0.clone();
        let pk = format!("{path}|{}|{}|{}|{}", self.mode as u8, self.a, self.b, s.revision);
        if self.preview.as_ref().is_none_or(|p| p.0 != pk) {
            let (v, n) = self.make_preview(s, &path);
            self.preview = Some((pk, v, n));
        }
        let (_, v, n) = self.preview.as_ref().unwrap();
        ui.add_space(4.0);
        ui.weak(tf!("Поле есть у {n} из {} записей. Пример результата:", self.keys.len()));
        egui::Grid::new("prev").num_columns(3).striped(true).show(ui, |ui| {
            for (a, b, c) in v {
                ui.label(a);
                ui.weak(b);
                match c {
                    _ if self.a.is_empty() => {}
                    Ok(c) => {
                        ui.colored_label(OKC, format!("→ {c}"));
                    }
                    Err(e) => {
                        ui.colored_label(ERR, e);
                    }
                }
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        let ready = *n > 0 && (self.mode == Mode::Assign || !self.a.is_empty());
        if ui.add_enabled(ready, egui::Button::new(tf!("Применить к {n}"))).clicked() {
            match self.op() {
                Ok(o) => *out = Some(BulkAct::Apply(path, o)),
                Err(e) => self.err = Some(e),
            }
        }
    }
}

/// Списки ссылок типа, пригодные для массового добавления.
fn list_targets(sig: Sig) -> Vec<(&'static str, Vec<Sig>)> {
    use fk_core::schema::Item;
    let form = |t: &'static Ty| match t {
        Ty::Form(s) => Some(s.clone()),
        Ty::Struct(f) => f.iter().find_map(|f| if let Ty::Form(s) = &f.ty { Some(s.clone()) } else { None }),
        _ => None,
    };
    schema().get(sig).map(|d| {
        d.items.iter().filter_map(|i| match i {
            Item::Repeat { key, items, single: true, .. } => match &items[0] {
                Item::Sub { field, .. } => Some((*key, form(&field.ty)?)),
                _ => None,
            },
            Item::Sub { field, .. } => match &field.ty {
                Ty::Array(t) => match &**t {
                    Ty::Form(s) => Some((field.key, s.clone())),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }).collect()
    }).unwrap_or_default()
}

const PROP_TYPES: [(u8, &str); 10] = [(1, "Объект (форма)"), (2, "String"), (3, "Int"), (4, "Float"), (5, "Bool"), (11, "Объект[]"), (12, "String[]"), (13, "Int[]"), (14, "Float[]"), (15, "Bool[]")];

/// Добавление скрипта или свойства по списку из скомпилированных файлов либо вручную.
pub struct ScriptDlg {
    pub key: Key,
    /// Пути блоков скриптов: один или несколько (у группы алиасов — по пути на участника).
    pub paths: Vec<String>,
    /// `None` — выбираем скрипт; иначе — свойство этого скрипта.
    script: Option<String>,
    have: Vec<String>,
    q: String,
    ty: u8,
    all: Vec<(String, u8, String, String)>,
    note: Option<String>,
    focus: bool,
}
pub enum ScriptAct {
    Close,
    Script(String),
    Prop(String, u8),
}
impl ScriptDlg {
    pub fn script(key: Key, path: String, lib: &Library) -> ScriptDlg {
        Self::script_many(key, vec![path], lib)
    }
    pub fn script_many(key: Key, paths: Vec<String>, lib: &Library) -> ScriptDlg {
        let all = lib.names().into_iter().map(|n| (n, 0, String::new(), String::new())).collect();
        let note = lib.is_empty().then(|| t!("Скомпилированные скрипты (.pex) не найдены. Введите имя вручную.").to_string());
        ScriptDlg { key, paths, script: None, have: vec![], q: String::new(), ty: 1, all, note, focus: true }
    }
    pub fn prop(key: Key, path: String, script: String, have: Vec<String>, lib: &Library) -> ScriptDlg {
        Self::prop_many(key, vec![path], script, have, lib)
    }
    pub fn prop_many(key: Key, paths: Vec<String>, script: String, have: Vec<String>, lib: &Library) -> ScriptDlg {
        let (p, miss) = lib.props(&script);
        let all = p.into_iter().filter(|p| !have.iter().any(|h| h.eq_ignore_ascii_case(&p.name))).map(|p| (p.name.clone(), p.code(), p.ty.clone(), if p.doc.is_empty() { p.owner.clone() } else { format!("{} · {}", p.owner, p.doc) })).collect();
        let note = miss.map(|m| tf!("Не найден файл {m}.pex — его свойства не показаны, но имя можно ввести вручную."));
        ScriptDlg { key, paths, script: Some(script), have, q: String::new(), ty: 1, all, note, focus: true }
    }
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<ScriptAct> {
        let mut out = None;
        let mut open = true;
        let title = match &self.script {
            None => t!("Добавить скрипт").to_string(),
            Some(s) => tf!("Свойство скрипта {s}"),
        };
        egui::Window::new(title).id(egui::Id::unique("scriptdlg")).open(&mut open).collapsible(false).default_size([600.0, 420.0]).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            let q = self.q.trim().to_lowercase();
            let vis: Vec<usize> = (0..self.all.len()).filter(|&i| self.all[i].0.to_lowercase().contains(&q)).collect();
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.q).hint_text(t!("Имя")).desired_width(280.0));
                if std::mem::take(&mut self.focus) {
                    r.request_focus();
                }
                if self.script.is_some() {
                    let c = egui::ComboBox::from_id_salt("pt").selected_text(fk_lang::tr(PROP_TYPES.iter().find(|x| x.0 == self.ty).unwrap().1)).show_ui(ui, |ui| {
                        for (c, n) in PROP_TYPES {
                            ui.selectable_value(&mut self.ty, c, fk_lang::tr(n));
                        }
                    });
                    named(c.response, t!("Тип свойства"));
                }
                let known = self.all.iter().find(|x| x.0.to_lowercase() == q).cloned();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(!q.is_empty(), egui::Button::new(t!("Добавить"))).clicked() || enter) && !q.is_empty() {
                    let name = known.as_ref().map_or(self.q.trim().to_string(), |k| k.0.clone());
                    out = Some(match &self.script {
                        None => ScriptAct::Script(name),
                        Some(_) => ScriptAct::Prop(name, known.map_or(self.ty, |k| k.1)),
                    });
                }
                ui.weak(tf!("{} найдено", vis.len()));
            });
            if let Some(n) = &self.note {
                ui.colored_label(crate::ACCENT, n);
            }
            if !self.have.is_empty() {
                ui.weak(tf!("Уже задано свойств: {}", self.have.len()));
            }
            TableBuilder::new(ui).id_salt("sl").striped(true).sense(egui::Sense::click()).column(Column::initial(250.0).clip(true).resizable(true)).column(Column::initial(110.0).clip(true)).column(Column::remainder().clip(true)).min_scrolled_height(300.0).body(|b| {
                b.rows(20.0, vis.len(), |mut r| {
                    let (n, c, t, d) = &self.all[vis[r.index()]];
                    for x in [n, t, d] {
                        r.col(|ui| {
                            ui.add(egui::Label::new(x).selectable(false).truncate());
                        });
                    }
                    let resp = r.response();
                    if resp.clicked() {
                        self.q = n.clone();
                    }
                    if resp.double_clicked() {
                        out = Some(if self.script.is_none() { ScriptAct::Script(n.clone()) } else { ScriptAct::Prop(n.clone(), *c) });
                    }
                });
            });
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            out = Some(ScriptAct::Close);
        }
        out
    }
}
