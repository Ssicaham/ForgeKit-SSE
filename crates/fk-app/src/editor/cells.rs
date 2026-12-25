//! Панель «Ячейки»: миры и внутренние ячейки слева, объекты выбранной ячейки справа — Cell View из CK.
use super::*;
use fk_core::stage::Area;
use fk_core::world::{Map, Placed};

pub struct Cells {
    /// Все ячейки и отпечаток, по которому видно, что список устарел.
    map: Option<(u64, Arc<Map>)>,
    rx: Option<(u64, Receiver<Map>)>,
    checked: Option<u64>,
    /// `None` — внутренние ячейки, иначе мир.
    pub world: Option<Key>,
    pub find: String,
    go: [String; 2],
    sort: (usize, bool),
    list: Option<(ListKey, Vec<(Key, Option<(i32, i32)>)>)>,
    pub cell: Option<Key>,
    refs: Option<(RefKey, Vec<Line>)>,
    pub find_ref: String,
    /// Только выбранные и только видимые в окне мира.
    pub only_picked: bool,
    pub only_shown: bool,
    sort_ref: (usize, bool),
    /// Какой объект последним показали в списке.
    shown: Option<Key>,
}
type ListKey = (u64, u64, Option<Key>, String, (usize, bool));
type RefKey = (u64, Key, String, (usize, bool));
/// Строка списка объектов.
struct Line {
    at: Placed,
    base: String,
    kind: String,
}
impl Default for Cells {
    fn default() -> Cells {
        Cells { map: None, rx: None, checked: None, world: None, find: String::new(), go: Default::default(), sort: (0, false), list: None, cell: None, refs: None, find_ref: String::new(), only_picked: false, only_shown: false, sort_ref: (1, false), shown: None }
    }
}
impl Cells {
    pub fn map(&self) -> Option<&Arc<Map>> {
        self.map.as_ref().map(|m| &m.1)
    }
}

/// Заголовок столбца с сортировкой.
fn head(ui: &mut Ui, sort: &mut (usize, bool), i: usize, t: &str) {
    let arrow = if sort.0 != i { "" } else if sort.1 { " ▼" } else { " ▲" };
    if ui.add(egui::Button::new(RichText::new(format!("{t}{arrow}")).strong()).frame(false)).clicked() {
        *sort = (i, sort.0 == i && !sort.1);
    }
}

