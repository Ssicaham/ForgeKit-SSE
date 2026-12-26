//! Форма записи: строится по схеме, возвращает список правок.
use crate::{named, ACCENT};
use eframe::egui::{self, RichText, Ui};
use fk_core::schema::{schema, EnumDef, Item, Ty};
use fk_core::session::{EOp, EVal, Key, Session};
use fk_core::tree::{child_path, Decoded, Kind, Node, Val, Vm};
use fk_core::Sig;

pub enum Act {
    Op(Vec<EOp>),
    /// Выбрать запись: путь, допустимые типы, добавить ли сначала элемент (список, хвост пути).
    Pick { path: String, sigs: &'static [Sig], add: Option<(String, usize, String)> },
    Go(Key),
    /// Окно добавления скрипта (путь блока скриптов).
    Script(String),
    /// Окно добавления свойства: путь скрипта, его имя, уже заданные свойства.
    Prop(String, String, Vec<String>),
    /// Открыть исходник скрипта.
    Source(String),
    /// Заполнить незаданные свойства скриптов по именам.
    Fill,
    /// Прослушать файл или первый звук записи.
    Listen(String),
    Hear(Key),
}

pub struct Form<'a> {
    pub s: &'a Session,
    pub plugin: u16,
    pub show_empty: bool,
    pub filter: &'a str,
    pub acts: Vec<Act>,
    /// Внутри массива постоянной длины: удалять элементы нельзя.
    pub fixed: bool,
    /// Имена входных данных пакета из его шаблона.
    pub names: Vec<String>,
}

const LABEL_W: f32 = 200.0;

/// Путь к первой ссылке в элементе списка — чтобы «+» сразу открывал выбор записи.
fn first_form(ty: &'static Ty) -> Option<(String, &'static [Sig])> {
    match ty {
        Ty::Form(s) => Some((String::new(), s)),
        Ty::Struct(f) => f.iter().find_map(|f| match &f.ty {
            Ty::Form(s) => Some((format!(".{}", f.key), s.as_slice())),
            _ => None,
        }),
        _ => None,
    }
}
fn list_form(it: &'static Item) -> Option<(String, &'static [Sig])> {
    let Item::Repeat { items, single, .. } = it else { return None };
    let Item::Sub { field, .. } = &items[0] else { return None };
    let (p, s) = first_form(&field.ty)?;
    Some((if *single { p } else { format!(".{}{p}", field.key) }, s))
}

/// Добавить поле, которого в записи нет; поле-ссылка сразу спрашивает, на что она.
fn add_field(ty: &'static Ty, path: &str) -> Act {
    match ty {
        Ty::Form(s) => Act::Pick { path: path.into(), sigs: s, add: None },
        Ty::Array(t) if first_form(t).is_some_and(|f| f.0.is_empty()) => Act::Pick { path: String::new(), sigs: first_form(t).unwrap().1, add: Some((path.into(), 0, String::new())) },
        _ => Act::Op(vec![EOp::Add(path.into())]),
    }
}
/// Меню частей, которых в записи ещё нет: в CK это пустые вкладки.
pub fn missing(ui: &mut Ui, d: &Decoded) -> Option<Act> {
    let mut out = None;
    let list: Vec<(&Node, Act)> = d.nodes.iter().filter(|n| !n.key.starts_with("Unused") && !n.label.starts_with("Unknown")).filter_map(|n| Some((n, match &n.kind {
        Kind::Missing(Item::Sub { field, .. }) if matches!(field.ty, Ty::Vmad) => Act::Script(n.key.to_string()),
        Kind::Missing(Item::Sub { field, .. }) => add_field(&field.ty, n.key),
        Kind::Missing(Item::Section { .. }) => Act::Op(vec![EOp::Add(n.key.to_string())]),
        // Пустой список: ссылка в нём тоже выбирается сразу.
        Kind::List(it) if n.children.is_empty() => match list_form(it) {
            Some((tail, sigs)) => Act::Pick { path: String::new(), sigs, add: Some((n.key.to_string(), 0, tail)) },
            None => Act::Op(vec![EOp::Add(n.key.to_string())]),
        },
        _ => return None,
    }))).collect();
    ui.add_enabled_ui(!list.is_empty(), |ui| {
        let menu = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let r = egui::containers::menu::MenuButton::new(t!("+ Часть")).config(menu).ui(ui, |ui| {
            let id = ui.scope_id().with("find part");
            let mut q: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
            named(ui.add(egui::TextEdit::singleline(&mut q).hint_text(t!("найти часть")).desired_width(240.0)), t!("Поиск части"));
            let words = q.to_lowercase();
            ui.data_mut(|d| d.insert_temp(id, q));
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (n, a) in list {
                    if !n.label.to_lowercase().contains(&words) && !n.key.to_lowercase().contains(&words) {
                        continue;
                    }
                    if ui.button(&*n.label).on_hover_text(n.key).clicked() {
                        out = Some(a);
                        ui.close();
                    }
                }
            });
        });
        r.0.on_hover_text(t!("Добавить то, чего в записи нет"));
    });
    out
}

