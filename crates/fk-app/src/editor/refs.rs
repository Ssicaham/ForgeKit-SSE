//! Ссылки на размещённые объекты: выбор из ячейки, поиск по имени во всей игре, щелчок в окне мира.
use super::*;
use fk_core::place::placed_as;
use fk_core::stage::Area;

/// Имена всех размещённых объектов, у которых они есть.
type Named = Arc<Vec<(String, Key)>>;

/// Окно «Выбор объекта».
pub struct RefPicker {
    pub target: Target,
    /// Показывать только объекты с таким базовым типом.
    only: Option<Sig>,
    q: String,
    cell: Option<Key>,
    list: Option<((u64, Option<Key>, String), Vec<(Key, String)>)>,
    focus: bool,
}
impl RefPicker {
    pub fn new(target: Target, only: Option<Sig>, cell: Option<Key>) -> RefPicker {
        RefPicker { target, only, q: String::new(), cell, list: None, focus: true }
    }
}
#[derive(Default)]
pub struct Names {
    ready: Option<(u64, Named)>,
    rx: Option<(u64, Receiver<Vec<(String, Key)>>)>,
}

/// Поле ждёт размещённый объект, а не обычную запись.
pub fn wants_ref(sigs: &[Sig]) -> bool {
    sigs.first().is_some_and(|s| matches!(s, b"REFR" | b"ACHR" | b"PGRE" | b"PHZD"))
}