impl Editor {
    /// Список ячеек готовится в фоне: у игры их 74 тысячи.
    fn poll_cells(&mut self, ctx: &egui::Context) {
        let c = &mut self.cells_view;
        if let Some((stamp, rx)) = &c.rx {
            if let Ok(m) = rx.try_recv() {
                c.map = Some((*stamp, Arc::new(m)));
                c.rx = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if c.checked != Some(self.s.revision) && c.rx.is_none() {
            c.checked = Some(self.s.revision);
            let stamp = self.s.cells_stamp();
            if c.map.as_ref().is_none_or(|m| m.0 != stamp) {
                let (tx, rx) = channel();
                let s = self.s.share();
                std::thread::spawn(move || tx.send(s.map()));
                c.rx = Some((stamp, rx));
            }
        }
    }

    pub(super) fn cells_ui(&mut self, ui: &mut Ui) {
        self.poll_cells(ui.ctx());
        if self.cells_view.map.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Читаю список ячеек…"));
            });
            return;
        }
        // В узкой панели объекты стоят под ячейками, в широкой — рядом с ними.
        let room = ui.available_size();
        if room.x < 620.0 {
            egui::Panel::top("cells above").resizable(true).default_size(room.y * 0.5).max_size(side(room.y, 110.0)).show(ui, |ui| self.cell_list(ui));
        } else {
            egui::Panel::left("cell list").resizable(true).default_size(330.0).max_size(side(room.x, 200.0)).show(ui, |ui| self.cell_list(ui));
        }
        self.ref_list(ui);
    }

    fn cell_list(&mut self, ui: &mut Ui) {
        let map = self.cells_view.map.clone().unwrap();
        let name = |s: &Session, k: Key| s.row(k).map_or(String::new(), |r| if r.edid.is_empty() { r.name.to_string() } else { r.edid.to_string() });
        let mut open: Option<(i32, i32)> = None;
        ui.horizontal(|ui| {
            let c = &mut self.cells_view;
            let now = c.world.map_or(t!("Внутренние ячейки").to_string(), |w| name(&self.s, w));
            let r = egui::ComboBox::from_id_salt("space").width(180.0).height(400.0).selected_text(now).show_ui(ui, |ui| {
                ui.selectable_value(&mut c.world, None, tf!("Внутренние ячейки ({})", map.1.inside.len()));
                let mut w: Vec<(String, Key, usize)> = map.1.worlds.iter().map(|w| (name(&self.s, w.key), w.key, w.grid.len())).collect();
                w.sort_by_key(|x| x.0.to_lowercase());
                for (n, k, cells) in w {
                    ui.selectable_value(&mut c.world, Some(k), format!("{n} ({cells})"));
                }
            });
            named(r.response, t!("Мир"));
            if c.world.is_some() {
                let mut enter = false;
                for (i, n) in ["X", "Y"].iter().enumerate() {
                    let r = named(ui.add(egui::TextEdit::singleline(&mut c.go[i]).hint_text(*n).desired_width(34.0)), &tf!("Ячейка {n}"));
                    enter |= r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                }
                if ui.button(t!("Перейти")).on_hover_text(t!("Открыть место с этими координатами, даже если записи ячейки там ещё нет")).clicked() || enter {
                    if let (Ok(x), Ok(y)) = (c.go[0].trim().parse(), c.go[1].trim().parse()) {
                        open = Some((x, y));
                    }
                }
                if ui.button(t!("Новый мир…")).on_hover_text(t!("Ячейки в нём появятся сами, когда вы начнёте ставить объекты")).clicked() {
                    self.ask = Some(Ask::new(AskKind::World, String::new()));
                }
            } else if ui.button(t!("Новая…")).on_hover_text(t!("Создать внутреннюю ячейку")).clicked() {
                self.ask = Some(Ask::new(AskKind::Cell(None), String::new()));
            }
        });
        if let (Some(g), Some(w)) = (open, self.cells_view.world) {
            self.world.open(Area::Outside(w, g), None);
            self.cells_view.cell = self.s.grid_cell(w, g);
            self.go(Mode::World);
        }
        named(ui.add(egui::TextEdit::singleline(&mut self.cells_view.find).hint_text(t!("Найти ячейку: имя или координаты")).desired_width(f32::INFINITY)), t!("Поиск ячейки"));
        let c = &mut self.cells_view;
        let key = (map.0, self.s.revision, c.world, c.find.to_lowercase(), c.sort);
        if c.list.as_ref().is_none_or(|l| l.0 != key) {
            let words: Vec<&str> = key.3.split_whitespace().collect();
            let all: Vec<(Key, Option<(i32, i32)>)> = match c.world.and_then(|w| map.1.world(w)) {
                Some(w) => w.home.iter().map(|h| (*h, None)).chain(w.grid.iter().map(|(g, k)| (*k, Some(*g)))).collect(),
                None => map.1.inside.iter().map(|k| (*k, None)).collect(),
            };
            let s = &self.s;
            let mut v: Vec<(Key, Option<(i32, i32)>)> = all.into_iter().filter(|(k, g)| {
                let at = g.map_or(String::new(), |g| format!("{},{}", g.0, g.1));
                s.row(*k).is_some_and(|r| words.iter().all(|w| r.lower.contains(w) || at == *w || s.form_id(*k).to_lowercase().contains(w)))
            }).collect();
            let (by, down) = c.sort;
            // Безымянные ячейки идут после названных.
            v.sort_by_cached_key(|(k, g)| {
                let r = s.row(*k).unwrap();
                let t = |t: &str| (t.is_empty(), t.to_lowercase());
                match by {
                    1 => (t(&r.name), *g, *k),
                    2 => ((g.is_none(), String::new()), *g, *k),
                    3 => ((false, String::new()), None, *k),
                    _ => (t(&r.edid), *g, *k),
                }
            });
            if down {
                v.reverse();
            }
            c.list = Some((key, v));
        }
        let list = &c.list.as_ref().unwrap().1;
        let (mut sort, chosen) = (c.sort, c.cell);
        let (mut click, mut act) = (None, None);
        let outside = c.world.is_some();
        let mut t = TableBuilder::new(ui).id_salt(("cells", outside)).striped(true).sense(egui::Sense::click()).resizable(true).auto_shrink(false).column(Column::initial(140.0).clip(true)).column(Column::initial(100.0).clip(true));
        t = t.column(Column::initial(if outside { 56.0 } else { 70.0 }).clip(true));
        if outside {
            t = t.column(Column::initial(70.0).clip(true));
        }
        t.header(20.0, |mut h| {
            h.col(|ui| head(ui, &mut sort, 0, t!("Ячейка")));
            h.col(|ui| head(ui, &mut sort, 1, t!("Название")));
            if outside {
                h.col(|ui| head(ui, &mut sort, 2, "X, Y"));
            }
            h.col(|ui| head(ui, &mut sort, 3, "FormID"));
        }).body(|b| {
            b.rows(18.0, list.len(), |mut row| {
                let (k, g) = list[row.index()];
                let r = self.s.row(k).unwrap();
                row.set_selected(chosen == Some(k));
                let mut txt = |t: RichText| drop(row.col(|ui| drop(ui.add(egui::Label::new(t).selectable(false).truncate()))));
                let n = if !r.edid.is_empty() { RichText::new(&*r.edid) } else if outside && g.is_none() { RichText::new(t!("постоянные объекты мира")).weak() } else { RichText::new(t!("без имени")).weak() };
                txt(if !r.active { n } else if key_plugin(k) == self.s.active.idx { n.color(OKC) } else { n.color(ACCENT) });
                txt(RichText::new(&*r.name));
                if outside {
                    txt(RichText::new(g.map_or("—".into(), |g| format!("{}, {}", g.0, g.1))));
                }
                txt(RichText::new(self.s.form_id(k)).monospace().weak());
                let r = row.response();
                if r.clicked() || r.secondary_clicked() {
                    click = Some(k);
                }
                if r.double_clicked() {
                    act = Some((0, k));
                }
                r.context_menu(|ui| {
                    let own = key_plugin(k) == self.s.active.idx;
                    for (i, on, t) in [(0, g.is_some() || !outside, t!("Открыть в окне мира")), (1, true, t!("Свойства ячейки")), (2, !outside, t!("Копия ячейки…")), (3, own, t!("Удалить ячейку…")), (4, !own && self.s.active.records.contains_key(&k), t!("Вернуть к исходной…"))] {
                        if ui.add_enabled(on, egui::Button::new(t)).clicked() {
                            act = Some((i, k));
                        }
                    }
                });
            });
        });
        self.cells_view.sort = sort;
        if let Some(k) = click {
            self.cells_view.cell = Some(k);
            self.current = Some(k);
        }
        match act {
            Some((0, k)) => self.open_cell(k, None),
            Some((1, k)) => {
                self.open(k);
                self.tab = Tab::Fields;
                self.show_pane(dock::Pane::Record);
            }
            Some((2, k)) => self.ask = Some(Ask::new(AskKind::Cell(Some(k)), format!("{}Copy", name(&self.s, k)))),
            Some((_, k)) => self.confirm = Some(Confirm::Remove(vec![k])),
            None => {}
        }
    }

    fn ref_list(&mut self, ui: &mut Ui) {
        let Some(cell) = self.cells_view.cell.filter(|c| self.s.exists(*c)) else {
            ui.centered_and_justified(|ui| ui.weak(t!("Выберите ячейку в списке. Двойной щелчок откроет её в окне мира")));
            return;
        };
        ui.horizontal(|ui| {
            let c = &mut self.cells_view;
            ui.checkbox(&mut c.only_picked, t!("выбранные")).on_hover_text(t!("Показать только выбранное в окне мира"));
            ui.checkbox(&mut c.only_shown, t!("видимые")).on_hover_text(t!("Не показывать то, что спрятано в окне мира"));
            named(ui.add(egui::TextEdit::singleline(&mut c.find_ref).hint_text(t!("Найти объект: имя, базовый объект, тип, FormID")).desired_width(f32::INFINITY)), t!("Поиск объекта"));
        });
        let c = &mut self.cells_view;
        let key = (self.s.revision, cell, c.find_ref.to_lowercase(), c.sort_ref);
        if c.refs.as_ref().is_none_or(|l| l.0 != key) {
            let s = &self.s;
            let mut all = s.placed_in(cell);
            // Постоянные объекты внешней ячейки лежат отдельно, но стоят в ней же.
            if let (Some(w), Some((Some(g), h))) = (s.world_of(cell), s.cell_at(cell)) {
                if h.flags & fk_core::plugin::F_PERSISTENT == 0 {
                    all.extend(s.home_cell(w).map(|h| s.placed_in(h)).unwrap_or_default().into_iter().filter(|p| p.spot.grid() == g));
                }
            }
            let words: Vec<&str> = key.2.split_whitespace().collect();
            let mut v: Vec<Line> = all.into_iter().map(|at| {
                let base = at.base.map_or(t!("нет").into(), |b| s.row(b).map_or_else(|| s.form_id(b), |r| if r.edid.is_empty() { r.name.to_string() } else { r.edid.to_string() }));
                let kind = at.base.and_then(|b| s.sig_of(b)).map_or(String::new(), sig_str);
                Line { at, base, kind }
            }).filter(|l| {
                let t = format!("{}\n{}\n{}\n{}", l.at.edid, l.base, l.kind, s.form_id(l.at.key)).to_lowercase();
                words.iter().all(|w| t.contains(w))
            }).collect();
            let (by, down) = c.sort_ref;
            v.sort_by_cached_key(|l| (match by {
                0 => (l.at.edid.is_empty(), l.at.edid.to_lowercase()),
                2 => (false, l.kind.clone()),
                4 => (!l.at.persistent(), String::new()),
                5 => (!l.at.disabled(), String::new()),
                6 => (l.at.lock.is_none(), String::new()),
                7 => (l.at.owner.is_none(), String::new()),
                3 => (false, String::new()),
                _ => (false, l.base.to_lowercase()),
            }, l.at.key));
            if down {
                v.reverse();
            }
            c.refs = Some((key, v));
        }
        let all = &c.refs.as_ref().unwrap().1;
        let hidden: HashSet<Key> = if c.only_shown { self.world.stage.iter().flat_map(|s| &s.things).filter(|t| !self.world.shown(t)).map(|t| t.at.key).collect() } else { HashSet::new() };
        let list: Vec<&Line> = all.iter().filter(|l| (!c.only_picked || self.world.picked.contains(&l.at.key)) && !hidden.contains(&l.at.key)).collect();
        let mut sort = c.sort_ref;
        let main = self.world.picked.last().copied();
        let mut act = None;
        let mut t = TableBuilder::new(ui).id_salt("refs").striped(true).sense(egui::Sense::click()).resizable(true).auto_shrink(false);
        for w in [100.0, 150.0, 46.0, 74.0, 40.0, 40.0, 60.0, 90.0] {
            t = t.column(Column::initial(w).clip(true));
        }
        // Выбранное в окне мира показываем и в списке.
        if main != c.shown {
            if let Some(i) = main.and_then(|m| list.iter().position(|l| l.at.key == m)) {
                t = t.scroll_to_row(i, None);
            }
            c.shown = main;
        }
        t.header(20.0, |mut h| {
            for (i, n) in [t!("Имя"), t!("Базовый объект"), t!("Тип"), "FormID", t!("Пост."), t!("Откл."), t!("Замок"), t!("Владелец")].iter().enumerate() {
                h.col(|ui| head(ui, &mut sort, i, n));
            }
        }).body(|b| {
            b.rows(18.0, list.len(), |mut row| {
                let l = list[row.index()];
                let k = l.at.key;
                row.set_selected(self.world.picked.contains(&k) || self.current == Some(k));
                let mut txt = |t: RichText| drop(row.col(|ui| drop(ui.add(egui::Label::new(t).selectable(false).truncate()))));
                let mine = self.s.active.records.contains_key(&k);
                let color = |t: RichText| if l.at.deleted() { t.strikethrough().weak() } else if !mine { t } else if key_plugin(k) == self.s.active.idx { t.color(OKC) } else { t.color(ACCENT) };
                txt(color(RichText::new(&l.at.edid)));
                txt(color(RichText::new(&l.base)));
                txt(RichText::new(&l.kind).monospace().weak());
                txt(RichText::new(self.s.form_id(k)).monospace().weak());
                txt(RichText::new(if l.at.persistent() { t!("да") } else { "" }));
                txt(RichText::new(if l.at.disabled() { t!("да") } else { "" }));
                txt(RichText::new(match l.at.lock { None => "", Some(255) => t!("ключ"), Some(100..) => t!("мастер"), Some(75..) => t!("эксперт"), Some(50..) => t!("адепт"), Some(25..) => t!("ученик"), _ => t!("новичок") }));
                txt(RichText::new(l.at.owner.and_then(|o| self.s.row(o)).map_or(String::new(), |r| r.edid.to_string())));
                let r = row.response();
                if r.double_clicked() {
                    act = Some((0, k));
                } else if r.clicked() {
                    act = Some((if ui_ctrl(&r) { 5 } else { 1 }, k));
                } else if r.secondary_clicked() {
                    act = Some((1, k));
                }
                r.context_menu(|ui| {
                    for (i, t) in [(0, t!("Показать в окне мира")), (2, t!("Свойства объекта")), (3, t!("Базовый объект")), (4, t!("Удалить"))] {
                        if ui.button(t).clicked() {
                            act = Some((i, k));
                        }
                    }
                });
            });
        });
        self.cells_view.sort_ref = sort;
        let Some((a, k)) = act else { return };
        match a {
            0 => self.open_cell(cell, Some(k)),
            5 => match self.world.picked.iter().position(|p| *p == k) {
                Some(i) => drop(self.world.picked.remove(i)),
                None => self.world.picked.push(k),
            },
            1 => {
                self.world.picked = vec![k];
                self.cells_view.shown = Some(k);
                self.open(k);
            }
            2 => {
                self.open(k);
                self.tab = Tab::Fields;
                self.show_pane(dock::Pane::Record);
            }
            3 => {
                if let Some(b) = self.s.placed(k).and_then(|p| p.base) {
                    self.goto(b);
                }
            }
            _ => {
                self.world.picked = vec![k];
                self.erase_picked();
            }
        }
    }
}
fn ui_ctrl(r: &egui::Response) -> bool {
    r.ctx.input(|i| i.modifiers.command)
}