/// Выпадающий список; длинные получают строку поиска.
pub fn combo(ui: &mut Ui, id: &str, label: &str, cur: i64, e: &EnumDef) -> Option<i64> {
    let text = e.name(cur).map(String::from).unwrap_or_else(|| tf!("{cur} (неизвестно)"));
    let mut out = None;
    let fid = ui.scope_id().with(("combo_filter", id));
    let r = egui::ComboBox::from_id_salt(ui.scope_id().with(id))
        .selected_text(text)
        .width(230.0)
        .height(340.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let mut q: String = ui.data_mut(|d| d.get_temp(fid)).unwrap_or_default();
            if e.items.len() > 14 {
                ui.add(egui::TextEdit::singleline(&mut q).hint_text(t!("Поиск")));
            }
            let l = q.to_lowercase();
            for (v, n) in e.items.iter().filter(|x| l.is_empty() || x.1.to_lowercase().contains(&l)) {
                if ui.selectable_label(*v == cur, n).clicked() {
                    out = Some(*v);
                    q.clear();
                    ui.close();
                }
            }
            ui.data_mut(|d| d.insert_temp(fid, q));
        });
    named(r.response, label);
    out.filter(|v| *v != cur)
}

impl Form<'_> {
    pub fn show(&mut self, ui: &mut Ui, d: &Decoded) {
        for n in &d.nodes {
            let p = n.key.to_string();
            self.node(ui, n, &p, None);
        }
    }

    fn matches(&self, n: &Node) -> bool {
        let q = self.filter.to_lowercase();
        q.is_empty() || n.label.to_lowercase().contains(&q) || n.key.to_lowercase().contains(&q) || n.children.iter().any(|c| self.matches(c))
    }

    fn op(&mut self, o: EOp) {
        self.acts.push(Act::Op(vec![o]));
    }
    fn set(&mut self, p: &str, v: Val) {
        self.op(EOp::Set(p.into(), EVal::Val(v)));
    }

    fn row(&mut self, ui: &mut Ui, n: &Node, path: &str, label: &str, removable: bool, add: impl FnOnce(&mut Self, &mut Ui)) {
        ui.horizontal(|ui| {
            let w = (LABEL_W - (ui.cursor().left() - ui.max_rect().left())).max(110.0);
            ui.allocate_ui_with_layout(egui::vec2(w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w);
                ui.add(egui::Label::new(label).truncate()).on_hover_text(path);
            });
            add(self, ui);
            if (removable || n.optional) && ui.small_button("✕").on_hover_text(t!("Удалить")).clicked() {
                self.op(EOp::Remove(path.into()));
            }
        });
    }

    pub fn node(&mut self, ui: &mut Ui, n: &Node, path: &str, idx: Option<usize>) {
        if !self.matches(n) {
            return;
        }
        let label = match idx {
            Some(i) => format!("{}", i + 1),
            None => n.label.to_string(),
        };
        let open = !self.filter.is_empty();
        // Остатки старых версий Creation Kit: если их нет, предлагать незачем.
        if matches!(n.kind, Kind::Missing(_)) && n.key.starts_with("Unused") {
            return;
        }
        match &n.kind {
            Kind::Missing(Item::Section { .. }) => {
                if self.show_empty {
                    ui.horizontal(|ui| {
                        ui.weak(&label).on_hover_text(path);
                        if ui.small_button("+").on_hover_text(t!("Добавить раздел")).clicked() {
                            self.op(EOp::Add(path.into()));
                        }
                    });
                }
            }
            Kind::Missing(Item::Sub { field, .. }) if matches!(field.ty, Ty::Vmad) => {
                ui.horizontal(|ui| {
                    ui.weak(&label);
                    if ui.small_button(t!("+ Скрипт")).clicked() {
                        self.acts.push(Act::Script(path.into()));
                    }
                });
            }
            Kind::Vm(vm, _) => self.vm(ui, n, path, &label, *vm, open),
            Kind::Missing(it) => {
                if self.show_empty {
                    let Item::Sub { field, .. } = it else { return };
                    ui.push_id(path, |ui| {
                        ui.horizontal(|ui| {
                            let w = (LABEL_W - (ui.cursor().left() - ui.max_rect().left())).max(110.0);
                            ui.allocate_ui_with_layout(egui::vec2(w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_min_width(w);
                                ui.add(egui::Label::new(RichText::new(&label).weak()).truncate()).on_hover_text(path);
                            });
                            if ui.small_button("+").on_hover_text(t!("Добавить поле")).clicked() {
                                self.acts.push(add_field(&field.ty, path));
                            }
                        });
                    });
                }
            }
            Kind::Opaque(_) => {
                ui.weak(tf!("{label} (не распознано, сохраняется как есть)"));
            }
            // Маркеры-разделители нужны файлу, а не человеку.
            Kind::Leaf(Ty::Marker | Ty::Nothing, _) => {}
            Kind::Leaf(ty, v) => {
                let del = idx.is_some() && !self.fixed;
                ui.push_id(path, |ui| self.leaf(ui, n, path, &label, ty, v, del));
            }
            Kind::Struct if n.children.is_empty() => {
                self.row(ui, n, path, &label, idx.is_some(), |_, ui| {
                    ui.weak(t!("пусто"));
                });
            }
            Kind::Struct | Kind::Elem => {
                let sum = self.summary(n);
                let t = match idx {
                    Some(i) if path.starts_with("PackageData.DataInputValues[") && self.names.get(i).is_some_and(|n| !n.is_empty()) => format!("{}: {sum}", self.names[i]),
                    Some(i) => format!("{}. {sum}", i + 1),
                    None => label,
                };
                // Условие и другие вложенные структуры внутри элемента списка показываем без лишнего уровня.
                if idx.is_none() && path.contains(']') {
                    for (i, c) in n.children.iter().enumerate() {
                        self.node(ui, c, &child_path(path, n, i, c), None);
                    }
                    return;
                }
                let id = ui.make_persistent_id(path);
                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, path == "Responses[0]" || idx.is_none() && !matches!(n.key, "Bounds" | "FaceMorph" | "FaceParts" | "Offsets"));
                if open {
                    st.set_open(true);
                }
                st.show_header(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(t).strong()).truncate()).on_hover_text(path);
                    if (idx.is_some() && !self.fixed || n.optional) && ui.small_button("✕").on_hover_text(t!("Удалить")).clicked() {
                        self.op(EOp::Remove(path.into()));
                    }
                })
                .body(|ui| {
                    for (i, c) in n.children.iter().enumerate() {
                        self.node(ui, c, &child_path(path, n, i, c), None);
                    }
                });
            }
            Kind::List(_) | Kind::Array(..) => {
                if n.children.is_empty() && !self.show_empty {
                    return;
                }
                let form = match &n.kind {
                    Kind::List(it) => list_form(it),
                    Kind::Array(t, _) => first_form(t),
                    _ => None,
                };
                let id = ui.make_persistent_id(path);
                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, n.children.len() <= 12);
                if open {
                    st.set_open(true);
                }
                st.show_header(ui, |ui| {
                    ui.label(RichText::new(format!("{label} ({})", n.children.len())).strong()).on_hover_text(path);
                    let fixed = matches!(n.kind, Kind::Array(_, fk_core::tree::FIXED));
                    if !fixed && ui.small_button("+").on_hover_text(t!("Добавить элемент")).clicked() {
                        match form {
                            Some((tail, sigs)) => {
                                self.acts.push(Act::Pick { path: String::new(), sigs, add: Some((path.into(), n.children.len(), tail)) })
                            }
                            None => self.op(EOp::Add(path.into())),
                        }
                    }
                    if n.optional && ui.small_button("✕").on_hover_text(t!("Удалить весь список")).clicked() {
                        self.op(EOp::Remove(path.into()));
                    }
                })
                .body(|ui| {
                    let was = std::mem::replace(&mut self.fixed, matches!(n.kind, Kind::Array(_, fk_core::tree::FIXED)));
                    for (i, c) in n.children.iter().enumerate() {
                        self.node(ui, c, &child_path(path, n, i, c), Some(i));
                    }
                    self.fixed = was;
                });
            }
        }
    }

    /// Блок скриптов: скрипты → свойства → элементы массивов.
    fn vm(&mut self, ui: &mut Ui, n: &Node, path: &str, label: &str, vm: Vm, open: bool) {
        let id = ui.make_persistent_id(path);
        let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, n.children.len() <= 20);
        if open {
            st.set_open(true);
        }
        st.show_header(ui, |ui| {
            let t = if vm == Vm::Scripts { format!("{label} ({})", n.children.iter().filter(|c| c.key == "Script").count()) } else { label.to_string() };
            ui.label(RichText::new(t).strong()).on_hover_text(path);
            match vm {
                Vm::Scripts => {
                    if ui.small_button(t!("+ Скрипт")).clicked() {
                        self.acts.push(Act::Script(path.into()));
                    }
                    if ui.small_button(t!("Заполнить свойства")).on_hover_text(t!("Незаданным свойствам — запись с таким же EditorID и подходящим типом, алиасам — алиас с таким именем. Заданное не меняется")).clicked() {
                        self.acts.push(Act::Fill);
                    }
                }
                Vm::Script => {
                    if ui.small_button(t!("Исходник")).on_hover_text(t!("Открыть в редакторе скриптов")).clicked() {
                        self.acts.push(Act::Source(label.into()));
                    }
                    if ui.small_button(t!("+ Свойство")).clicked() {
                        self.acts.push(Act::Prop(path.into(), label.into(), n.children.iter().map(|c| c.label.to_string()).collect()));
                    }
                }
                Vm::Array(t) => {
                    ui.weak(tf!("{} шт.", n.children.len()));
                    if ui.small_button("+").on_hover_text(t!("Добавить элемент")).clicked() {
                        if t == 1 {
                            self.acts.push(Act::Pick { path: String::new(), sigs: &[], add: Some((path.into(), n.children.len(), ".Form".into())) });
                        } else {
                            self.op(EOp::Add(path.into()));
                        }
                    }
                }
            }
            if vm != Vm::Scripts && ui.small_button("✕").on_hover_text(t!("Удалить")).clicked() {
                self.op(EOp::Remove(path.into()));
            }
        })
        .body(|ui| {
            for (i, c) in n.children.iter().enumerate() {
                let p = child_path(path, n, i, c);
                // Свойство-ссылка: форма и алиас одной строкой.
                if matches!(c.kind, Kind::Struct) && c.children.len() == 2 && c.children[0].key == "Form" {
                    ui.push_id(&p, |ui| {
                        let f = &c.children[0];
                        let Kind::Leaf(ty, v) = &f.kind else { return };
                        self.leaf(ui, f, &format!("{p}.Form"), &c.label, ty, v, false);
                        ui.horizontal(|ui| {
                            ui.add_space(LABEL_W);
                            ui.weak(t!("алиас"));
                            if let Some(Val::Int(a)) = c.children[1].val() {
                                if let Some(a) = Self::number(ui, t!("алиас"), *a as f64, -1.0..=32767.0, true) {
                                    self.set(&format!("{p}.Alias"), Val::Int(a as i64));
                                }
                            }
                            if ui.small_button("✕").on_hover_text(t!("Удалить")).clicked() {
                                self.op(EOp::Remove(p.clone()));
                            }
                        });
                    });
                } else if let Kind::Leaf(ty, v) = &c.kind {
                    ui.push_id(&p, |ui| self.leaf(ui, c, &p, &c.label, ty, v, matches!(c.key, "Property" | "Element")));
                } else {
                    self.node(ui, c, &p, None);
                }
            }
        });
    }

    /// Краткое описание элемента списка для заголовка.
    fn summary(&self, n: &Node) -> String {
        if let Some(c) = n.children.iter().find(|c| c.key == "Condition") {
            let f = |k: &str| c.children.iter().find(|x| x.key == k).and_then(|x| match &x.kind {
                Kind::Leaf(t, v) => Some(self.s.fmt_val(self.plugin, t, v)),
                _ => None,
            }).unwrap_or_default();
            return format!("{}({}) {} {}", f("Function"), f("Param1"), f("Op"), f("Value"));
        }
        // У ответа, записи журнала и цели главное — текст.
        if let Some(t) = n.children.iter().find(|c| matches!(c.key, "ResponseText" | "LogEntry" | "DisplayText")).and_then(|c| if let Kind::Leaf(t, v) = &c.kind { Some(self.s.fmt_val(self.plugin, t, v)) } else { None }).filter(|t| !t.is_empty()) {
            return t;
        }
        let mut parts = vec![];
        fn go(f: &Form, n: &Node, out: &mut Vec<String>) {
            for c in &n.children {
                if out.len() >= 3 {
                    return;
                }
                if let Kind::Leaf(t, v) = &c.kind {
                    let s = match (t, v) {
                        (Ty::Form(_), Val::Form(x)) => f.s.global(f.plugin, *x).and_then(|k| f.s.row(k)).map(|r| if r.name.is_empty() { r.edid.to_string() } else { format!("{} «{}»", r.edid, r.name) }).unwrap_or_default(),
                        (Ty::Bytes(_), _) => String::new(),
                        _ => f.s.fmt_val(f.plugin, t, v),
                    };
                    if !s.is_empty() {
                        out.push(match t {
                            Ty::Int(_) | Ty::F32 | Ty::Div(..) => format!("{}: {s}", c.label),
                            _ => s,
                        });
                    }
                } else if !matches!(c.kind, Kind::List(_)) {
                    go(f, c, out);
                }
            }
        }
        go(self, n, &mut parts);
        parts.join(" · ")
    }

    fn number(ui: &mut Ui, label: &str, v: f64, range: std::ops::RangeInclusive<f64>, int: bool) -> Option<f64> {
        let mut x = v;
        let speed = if int { (v.abs() * 0.01).clamp(0.2, 100.0) } else { (v.abs() * 0.01).clamp(0.01, 100.0) };
        let mut w = egui::DragValue::new(&mut x).speed(speed).range(range);
        w = if int { w.fixed_decimals(0) } else { w.max_decimals(6) };
        let r = named(ui.add_sized([110.0, 20.0], w), label);
        (r.changed() && x != v).then_some(x)
    }

    #[allow(clippy::too_many_arguments)]
    fn leaf(&mut self, ui: &mut Ui, n: &Node, path: &str, label: &str, ty: &'static Ty, v: &Val, removable: bool) {
        match (ty, v) {
            (Ty::Flags(i, e), Val::Int(cur)) => {
                let on = (0..32).filter(|b| cur >> b & 1 != 0).count();
                egui::CollapsingHeader::new(format!("{label}: {}", if on == 0 { t!("нет").into() } else { self.s.fmt_val(self.plugin, ty, v) }))
                    .id_salt("flags")
                    .open((!self.filter.is_empty()).then_some(true))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for b in 0..i.size() as i64 * 8 {
                                let mut x = cur >> b & 1 != 0;
                                let name = match e.name(b) {
                                    Some(n) => n.to_string(),
                                    None if x => tf!("бит {b}"),
                                    None => continue,
                                };
                                if ui.checkbox(&mut x, name).changed() {
                                    self.set(path, Val::Int(cur ^ (1 << b)));
                                }
                            }
                        });
                    });
            }
            // Эти числа программа считает сама по длине списков: ввод всё равно был бы заменён.
            (_, Val::Int(x)) if matches!(n.key, "ConditionCount" | "CounterCount" | "AnimationCount" | "DataInputCount" | "InfoCount") => self.row(ui, n, path, label, false, |_, ui| {
                ui.weak(x.to_string()).on_hover_text(t!("Считается автоматически"));
            }),
            _ => self.row(ui, n, path, label, removable, |me, ui| match (ty, v) {
                (Ty::Int(i), Val::Int(x)) => {
                    let (a, b) = i.range();
                    if let Some(x) = Self::number(ui, label, *x as f64, a as f64..=b as f64, true) {
                        me.set(path, Val::Int(x.round() as i64));
                    }
                }
                (Ty::Div(i, k), Val::Div(x)) => {
                    let (a, b) = i.range();
                    if let Some(x) = Self::number(ui, label, *x, a as f64 / k..=b as f64 / k, false) {
                        me.set(path, Val::Div((x * k).round() / k));
                    }
                }
                (Ty::F32, Val::F32(x)) => {
                    // Через текст, чтобы 1.3 не показывалось как 1.299999952.
                    let shown: f64 = x.to_string().parse().unwrap_or(*x as f64);
                    if let Some(x) = Self::number(ui, label, shown, f32::MIN as f64..=f32::MAX as f64, false) {
                        me.set(path, Val::F32(x as f32));
                    }
                }
                (Ty::Enum(_, e), Val::Int(x)) => {
                    if let Some(x) = combo(ui, path, label, *x, e) {
                        me.set(path, Val::Int(x));
                    }
                }
                (Ty::CondFn, Val::Int(x)) => {
                    if let Some(x) = combo(ui, path, label, *x, &schema().cond_fn_enum) {
                        me.set(path, Val::Int(x));
                    }
                }
                (Ty::CondOp, Val::Int(x)) => {
                    let mut x = *x;
                    let old = x;
                    let names = ["=", "≠", ">", "≥", "<", "≤"];
                    let r = egui::ComboBox::from_id_salt("op").width(50.0).selected_text(names.get((x >> 5) as usize).copied().unwrap_or("?")).show_ui(ui, |ui| {
                        for (i, t) in names.iter().enumerate() {
                            let v = (i as i64) << 5 | x & 31;
                            ui.selectable_value(&mut x, v, *t);
                        }
                    });
                    named(r.response, label);
                    for (b, t, h) in [(0, t!("ИЛИ"), t!("Соединить со следующим условием через ИЛИ")), (2, t!("глоб."), t!("Сравнивать с глобальной переменной")), (1, t!("алиас"), t!("Параметры — алиасы квеста")), (4, t!("наоборот"), t!("Поменять субъект и цель"))] {
                        let mut on = x >> b & 1 != 0;
                        if ui.checkbox(&mut on, t).on_hover_text(h).changed() {
                            x ^= 1 << b;
                        }
                    }
                    if x != old {
                        me.set(path, Val::Int(x));
                    }
                }
                (Ty::Form(sigs), Val::Form(f)) => {
                    let k = me.s.global(me.plugin, *f);
                    // У размещённого объекта своего имени обычно нет: показываем, что это за предмет.
                    let t = k.map(|k| if me.s.row(k).is_some() { me.s.describe(k) } else { me.s.describe_nested(k) }).unwrap_or_else(|| t!("— не задано —").into());
                    let w = (ui.available_width() - 90.0).clamp(120.0, 420.0);
                    let b = egui::Button::new(t).truncate().min_size([120.0, 20.0].into());
                    let r = ui.scope(|ui| {
                        ui.set_max_width(w);
                        ui.add(b)
                    });
                    let name = k.and_then(|k| me.s.row(k)).map(|r| r.name.to_string()).unwrap_or_default();
                    if r.inner.on_hover_text(if name.is_empty() { t!("Выбрать запись").into() } else { name }).clicked() {
                        me.acts.push(Act::Pick { path: path.into(), sigs, add: None });
                    }
                    if let Some(k) = k {
                        if ui.small_button("→").on_hover_text(t!("Перейти к записи")).clicked() {
                            me.acts.push(Act::Go(k));
                        }
                        if me.s.sig_of(k).is_some_and(|s| matches!(&s, b"SNDR" | b"SOUN" | b"MUST" | b"MUSC")) && named(ui.small_button("▶"), t!("Прослушать звук")).on_hover_text(t!("Прослушать")).clicked() {
                            me.acts.push(Act::Hear(k));
                        }
                        if !removable && !n.optional && ui.small_button("⊘").on_hover_text(t!("Очистить")).clicked() {
                            me.op(EOp::Set(path.into(), EVal::Form(None)));
                        }
                    }
                }
                (Ty::ZStr | Ty::LStr | Ty::LenStr2 | Ty::LenStr4, Val::Str(_) | Val::LStr(..)) => {
                    let cur = match v {
                        Val::Str(s) => s.clone(),
                        Val::LStr(_, t) => t.clone().unwrap_or_default(),
                        _ => unreachable!(),
                    };
                    let sound = matches!(ty, Ty::ZStr) && [".wav", ".xwm", ".fuz"].iter().any(|e| cur.to_lowercase().ends_with(e));
                    if sound && named(ui.small_button("▶"), t!("Прослушать файл")).on_hover_text(t!("Прослушать")).clicked() {
                        me.acts.push(Act::Listen(cur.clone()));
                    }
                    let w = (ui.available_width() - 48.0).max(120.0);
                    if path == "EditorID" {
                        // EditorID проверяется целиком, поэтому применяется по Enter или уходу из поля.
                        let id = ui.scope_id().with(("edid", me.s.revision));
                        let mut t: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| cur.clone());
                        let r = named(ui.add(egui::TextEdit::singleline(&mut t).desired_width(w)), label);
                        if r.lost_focus() && t != cur {
                            me.set(path, Val::Str(t.clone()));
                            ui.data_mut(|d| d.remove::<String>(id));
                        } else if r.has_focus() {
                            ui.data_mut(|d| d.insert_temp(id, t));
                        }
                        return;
                    }
                    let mut t = cur.clone();
                    let multi = matches!(ty, Ty::LStr) && matches!(n.key, "Text" | "Description") || cur.contains('\n');
                    let r = if multi {
                        let rows = if n.key == "Text" { 10 } else { 2 };
                        ui.add(egui::TextEdit::multiline(&mut t).desired_width(w).desired_rows(rows))
                    } else {
                        ui.add(egui::TextEdit::singleline(&mut t).desired_width(w))
                    };
                    let r = named(r, label);
                    if r.changed() && t != cur {
                        me.set(path, Val::Str(t));
                    }
                }
                (Ty::Rgba, Val::Bytes(b)) => {
                    let mut c = [b[0], b[1], b[2]];
                    if named(ui.color_edit_button_srgb(&mut c), label).changed() {
                        me.set(path, Val::Bytes(vec![c[0], c[1], c[2], b[3]]));
                    }
                    ui.weak(format!("{} {} {}", b[0], b[1], b[2]));
                }
                (_, Val::None) => {
                    ui.weak("—");
                }
                _ => {
                    ui.colored_label(ACCENT.gamma_multiply(0.6), me.s.fmt_val(me.plugin, ty, v));
                }
            }),
        }
    }
}