impl Editor {
    /// Ячейка, из которой удобнее всего выбирать: открытая в окне мира или та, где стоит сам объект.
    fn near_cell(&self) -> Option<Key> {
        match self.world.area {
            Some(Area::Inside(c)) => Some(c),
            Some(Area::Outside(w, g)) => self.s.grid_cell(w, g),
            None => self.current.and_then(|k| self.s.placed(k)).map(|p| p.cell).or(self.cells_view.cell),
        }
    }
    pub(super) fn pick_ref(&mut self, t: Target, only: Option<Sig>) {
        self.ref_picker = Some(RefPicker::new(t, only, self.near_cell()));
    }
    /// Имена объектов всей игры собираются в фоне при первом обращении.
    fn poll_names(&mut self) {
        let n = &mut self.names;
        if let Some((rev, rx)) = &n.rx {
            if let Ok(v) = rx.try_recv() {
                n.ready = Some((*rev, Arc::new(v)));
                n.rx = None;
            }
        }
        if n.rx.is_none() && n.ready.as_ref().is_none_or(|r| r.0 != self.s.revision) {
            let (tx, rx) = channel();
            let s = self.s.share();
            std::thread::spawn(move || tx.send(s.named_refs()));
            n.rx = Some((self.s.revision, rx));
        }
    }
    pub(super) fn ref_picker_ui(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.ref_picker.take() else { return };
        self.poll_names();
        if self.names.ready.is_none() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let key = (self.s.revision + self.names.ready.is_some() as u64 * (1 << 40), p.cell, p.q.to_lowercase());
        if p.list.as_ref().is_none_or(|l| l.0 != key) {
            let s = &self.s;
            let words: Vec<&str> = key.2.split_whitespace().collect();
            let fits = |t: &str| { let t = t.to_lowercase(); words.iter().all(|w| t.contains(w)) };
            let kind = |k: Key| p.only.is_none_or(|o| s.placed(k).and_then(|r| r.base).and_then(|b| s.sig_of(b)) == Some(o));
            let line = |r: &fk_core::world::Placed| {
                let base = r.base.and_then(|b| s.row(b)).map_or(String::new(), |b| b.edid.to_string());
                format!("{}{} · {}", if r.edid.is_empty() { String::new() } else { format!("{} · ", r.edid) }, base, s.form_id(r.key))
            };
            let mut v: Vec<(Key, String)> = p.cell.map(|c| s.placed_in(c)).unwrap_or_default().iter().filter(|r| !r.deleted()).map(|r| (r.key, line(r))).filter(|r| fits(&r.1)).filter(|r| kind(r.0)).collect();
            v.sort_by_cached_key(|r| r.1.to_lowercase());
            // Дальше — объекты с именами из остальной игры: их ищут по EditorID.
            if let (Some((_, all)), false) = (&self.names.ready, words.is_empty()) {
                let have: HashSet<Key> = v.iter().map(|r| r.0).collect();
                v.extend(all.iter().filter(|(n, k)| fits(n) && !have.contains(k) && kind(*k)).take(300).map(|(n, k)| (*k, format!("{n} · {}", s.form_id(*k)))));
            }
            // Точный FormID находит что угодно.
            if let Ok(k) = s.resolve(p.q.trim()) {
                if s.placed(k).is_some() && !v.iter().any(|r| r.0 == k) {
                    v.insert(0, (k, s.describe_nested(k)));
                }
            }
            p.list = Some((key, v));
        }
        let (mut open, mut got, mut by_click) = (true, None, false);
        egui::Window::new(t!("Выбор объекта")).open(&mut open).collapsible(false).default_size([560.0, 420.0]).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let r = named(ui.add(egui::TextEdit::singleline(&mut p.q).hint_text(t!("EditorID, базовый объект или FormID")).desired_width(300.0)), t!("Поиск объекта для ссылки"));
                if std::mem::take(&mut p.focus) {
                    r.request_focus();
                }
                by_click = ui.add_enabled(self.world.stage.is_some(), egui::Button::new(t!("Указать в окне мира"))).on_hover_text(t!("Щёлкните нужный объект прямо в окне мира")).clicked();
            });
            let place = p.cell.map_or(t!("ячейка не открыта: ищите по EditorID").to_string(), |c| tf!("ячейка: {}", self.s.describe_nested(c)));
            ui.weak(place);
            let v = &p.list.as_ref().unwrap().1;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, v.len(), |ui, r| {
                for (k, t) in &v[r] {
                    if ui.add(egui::Button::selectable(false, t).truncate().min_size([ui.available_width(), 18.0].into())).clicked() {
                        got = Some(*k);
                    }
                }
            });
        });
        if by_click {
            self.world.want_ref = Some((p.target, p.only));
            self.go(Mode::World);
        } else if let Some(k) = got {
            self.picked(p.target, k);
        } else if open && !ctx.input(|i| i.key_pressed(K::Escape)) {
            self.ref_picker = Some(p);
        }
    }

    /// Строка действий над размещённым объектом: то, что в CK разбросано по вкладкам окна Reference.
    pub(super) fn ref_card(&mut self, ui: &mut Ui, k: Key) {
        let Some(p) = self.s.placed(k) else { return };
        let base = p.base.map(|b| (b, self.s.row(b).map_or_else(|| self.s.describe(b), |r| r.edid.to_string()), self.s.sig_of(b)));
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("Показать в окне мира")).clicked() {
                self.open_cell(p.cell, Some(k));
            }
            if let Some((b, n, _)) = &base {
                ui.weak(t!("базовый объект:"));
                if ui.link(n).clicked() {
                    self.goto(*b);
                }
            }
            if ui.button(t!("Заменить…")).on_hover_text(t!("Другой базовый объект на том же месте")).clicked() {
                let same = |s: &Sig| placed_as(*s) == Some(p.sig);
                let sigs: Vec<Sig> = schema().records.iter().map(|r| r.sig).filter(|s| same(s)).collect();
                self.picker = Some(Picker::new(Target::Base(vec![k]), &sigs));
            }
            let mut kept = p.persistent();
            if ui.checkbox(&mut kept, t!("постоянный")).on_hover_text(t!("Persistent Reference: объект загружен всегда. ForgeKit включает это сам, когда на объект кто-то ссылается")).changed() {
                let r = self.s.set_persistent(&[k], kept);
                self.done(r, |_| None);
            }
        });
        if base.is_some_and(|b| b.2 == Some(*b"DOOR")) {
            ui.horizontal_wrapped(|ui| {
                if let Some((far, _)) = p.door {
                    ui.weak(t!("ведёт к:"));
                    if ui.link(self.s.placed(far).map_or_else(|| self.s.describe(far), |f| self.s.describe_nested(f.cell))).on_hover_text(t!("Открыть ту сторону в окне мира")).clicked() {
                        if let Some(f) = self.s.placed(far) {
                            self.open_cell(f.cell, Some(far));
                        }
                    }
                }
                if ui.button(t!("Соединить с дверью…")).on_hover_text(t!("Обе двери будут вести друг к другу")).clicked() {
                    self.pick_ref(Target::Door(k), Some(*b"DOOR"));
                }
            });
        }
    }

    /// Выбранная запись или объект попадает туда, для чего её выбирали.
    pub(super) fn picked(&mut self, t: Target, f: Key) {
        match t {
            Target::Field(k, path) => {
                let r = self.s.edit(k, &[EOp::Set(path, EVal::Form(Some(f)))]);
                self.done(r, |_| None);
            }
            Target::List(k, l, i, tail) => {
                let r = self.s.edit(k, &[EOp::Add(l.clone()), EOp::Set(format!("{l}[{i}]{tail}"), EVal::Form(Some(f)))]);
                self.done(r, |_| None);
            }
            Target::GroupField(k, paths) => {
                let ops: Vec<EOp> = paths.into_iter().map(|p| EOp::Set(p, EVal::Form(Some(f)))).collect();
                let r = self.s.edit(k, &ops);
                self.done(r, |_| None);
            }
            Target::GroupList(k, items) => {
                let mut ops = vec![];
                for (l, i, tail) in items {
                    ops.push(EOp::Add(l.clone()));
                    ops.push(EOp::Set(format!("{l}[{i}]{tail}"), EVal::Form(Some(f))));
                }
                let r = self.s.edit(k, &ops);
                self.done(r, |_| None);
            }
            Target::Deed => if let Some(d) = &mut self.deeds { d.to = Some(f) },
            Target::DeedWord => if let Some(d) = &mut self.deeds { d.word = Some(f) },
            Target::Quest => {
                self.qw = quest::QuestWin { key: Some(f), tab: self.qw.tab, ..Default::default() };
            }
            Target::Speaker => self.voice.npc = Some(f),
            Target::Talker => self.qw.graph.who = Some(f),
            Target::Template(k) => {
                let r = self.s.apply_template(k, f);
                self.done(r, |_| Some(t!("Шаблон применён").into()));
            }
            Target::Link(i) => {
                let r = self.s.link_topic(i, f, true);
                self.done(r, |_| None);
            }
            Target::StoryQuest(n) => {
                let i = self.s.story_quests(n).len();
                let r = self.s.edit(n, &[EOp::Add("Quests".into()), EOp::Set(format!("Quests[{i}].Quest"), EVal::Form(Some(f)))]);
                self.done(r, |_| None);
            }
            Target::Bulk => {
                if let Some(b) = &mut self.bulk {
                    b.form = Some(f);
                }
            }
            Target::Crop(r, up) => {
                let r = self.region_add(r, up, &[f]);
                self.done(r, |_| None);
            }
            Target::Base(v) => {
                let r = self.s.swap_base(&v, f);
                self.done(r, |_| Some(tf!("Заменено объектов: {}", v.len())));
            }
            Target::Door(k) => {
                let r = self.s.join_doors(k, f);
                self.done(r, |_| Some(t!("Двери соединены").into()));
            }
            Target::Chain(v) => {
                let r = self.s.link(&v, Some(f));
                self.done(r, |_| Some(t!("Объекты связаны").into()));
            }
            Target::Solid(s) => self.place_volume(s, f),
        }
    }
}
