//! Главное окно: дерево типов, таблица записей, форма, сравнение, ссылки, проверка.
pub mod assist;
mod cells;
pub mod checks;
mod code;
pub mod copies;
pub mod faces;
pub mod lod;
mod loot;
pub mod deeds;
pub mod manager;
pub mod pack;
pub mod crops;
pub mod dock;
pub mod drive;
pub mod keys;
mod graph;
pub mod layers;
pub mod pile;
pub mod hunt;
mod palette;
pub mod proctree;
mod quest;
mod refs;
mod scene;
mod story;
pub mod texts;
pub mod voice;
pub mod landmode;
pub mod navgen;
pub mod navmode;
pub mod regions;
pub mod wide;
mod flowmode;
pub mod relief;
mod options;
pub mod tools;
pub mod view;
pub mod work;
pub mod world;

use crate::dialogs::{BulkAct, BulkDlg, Create, Picker, ScriptAct, ScriptDlg, Target};
use crate::form::{Act, Form};
use crate::{named, ACCENT, ERR, OKC};
use eframe::egui::{self, Key as K, Modifiers, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use fk_core::pex::Library;
use fk_core::plugin::RecHeader;
use fk_core::query::{cells, columns, Cell, Query};
use fk_core::schema::{schema, RecordDef};
use fk_core::session::*;
use fk_core::tree::{self, Decoded};
use fk_core::{env, sig_str, Sig};
use keys::Cmd;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CATS: [&str; 8] = ["Предметы", "Персонажи", "Магия", "Квесты и диалоги", "Мир", "Эффекты и вид", "Звук", "Служебные"];
/// Раздел для типов, которых в схеме нет. Разделы сравниваются по этим строкам, переводятся только при показе.
const OTHER: &str = "Прочее";
/// Наибольший размер боковой части панели: основной достаётся `keep` точек, а когда места мало — половина.
/// Иначе в тесной панели части ложатся друг на друга.
fn side(room: f32, keep: f32) -> f32 {
    (room - keep).max(room * 0.5).max(1.0)
}

/// Живут внутри ячеек и тем: открываются на вкладке «Содержимое».
const HIDDEN_TYPES: &[&[u8; 4]] = &[b"REFR", b"ACHR", b"PGRE", b"PMIS", b"PARW", b"PBEA", b"PFLA", b"PCON", b"PBAR", b"PHZD", b"LAND", b"NAVM", b"NAVI", b"INFO"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scope {
    All,
    Cat(&'static str),
    Sig(Sig),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Fields,
    Compare,
    Refs,
    Nested,
}

enum RefState {
    Building(Receiver<Refs>),
    Ready(Arc<Refs>),
}

fn id_warn() -> &'static str {
    t!("Файлы с FormID в имени (FaceGen, озвучка .fuz) и сохранения игры со старыми номерами нужно обновить отдельно.")
}

/// Что показано в середине окна.
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Mode {
    Table,
    Quest,
    Scripts,
    Story,
    World,
    Voice,
}

/// Запрос имени для новой записи или скрипта.
struct Ask {
    kind: AskKind,
    text: String,
    /// Родительский скрипт.
    ext: String,
    err: Option<String>,
    focus: bool,
}
#[derive(Clone, Copy)]
enum AskKind {
    Quest,
    Branch(Key),
    Topic(Key, Option<Key>),
    Scene(Key),
    Package(Key),
    Story(Sig, Key),
    /// Новая ячейка или копия этой.
    Cell(Option<Key>),
    World,
    Region,
    Script,
}
impl Ask {
    fn new(kind: AskKind, text: String) -> Ask {
        Ask { kind, text, ext: "Quest".into(), err: None, focus: true }
    }
}

enum Confirm {
    /// Файл изменён другой программой.
    Overwrite,
    Close,
    Back,
    Remove(Vec<Key>),
    /// Закрыть вкладку скрипта без сохранения.
    CloseDoc(String),
}

struct Meta {
    author: String,
    desc: String,
    light: bool,
    err: Option<String>,
}

type Cached = (Key, u64, u16, RecHeader, Arc<Result<Decoded, String>>, &'static RecordDef);
type ViewKey = (String, Scope, u64, (usize, bool), usize);

pub struct Editor {
    pub s: Session,
    pub query: String,
    pub scope: Scope,
    sort: (usize, bool),
    pub view: Vec<u32>,
    view_key: Option<ViewKey>,
    cells: HashMap<Key, Vec<Cell>>,
    cells_rev: (Scope, u64),
    counts: (u64, HashMap<Sig, usize>),
    pub sel: HashSet<Key>,
    anchor: usize,
    pub current: Option<Key>,
    back: Vec<Key>,
    fwd: Vec<Key>,
    scroll_to: Option<usize>,
    tab: Tab,
    show_empty: bool,
    field_filter: String,
    refs: RefState,
    ref_cache: Option<(Key, u64, Vec<Key>)>,
    pub loot: loot::LootView,
    pub deeds: Option<deeds::Deeds>,
    pub pile: Option<pile::Pile>,
    pub checks: checks::Checks,
    pub keymap: keys::Keys,
    pub maps: relief::Maps,
    pub wide: wide::Wide,
    pub general: options::General,
    cmp_cache: Option<(Key, u64, Vec<(String, Vec<Option<String>>)>, bool)>,
    cmp_diff: bool,
    pub picker: Option<Picker>,
    pub procs: proctree::ProcTree,
    ref_picker: Option<refs::RefPicker>,
    names: refs::Names,
    create: Option<Create>,
    bulk: Option<BulkDlg>,
    script: Option<ScriptDlg>,
    pub manager: manager::Manager,
    pub alias_uses: Option<manager::AliasUses>,
    lib: Option<Arc<Library>>,
    lib_rx: Option<Receiver<(Arc<Library>, code::Sources)>>,
    pub mode: Mode,
    ask: Option<Ask>,
    pub qw: quest::QuestWin,
    pub code: code::Code,
    story: story::Story,
    decs: (u64, HashMap<Key, Cached>),
    nested: Option<(Key, u64, String, Vec<(Key, String)>)>,
    nested_q: String,
    meta: Option<Meta>,
    /// Смена ObjectID: запись, введённый номер, ошибка.
    renum: Option<(Key, String, Option<String>)>,
    confirm: Option<Confirm>,
    help: bool,
    pub options: bool,
    pub copies: copies::Copies,
    pub pack: pack::Pack,
    pub faces: faces::Faces,
    pub lod: lod::Lod,
    pub voice: voice::VoiceWin,
    pub texts: texts::Texts,
    audio: Option<crate::sound::Audio>,
    /// Звуки игры и модов; читаются тем потоком, которому понадобились первым.
    sounds: voice::Sounds,
    pub issues: Option<Vec<Issue>>,
    pub msg: Option<(String, bool, Instant)>,
    focus_search: bool,
    last_edit: Instant,
    pub dock: dock::Dock,
    pub preview: view::Preview,
    pub world: world::World,
    pub cells_view: cells::Cells,
    pub palette: palette::Palette,
    pub work: work::Work,
    /// Язык текстов: нужен, чтобы восстановить сеанс после сбоя.
    pub lang: String,
    /// К какой записи прокрутить таблицу, когда список будет готов.
    show: Option<Key>,
    quit: bool,
    leave: bool,
    pub form_width: f32,
}

impl Editor {
    pub fn new(s: Session) -> Editor {
        let (tx, rx) = channel();
        let base = s.base.clone();
        std::thread::spawn(move || tx.send(Refs::build(&base)));
        let msg = (!s.warnings.is_empty()).then(|| (s.warnings.join("; "), true, Instant::now()));
        let mut e = Editor {
            dock: Default::default(), preview: Default::default(), world: Default::default(), cells_view: Default::default(), palette: Default::default(), work: Default::default(), lang: "russian".into(), show: None,
            s, query: String::new(), scope: Scope::Cat(t!("Предметы")), sort: (0, false), view: vec![], view_key: None,
            cells: HashMap::new(), cells_rev: (Scope::All, 0), counts: (u64::MAX, HashMap::new()), sel: HashSet::new(), anchor: 0, current: None,
            back: vec![], fwd: vec![], scroll_to: None, tab: Tab::Fields, show_empty: false, field_filter: String::new(),
            refs: RefState::Building(rx), ref_cache: None, loot: Default::default(), deeds: None, pile: None, checks: Default::default(), keymap: keys::Keys::load(), maps: Default::default(), wide: Default::default(), general: Default::default(), cmp_cache: None, cmp_diff: true, picker: None, procs: Default::default(), ref_picker: None, names: Default::default(), create: None, bulk: None, renum: None, script: None, manager: Default::default(), alias_uses: None, lib: None, lib_rx: None, mode: Mode::Table, ask: None, qw: Default::default(), code: Default::default(), story: Default::default(), decs: (0, HashMap::new()), nested: None, nested_q: String::new(), meta: None,
            confirm: None, help: false, options: false, copies: Default::default(), pack: Default::default(), faces: Default::default(), lod: Default::default(), voice: Default::default(), texts: Default::default(), audio: None, sounds: Default::default(), issues: None, msg, focus_search: false, last_edit: Instant::now(), quit: false, leave: false, form_width: 0.0,
        };
        e.s.rules = options::load();
        e.world.handling = drive::Handling::load();
        e.general = options::General::load();
        e.work.copy_every = Duration::from_secs(e.general.copy as u64);
        e.scan_lib();
        e.log_opened();
        e
    }
    /// Перечитать собранные скрипты в фоне; до готовности работает прежний список.
    fn scan_lib(&mut self) {
        let (tx, rx) = channel();
        let data = self.data();
        // Список исходников готовим там же: на Windows чтение папки с 14 тысячами скриптов заметно.
        std::thread::spawn(move || {
            let lib = Arc::new(Library::scan(&data));
            let env = code::Sources::new(&data, &lib);
            tx.send((lib, env))
        });
        self.lib_rx = Some(rx);
    }
    /// Сменить язык окна. Подписи полей лежат в готовых разборах записей, поэтому они строятся заново.
    pub fn set_language(&mut self, l: fk_lang::Lang) {
        fk_lang::set(l);
        self.decs = (0, HashMap::new());
        (self.cmp_cache, self.nested, self.ref_cache, self.issues, self.msg) = (None, None, None, None, None);
        self.cells.clear();
        self.view_key = None;
        self.qw.forget();
        self.dock.translate();
    }
    fn dirty(&self) -> bool {
        self.s.dirty() || self.code.dirty() || self.world.flow.unsaved() > 0
    }

    fn say(&mut self, t: impl Into<String>, err: bool) {
        self.msg = Some((t.into(), err, Instant::now()));
    }
    fn done<T>(&mut self, r: anyhow::Result<T>, ok: impl FnOnce(&T) -> Option<String>) -> Option<T> {
        self.last_edit = Instant::now();
        match r {
            Ok(v) => {
                if let Some(t) = ok(&v) {
                    self.say(t, false);
                }
                Some(v)
            }
            Err(e) => {
                self.say(format!("{e:#}"), true);
                None
            }
        }
    }

    pub fn open(&mut self, k: Key) {
        if self.current == Some(k) {
            return;
        }
        self.s.seal();
        self.back.extend(self.current);
        self.fwd.clear();
        self.current = Some(k);
    }
    /// Перейти к записи и показать её в таблице.
    fn goto(&mut self, k: Key) {
        self.open(k);
        self.sel = HashSet::from([k]);
        if let Some(sig) = self.s.row(k).map(|r| r.sig) {
            let shown = match self.scope {
                Scope::All => true,
                Scope::Sig(s) => s == sig,
                Scope::Cat(c) => schema().get_or_common(sig).category == c,
            };
            if !shown {
                self.scope = Scope::Sig(sig);
                self.query.clear();
            }
        }
        self.show = Some(k);
        self.refresh_view();
    }

    fn cols(&self) -> &'static [(&'static str, &'static str)] {
        match self.scope {
            Scope::Sig(s) => columns(s),
            _ => &[],
        }
    }

    fn selected(&self) -> Vec<Key> {
        // В других окнах выбрана ровно одна запись.
        if self.mode != Mode::Table {
            return self.current.into_iter().collect();
        }
        // В порядке таблицы, чтобы дубликаты и отчёты шли предсказуемо.
        let mut v: Vec<Key> = self.view.iter().map(|&i| self.s.rows[i as usize].key).filter(|k| self.sel.contains(k)).collect();
        if v.is_empty() {
            v.extend(self.current);
        }
        v
    }

    fn undo(&mut self, redo: bool) {
        self.last_edit = Instant::now() - Duration::from_secs(1);
        let undone = self.s.position();
        let r = if redo { self.s.redo() } else { self.s.undo() };
        if r.is_some() {
            // Код фрагмента живёт в исходнике скрипта: возвращаем его вместе с записью.
            self.replay_fragment(if redo { self.s.position() } else { undone }, redo);
        }
        if let Some(l) = r {
            self.say(format!("{}: {l}", if redo { t!("Повторено") } else { t!("Отменено") }), false);
        }
        if self.current.is_some_and(|k| !self.s.exists(k)) {
            self.current = None;
        }
        self.sel.retain(|k| self.s.exists(*k));
    }
    fn take_over(&mut self, k: Vec<Key>) {
        let n = k.len();
        self.run(t!("Перенос записей"), n, move |s| s.make_override(&k), move |e, r| {
            e.done(r, |_| Some(tf!("Перенесено записей: {n}")));
        });
    }
    fn duplicate(&mut self) {
        let k = self.selected();
        if k.is_empty() {
            return;
        }
        let r = self.s.duplicate(&k);
        if let Some(v) = self.done(r, |v| Some(tf!("Создано копий: {}", v.len()))) {
            self.goto(v[0]);
            self.sel = v.into_iter().collect();
        }
    }
    fn start_create(&mut self) {
        let sig = match self.scope {
            Scope::Sig(s) if no_create(s).is_none() => s,
            _ => self.current.and_then(|k| self.s.sig_of(k)).filter(|s| no_create(*s).is_none()).unwrap_or(*b"WEAP"),
        };
        let basis = self.current.filter(|k| self.s.sig_of(*k) == Some(*b"RACE")).or_else(|| self.s.resolve("NordRace").ok());
        self.create = Some(Create { sig, basis, heads: true, edid: String::new(), focus: true, err: None });
    }
    fn start_bulk(&mut self) {
        let k = self.selected();
        if !k.is_empty() {
            self.bulk = Some(BulkDlg::new(&self.s, k));
        }
    }
    fn start_renum(&mut self) {
        let Some(k) = self.current else { return };
        if key_plugin(k) == self.s.active.idx {
            self.renum = Some((k, format!("{:06X}", key_id(k)), None));
        } else {
            self.say(t!("FormID можно менять только у собственных записей активного плагина"), true);
        }
    }
    fn ask_remove(&mut self) {
        let k: Vec<Key> = self.selected().into_iter().filter(|k| self.s.active.records.contains_key(k)).collect();
        if k.is_empty() {
            self.say(t!("Выбранных записей нет в активном плагине — удалять нечего"), true);
        } else {
            self.confirm = Some(Confirm::Remove(k));
        }
    }
    /// Возвращает `true`, если нужно вернуться на стартовый экран.
    pub fn ui(&mut self, ui: &mut Ui) -> bool {
        self.general.paint(ui.ctx());
        let ctx = ui.ctx().clone();
        if let RefState::Building(rx) = &self.refs {
            if let Ok(r) = rx.try_recv() {
                self.refs = RefState::Ready(Arc::new(r));
                self.ref_cache = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        if let Some((l, src)) = self.lib_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lib = Some(l);
            self.lib_rx = None;
            self.code.set_sources(src);
        }
        if self.work.ctx.is_none() {
            self.work.ctx = Some(ctx.clone());
        }
        self.poll_work();
        if self.dirty() {
            ctx.request_repaint_after(Duration::from_secs(5));
        }
        self.listen_keys(&ctx);
        self.keys(&ctx);
        self.refresh_view();
        if self.view_key.as_ref().is_some_and(|k| k.2 != self.s.revision) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty() && !self.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::Close);
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.dock_ui(ui));
        self.dialogs(&ctx);
        self.leave
    }

    fn table_pane(&mut self, ui: &mut Ui) {
        egui::Panel::left("tree").resizable(true).default_size(215.0).max_size(side(ui.available_width(), 260.0)).show(ui, |ui| self.tree(ui));
        self.table(ui);
    }
    fn record_pane(&mut self, ui: &mut Ui) {
        // Содержимое не должно раздвигать панель: ширину задаёт только пользователь.
        let r = ui.available_rect_before_wrap();
        self.form_width = r.width();
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
        c.set_clip_rect(r.intersect(ui.clip_rect()));
        self.record(&mut c);
        ui.allocate_rect(r, egui::Sense::hover());
    }

    fn modal(&self) -> bool {
        self.picker.is_some() || self.ref_picker.is_some() || self.create.is_some() || self.bulk.is_some() || self.script.is_some() || self.renum.is_some() || self.meta.is_some() || self.ask.is_some() || self.confirm.is_some() || self.heavy()
    }

    fn keys(&mut self, ctx: &egui::Context) {
        self.world.drop_flight(ctx);
        // Пока камера летит, клавиши её.
        if self.modal() || self.world.flying() {
            return;
        }
        // У окна мира свои клавиши: он сам решает, что делать с Ctrl+D, Del и F5.
        let world = self.dock.is(dock::Pane::World) || self.dock.is(dock::Pane::Cells);
        let place = if !world { keys::zone::TABLE } else { match self.world.tool {
            world::Tool::Objects => keys::zone::WORLD,
            world::Tool::Land => keys::zone::LAND,
            world::Tool::Nav => keys::zone::NAV,
            world::Tool::Region => keys::zone::REGION,
        } };
        let keys = self.bound();
        let hit = |c: Cmd| if c.def().zones == keys::zone::APP { keys.hit_app(ctx, c, place) } else { keys.hit(ctx, c) };
        // В коде отмена относится к тексту, а не к плагину.
        let in_code = self.mode == Mode::Scripts || ctx.memory(|m| m.focused()).is_some_and(|f| ctx.data(|d| d.get_temp::<bool>(f).is_some()));
        if !in_code {
            if hit(Cmd::Redo) && !self.maps.step(false) && !(self.flowing() && self.world.flow.step(false)) {
                self.undo(true);
            }
            if hit(Cmd::Undo) && !self.maps.step(true) && !(self.flowing() && self.world.flow.step(true)) {
                self.undo(false);
            }
        }
        if self.mode != Mode::Scripts && hit(Cmd::Texts) {
            self.open_texts(texts::Page::Find);
        }
        if hit(Cmd::Save) {
            self.save(false);
        }
        if !world && hit(Cmd::Search) {
            self.focus_search = true;
        }
        if self.mode != Mode::Scripts && !world {
            if hit(Cmd::Duplicate) {
                self.duplicate();
            }
            if hit(Cmd::Faces) {
                self.make_selected_faces();
            }
            if hit(Cmd::Create) {
                self.start_create();
            }
            if hit(Cmd::Bulk) {
                self.start_bulk();
            }
        }
        for (c, m) in [(Cmd::ToTable, Mode::Table), (Cmd::ToQuest, Mode::Quest), (Cmd::ToScripts, Mode::Scripts), (Cmd::ToStory, Mode::Story), (Cmd::ToVoice, Mode::Voice)] {
            if hit(c) {
                self.go(m);
            }
        }
        if hit(Cmd::ToWorld) {
            self.go_world();
        }
        if !world && hit(Cmd::Validate) {
            self.validate();
        }
        if hit(Cmd::Help) {
            self.help = !self.help;
        }
        if hit(Cmd::Back) {
            self.nav(true);
        }
        if hit(Cmd::Forward) {
            self.nav(false);
        }
        if ctx.egui_wants_keyboard_input() || self.mode == Mode::Scripts || world {
            return;
        }
        if hit(Cmd::Remove) {
            self.ask_remove();
        }
        if self.mode != Mode::Table {
            return;
        }
        if hit(Cmd::SelectAll) {
            self.sel = self.view.iter().map(|&i| self.s.rows[i as usize].key).collect();
        }
        let hit = |m: Modifiers, k: K| ctx.input_mut(|i| i.consume_key(m, k));
        let step = if hit(Modifiers::NONE, K::ArrowDown) { 1i64 } else if hit(Modifiers::NONE, K::ArrowUp) { -1 } else { 0 };
        if step != 0 && !self.view.is_empty() {
            let at = self.view.iter().position(|&i| Some(self.s.rows[i as usize].key) == self.current).map_or(0, |p| p as i64 + step);
            let at = at.clamp(0, self.view.len() as i64 - 1) as usize;
            let k = self.s.rows[self.view[at] as usize].key;
            self.open(k);
            self.sel = HashSet::from([k]);
            self.anchor = at;
            self.scroll_to = Some(at);
        }
    }

    fn nav(&mut self, back: bool) {
        let (a, b) = if back { (&mut self.back, &mut self.fwd) } else { (&mut self.fwd, &mut self.back) };
        while let Some(k) = a.pop() {
            if self.s.exists(k) {
                b.extend(self.current);
                self.current = Some(k);
                self.sel = HashSet::from([k]);
                self.s.seal();
                return;
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let keys = self.bound();
        egui::MenuBar::new().ui(ui, |ui| {
            let item = |ui: &mut Ui, on: bool, t: &str, k: &str| ui.add_enabled(on, egui::Button::new(t).shortcut_text(k)).clicked();
            let any = !self.sel.is_empty() || self.current.is_some();
            ui.menu_button(t!("Файл"), |ui| {
                if item(ui, true, t!("Сохранить"), &keys.text(Cmd::Save)) {
                    self.save(false);
                }
                if item(ui, true, t!("Свойства плагина…"), "") {
                    let h = &self.s.active.header;
                    self.meta = Some(Meta { author: h.text(b"CNAM"), desc: h.text(b"SNAM"), light: is_light(self.s.active_name(), h.h.flags), err: None });
                }
                if item(ui, true, t!("Сжать FormID для ESL"), "") {
                    let n = self.s.active.records.len();
                    self.run(t!("Смена FormID"), n, |s| s.compact(), |e, r| {
                        e.done(r, |n| Some(if *n == 0 { t!("Все FormID уже в диапазоне ESL").into() } else { tf!("Сменили FormID записей: {n}. {}", id_warn()) }));
                        e.current = e.current.filter(|k| e.s.exists(*k));
                    });
                }
                if item(ui, true, t!("Тексты и выгрузки…"), &keys.text(Cmd::Texts)) {
                    self.open_texts(texts::Page::Find);
                }
                if item(ui, true, t!("Дальняя земля (LOD)…"), "") {
                    self.open_lod();
                }
                if item(ui, true, t!("Упаковать мод в архив…"), "") {
                    self.open_pack();
                }
                if item(ui, true, t!("Резервные копии…"), "") {
                    self.copies = copies::Copies::opened();
                }
                ui.separator();
                if item(ui, true, t!("Открыть другие плагины…"), "") {
                    if self.dirty() { self.confirm = Some(Confirm::Back) } else { self.leave = true }
                }
                if item(ui, true, t!("Выход"), "") {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(t!("Правка"), |ui| {
                let (u, r) = (self.s.undo_label().map(String::from), self.s.redo_label().map(String::from));
                if item(ui, u.is_some(), &tf!("Отменить: {}", u.as_deref().unwrap_or("—")), &keys.text(Cmd::Undo)) {
                    self.undo(false);
                }
                if item(ui, r.is_some(), &tf!("Повторить: {}", r.as_deref().unwrap_or("—")), &keys.text(Cmd::Redo)) {
                    self.undo(true);
                }
                ui.separator();
                if item(ui, any, t!("Массовая правка…"), &keys.text(Cmd::Bulk)) {
                    self.start_bulk();
                }
                ui.separator();
                if item(ui, true, t!("Настройки…"), "") {
                    self.options = true;
                }
                if item(ui, true, t!("Клавиши…"), "") {
                    self.keymap.open = true;
                }
            });
            ui.menu_button(t!("Запись"), |ui| {
                if item(ui, true, t!("Создать…"), &keys.text(Cmd::Create)) {
                    self.start_create();
                }
                if item(ui, any, t!("Дублировать"), &keys.text(Cmd::Duplicate)) {
                    self.duplicate();
                }
                if item(ui, any, t!("Пересчитать цены и характеристики"), "") {
                    self.recount();
                }
                if item(ui, true, t!("Обновить тон кожи"), "") {
                    self.retone();
                }
                if item(ui, any, t!("Перенести в активный плагин"), "") {
                    let k = self.selected();
                    self.take_over(k);
                }
                if item(ui, self.current.is_some(), t!("Изменить FormID (ObjectID)…"), "") {
                    self.start_renum();
                }
                ui.separator();
                if item(ui, any, t!("Создать лица выбранных NPC"), &keys.text(Cmd::Faces)) {
                    self.make_selected_faces();
                }
                if item(ui, true, t!("Лица NPC (FaceGen)…"), "") {
                    self.open_faces();
                }
                if item(ui, true, t!("Скрипты мода…"), "") {
                    self.open_manager(manager::Page::Build);
                }
                ui.separator();
                if item(ui, any, t!("Удалить из активного плагина…"), &keys.text(Cmd::Remove)) {
                    self.ask_remove();
                }
            });
            ui.menu_button(t!("Мир"), |ui| {
                if item(ui, true, t!("Открыть окно мира"), &keys.text(Cmd::ToWorld)) { self.go_world() }
                ui.separator();
                if item(ui, true, t!("Карта высот…"), "") { self.open_relief() }
                for p in wide::Page::ALL { if item(ui, true, &format!("{}…", p.title()), "") { self.open_wide(p) } }
                if item(ui, true, t!("Дальняя земля (LOD)…"), "") { self.open_lod() }
            });
            ui.menu_button(t!("Вид"), |ui| self.view_menu(ui));
            ui.menu_button(t!("Проверить"), |ui| {
                if item(ui, true, t!("Активный плагин"), &keys.text(Cmd::Validate)) {
                    self.validate();
                }
                ui.separator();
                for c in checks::Check::ALL {
                    if item(ui, c.fits(self), c.title(), "") {
                        self.start_check(c);
                    }
                }
            });
            if ui.button(t!("Справка")).clicked() {
                self.help = true;
            }
            ui.separator();
            let n = self.s.active_name().to_string();
            ui.label(RichText::new(if self.dirty() { format!("● {n}") } else { n }).color(ACCENT).strong())
                .on_hover_text(tf!("Активный плагин. Записей: {}\nМастера: {}", self.s.active.records.len(), self.s.active.header.masters.join(", ")));
            if let Some(l) = self.s.text_lang() {
                ui.weak(tf!("тексты: {l}")).on_hover_text(t!("Плагин хранит тексты в файлах строк. Правится этот язык, переводы на другие сохраняются."));
            }
            ui.add_enabled_ui(self.dirty(), |ui| {
                if ui.button(t!("Сохранить")).clicked() {
                    self.save(false);
                }
            });
        });
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(t) = self.work.label() {
                ui.spinner();
                ui.label(t);
                ui.separator();
            }
            ui.label(tf!("Найдено: {}", self.view.len()));
            ui.separator();
            ui.label(tf!("Выбрано: {}", self.sel.len()));
            ui.separator();
            if let Some((t, e, _)) = &self.msg {
                ui.add(egui::Label::new(RichText::new(t).color(if *e { ERR } else { OKC })).truncate()).on_hover_text(t);
            }
        });
    }

    fn tree(&mut self, ui: &mut Ui) {
        if self.counts.0 != self.s.revision {
            let mut m = HashMap::new();
            for r in self.s.rows.iter().filter(|r| r.alive) {
                *m.entry(r.sig).or_insert(0) += 1;
            }
            self.counts = (self.s.revision, m);
        }
        let mut pick = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(4.0);
            let line = |ui: &mut Ui, on: bool, t: RichText, n: usize| {
                let r = ui.add(egui::Button::selectable(on, t).right_text(RichText::new(n.to_string()).weak()).min_size([ui.available_width(), 20.0].into()));
                r.clicked()
            };
            let c = &self.counts.1;
            if line(ui, self.scope == Scope::All, RichText::new(t!("Все записи")).strong(), c.values().sum()) {
                pick = Some(Scope::All);
            }
            for (ci, cat) in CATS.iter().enumerate() {
                ui.add_space(4.0);
                let defs = || schema().records.iter().filter(move |r| r.category == *cat && !HIDDEN_TYPES.contains(&&r.sig));
                let n: usize = defs().map(|r| c.get(&r.sig).copied().unwrap_or(0)).sum();
                let id = ui.make_persistent_id(("cat", cat));
                egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, ci < 3)
                    .show_header(ui, |ui| {
                        if line(ui, self.scope == Scope::Cat(cat), RichText::new(fk_lang::tr(cat)).strong(), n) {
                            pick = Some(Scope::Cat(cat));
                        }
                    })
                    .body_unindented(|ui| {
                        for r in defs() {
                            let n = c.get(&r.sig).copied().unwrap_or(0);
                            let t = RichText::new(format!("      {}", r.label));
                            if line(ui, self.scope == Scope::Sig(r.sig), if n == 0 { t.weak() } else { t }, n) {
                                pick = Some(Scope::Sig(r.sig));
                            }
                        }
                    });
            }
            ui.add_space(6.0);
            let mut other: Vec<(Sig, usize)> = c.iter().filter(|(s, _)| !schema().supported(**s)).map(|(a, b)| (*a, *b)).collect();
            other.sort();
            if !other.is_empty() {
                if line(ui, self.scope == Scope::Cat(OTHER), RichText::new(t!("Прочее (просмотр)")).strong(), other.iter().map(|x| x.1).sum()) {
                    pick = Some(Scope::Cat(OTHER));
                }
                ui.collapsing(t!("По типам"), |ui| {
                    for (s, n) in other {
                        if line(ui, self.scope == Scope::Sig(s), RichText::new(sig_str(s)), n) {
                            pick = Some(Scope::Sig(s));
                        }
                    }
                });
            }
        });
        if let Some(p) = pick {
            self.scope = p;
            if self.sort.0 >= 4 {
                self.sort = (0, false);
            }
            self.scroll_to = Some(0);
        }
    }

    fn table(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).id(egui::Id::unique("search")).hint_text(t!("Поиск: слова, damage>=10, kw:sword, mod:имя, is:edited")).desired_width(ui.available_width() - 60.0));
            r.on_hover_text(t!("Слова ищутся в EditorID, имени и FormID.\ntype:WEAP или тип:оружие — тип записи\ndamage>=10, вес<5, race=nord — значение поля\nkw:silver — ключевое слово\nmod:Dawnguard — плагин\nis:edited, is:new, is:conflict\n-слово — исключить\n\"два слова\" — точная фраза"));
            if std::mem::take(&mut self.focus_search) {
                ui.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
            }
            if ui.button("✕").on_hover_text(t!("Очистить поиск")).clicked() {
                self.query.clear();
            }
        });
        let cols = self.cols();
        // Порядок столбцов: свойства типа сразу после имени. Номера: 0–4 общие, 5+ — свойства.
        let mut heads: Vec<(usize, &str, f32)> = vec![(0, "EditorID", 190.0), (1, t!("Имя"), 180.0)];
        heads.extend(cols.iter().enumerate().map(|(i, x)| (i + 5, fk_lang::tr(x.1), 66.0)));
        heads.extend([(2, "FormID", 74.0), (3, t!("Плагин"), 120.0)]);
        if !matches!(self.scope, Scope::Sig(_)) {
            heads.insert(2, (4, t!("Тип"), 48.0));
        }
        let mut sort = self.sort;
        let (mut click, mut ctx_act) = (None, None);
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let mut t = TableBuilder::new(ui).id_salt(("rows", format!("{:?}", self.scope))).striped(true).sense(egui::Sense::click_and_drag()).resizable(true).auto_shrink(false);
            for (_, _, w) in &heads {
                t = t.column(Column::initial(*w).at_least(30.0).clip(true));
            }
            if let Some(r) = self.scroll_to.take() {
                t = t.scroll_to_row(r, Some(egui::Align::Center));
            }
            t.header(22.0, |mut h| {
                for (i, n, _) in &heads {
                    h.col(|ui| {
                        let arrow = if sort.0 != *i { "" } else if sort.1 { " ▼" } else { " ▲" };
                        if ui.add(egui::Button::new(RichText::new(format!("{n}{arrow}")).strong()).frame(false)).clicked() {
                            sort = (*i, sort.0 == *i && !sort.1);
                        }
                    });
                }
            })
            .body(|b| {
                b.rows(20.0, self.view.len(), |mut row| {
                    let at = row.index();
                    let r = &self.s.rows[self.view[at] as usize];
                    let k = r.key;
                    row.set_selected(self.sel.contains(&k));
                    let color = |t: RichText| match (r.alive, r.active, r.versions > 1) {
                        (false, ..) => t.strikethrough().weak(),
                        (_, true, true) => t.color(ACCENT),
                        (_, true, false) => t.color(OKC),
                        _ => t,
                    };
                    let mut txt = |t: RichText| {
                        row.col(|ui| {
                            ui.add(egui::Label::new(t).selectable(false).truncate());
                        });
                    };
                    let cells = if cols.is_empty() { None } else { Some(self.cells.entry(k).or_insert_with(|| cells(&self.s, k, cols))) };
                    for (c, ..) in &heads {
                        txt(match c {
                            0 => color(RichText::new(&*r.edid)),
                            1 => RichText::new(&*r.name),
                            2 => RichText::new(self.s.form_id(k)).monospace().weak(),
                            3 => RichText::new(&self.s.plugin(r.plugin).name).weak(),
                            4 => RichText::new(sig_str(r.sig)).monospace().weak(),
                            c => RichText::new(cells.as_ref().map_or("", |x| x[c - 5].text())),
                        });
                    }
                    let resp = row.response();
                    // Запись можно утащить в окно мира; если она среди выбранных, едут все.
                    if fk_core::place::placed_as(r.sig).is_some() && r.alive {
                        let all: Vec<Key> = if self.sel.contains(&k) { self.view.iter().map(|&i| &self.s.rows[i as usize]).filter(|r| self.sel.contains(&r.key) && fk_core::place::placed_as(r.sig).is_some()).map(|r| r.key).collect() } else { vec![k] };
                        resp.dnd_set_drag_payload(all);
                    }
                    if resp.clicked() || resp.secondary_clicked() {
                        click = Some((at, k, resp.secondary_clicked()));
                    }
                    resp.context_menu(|ui| {
                        for (i, t) in [t!("Дублировать"), t!("Массовая правка…"), t!("Перенести в активный плагин"), t!("Удалить из активного плагина…"), t!("Копировать EditorID"), t!("Копировать FormID"), t!("Поставить в окне мира")].iter().enumerate() {
                            if ui.button(*t).clicked() {
                                ctx_act = Some((i, k));
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
        self.sort = sort;
        if let Some((at, k, right)) = click {
            let m = ui.input(|i| i.modifiers);
            if right {
                if !self.sel.contains(&k) {
                    self.sel = HashSet::from([k]);
                    self.open(k);
                }
            } else if m.shift {
                let (a, b) = (self.anchor.min(at), self.anchor.max(at));
                if !m.command {
                    self.sel.clear();
                }
                self.sel.extend(self.view[a..=b.min(self.view.len() - 1)].iter().map(|&i| self.s.rows[i as usize].key));
            } else if m.command {
                if !self.sel.remove(&k) {
                    self.sel.insert(k);
                }
                self.anchor = at;
            } else {
                self.sel = HashSet::from([k]);
                self.anchor = at;
                self.open(k);
            }
            ui.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
        }
        match ctx_act {
            Some((0, _)) => self.duplicate(),
            Some((1, _)) => self.start_bulk(),
            Some((2, _)) => {
                let k = self.selected();
                self.take_over(k);
            }
            Some((3, _)) => self.ask_remove(),
            Some((4, k)) => ui.ctx().copy_text(self.s.row(k).map(|r| r.edid.to_string()).unwrap_or_default()),
            Some((5, k)) => ui.ctx().copy_text(self.s.form_id(k)),
            Some(_) => {
                let k: Vec<Key> = self.selected().into_iter().filter(|k| self.s.sig_of(*k).and_then(fk_core::place::placed_as).is_some()).collect();
                self.place_new(&k, None);
            }
            None => {}
        }
    }

    /// Разобранная запись из победившего плагина; хранится до следующей правки.
    fn decoded(&mut self, k: Key) -> Option<Cached> {
        if self.decs.0 != self.s.revision {
            self.decs = (self.s.revision, HashMap::new());
        }
        if !self.decs.1.contains_key(&k) {
            let p = *self.s.versions(k).last()?;
            let sig = self.s.sig_of(k)?;
            let r = match self.s.decode(k, p) {
                Ok((d, h, dec)) => (k, self.s.revision, p, h, Arc::new(Ok(dec)), d),
                Err(e) => (k, self.s.revision, p, RecHeader { sig, flags: 0, form_id: 0, vcs: 0, version: 0, unk: 0 }, Arc::new(Err(format!("{e:#}"))), schema().get_or_common(sig)),
            };
            self.decs.1.insert(k, r);
        }
        self.decs.1.get(&k).cloned()
    }

    fn record(&mut self, ui: &mut Ui) {
        let Some((k, _, p, h, dec, def)) = self.current.and_then(|k| self.decoded(k)) else {
            ui.centered_and_justified(|ui| ui.weak(t!("Выберите запись в таблице\n\nCtrl+N — создать · Ctrl+F — поиск · F1 — справка")));
            return;
        };
        let editable = schema().editable(h.sig);
        let mine = p == self.s.active.idx;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.back.is_empty(), egui::Button::new("◀").small()).on_hover_text(t!("Назад (Alt+←)")).clicked() {
                self.nav(true);
            }
            if ui.add_enabled(!self.fwd.is_empty(), egui::Button::new("▶").small()).on_hover_text(t!("Вперёд (Alt+→)")).clicked() {
                self.nav(false);
            }
            let r = self.s.row(k);
            let t = r.map(|r| if r.edid.is_empty() { r.name.to_string() } else { r.edid.to_string() }).filter(|t| !t.is_empty()).unwrap_or_else(|| self.s.describe_nested(k));
            ui.add(egui::Label::new(RichText::new(t).heading()).truncate());
        });
        ui.horizontal_wrapped(|ui| {
            ui.weak(if editable { def.label.to_string() } else { sig_str(h.sig) });
            let own = key_plugin(k) == self.s.active.idx;
            if own && ui.button(RichText::new(self.s.form_id(k)).monospace()).on_hover_text(t!("Изменить ObjectID")).clicked() {
                self.start_renum();
            } else if !own {
                ui.monospace(self.s.form_id(k));
            }
            if !editable {
                ui.colored_label(ACCENT, t!("тип доступен только для просмотра"));
            } else if mine && key_plugin(k) == p {
                ui.colored_label(OKC, tf!("новая запись {}", self.s.plugin(p).name));
            } else if mine {
                ui.colored_label(ACCENT, tf!("изменена в {}, оригинал — {}", self.s.plugin(p).name, self.s.plugin(key_plugin(k)).name));
            } else {
                ui.weak(tf!("из {} · правка создаст копию в {}", self.s.plugin(p).name, self.s.active_name()));
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Fields, t!("Поля"));
            ui.selectable_value(&mut self.tab, Tab::Compare, tf!("Сравнение ({})", self.s.versions(k).len()));
            ui.selectable_value(&mut self.tab, Tab::Refs, t!("Где используется"));
            if matches!(&h.sig, b"DIAL" | b"CELL" | b"WRLD") {
                ui.selectable_value(&mut self.tab, Tab::Nested, t!("Содержимое"));
            } else if self.tab == Tab::Nested {
                self.tab = Tab::Fields;
            }
        });
        if let Some((p, _)) = self.s.parent(k) {
            let mut go = false;
            ui.horizontal(|ui| {
                ui.weak(t!("внутри:"));
                go = ui.link(self.s.describe(p)).clicked();
            });
            if go {
                self.goto(p);
                self.tab = Tab::Nested;
                return;
            }
        }
        ui.separator();
        match self.tab {
            Tab::Fields => match &*dec {
                Err(e) => {
                    ui.colored_label(ERR, e);
                }
                Ok(d) => {
                    let mut part = None;
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.field_filter).hint_text(t!("Найти поле")).desired_width(200.0));
                        ui.checkbox(&mut self.show_empty, t!("пустые поля")).on_hover_text(t!("Показать поля, которых в записи нет, и добавить их кнопкой +"));
                        if editable {
                            part = crate::form::missing(ui, d);
                        }
                    });
                    if let Some(hf) = schema().flags_of(h.sig, self.s.placed(k).and_then(|p| self.s.sig_of(p.base?))).filter(|_| editable) {
                        let on: Vec<&str> = hf.items.iter().filter(|(b, _)| h.flags >> b & 1 != 0).map(|x| x.1.as_str()).collect();
                        let t = tf!("Флаги записи: {}", if on.is_empty() { t!("нет").into() } else { on.join(", ") });
                        ui.collapsing(t, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (b, n) in &hf.items {
                                    let mut x = h.flags >> b & 1 != 0;
                                    if ui.checkbox(&mut x, n).changed() {
                                        let r = self.s.set_record_flag(k, 1 << b, x);
                                        self.done(r, |_| None);
                                    }
                                }
                            });
                        });
                    }
                    let mut acts: Vec<Act> = part.into_iter().collect();
                    egui::ScrollArea::vertical().id_salt(k).auto_shrink(false).show(ui, |ui| {
                        let names = self.extras(ui, k, h.sig);
                        ui.add_enabled_ui(editable, |ui| {
                            let mut f = Form { s: &self.s, plugin: p, show_empty: self.show_empty && editable, filter: &self.field_filter, acts: vec![], fixed: false, names };
                            f.show(ui, d);
                            acts.extend(f.acts);
                            ui.add_space(30.0);
                        });
                    });
                    self.apply_acts(k, acts);
                }
            },
            Tab::Compare => self.compare(ui, k),
            Tab::Refs => self.refs_ui(ui, k),
            Tab::Nested => self.nested_ui(ui, k, h.sig),
        }
    }

    /// Выполнить то, о чём попросила форма записи.
    fn apply_acts(&mut self, k: Key, acts: Vec<Act>) {
        for a in acts {
            match a {
                Act::Op(o) => {
                    let phase = match &o[..] {
                        [EOp::Remove(p)] => p.strip_prefix("Phases[").and_then(|p| p.strip_suffix(']')).and_then(|p| p.parse::<usize>().ok()),
                        _ => None,
                    };
                    let r = match phase {
                        Some(i) if self.s.sig_of(k) == Some(*b"SCEN") => self.s.remove_phase(k, i),
                        _ => self.s.edit(k, &o),
                    };
                    self.done(r, |_| None);
                }
                Act::Go(k) => {
                    if self.mode == Mode::Table { self.goto(k) } else { self.open(k) }
                }
                Act::Script(p) => match &self.lib {
                    Some(l) => self.script = Some(ScriptDlg::script(k, p, l)),
                    _ => self.say(t!("Список скриптов ещё читается, повторите через пару секунд"), false),
                },
                Act::Prop(p, name, have) => match &self.lib {
                    Some(l) => self.script = Some(ScriptDlg::prop(k, p, name, have, l)),
                    _ => self.say(t!("Список скриптов ещё читается, повторите через пару секунд"), false),
                },
                Act::Source(n) => self.open_script(&n, None),
                Act::Fill => self.fill_scripts(k),
                Act::Listen(p) => self.listen(&p),
                Act::Hear(k) => match self.heard(k).first() {
                    Some(p) => self.listen(&p.clone()),
                    None => self.say(t!("У этой записи нет звукового файла"), false),
                },
                Act::Pick { path, sigs, add } => {
                    let t = match add {
                        Some((l, i, tail)) => Target::List(k, l, i, tail),
                        None => Target::Field(k, path),
                    };
                    if refs::wants_ref(sigs) { self.pick_ref(t, None) } else { self.picker = Some(Picker::new(t, sigs)) }
                }
            }
        }
    }

    /// То, чего нет в самих полях: переход в окно квеста, шаблон пакета, код фрагментов.
    fn extras(&mut self, ui: &mut Ui, k: Key, sig: Sig) -> Vec<String> {
        use fk_core::fragments::Slot;
        let mut names = vec![];
        self.ref_card(ui, k);
        if sig == *b"PERK" {
            self.perk_choices(ui, k);
        }
        if matches!(&sig, b"LVLI" | b"LVLN" | b"LVSP" | b"CONT" | b"OTFT" | b"NPC_") {
            self.loot_card(ui, k);
        }
        if sig == *b"ECZN" {
            self.haul_card(ui, k);
        }
        if matches!(&sig, b"SPEL" | b"SCRL" | b"ENCH" | b"ALCH" | b"INGR" | b"NPC_") {
            self.auto_card(ui, k, true);
        }
        if !matches!(&sig, b"QUST" | b"DIAL" | b"INFO" | b"DLBR" | b"SCEN" | b"PACK") {
            return names;
        }
        ui.horizontal_wrapped(|ui| {
            if (self.mode != Mode::Quest || self.qw.key != self.s.quest_of(k)) && self.s.quest_of(k).is_some() && ui.button(t!("Открыть в окне квеста")).clicked() {
                self.open_quest(k);
            }
            if sig == *b"INFO" && self.mode != Mode::Voice && ui.button(t!("Озвучка")).on_hover_text(t!("Голоса и файлы этой реплики: прослушать, записать, создать губы")).clicked() {
                self.open_voice(Some(k));
            }
            if sig == *b"PACK" {
                let t = self.s.form_of(k, "Counter.PackageTemplate");
                ui.label(tf!("Шаблон: {}", t.and_then(|t| self.s.row(t)).map_or(t!("не задан").into(), |r| r.edid.to_string())));
                if ui.button(t!("Выбрать шаблон…")).on_hover_text(t!("Входные данные пакета заменятся данными шаблона")).clicked() {
                    self.picker = Some(Picker::new(Target::Template(k), &[*b"PACK"]));
                }
                if let Some(t) = t {
                    let inputs = self.s.template_inputs(t);
                    if let Some((_, _, _, _, dec, _)) = self.decoded(k) {
                        if let Ok(d) = &*dec {
                            let ix = tree::find(&d.nodes, "PackageData.Indexes").map(|n| n.children.iter().filter_map(|c| if let Some(tree::Val::Int(i)) = c.val() { Some(*i as u8) } else { None }).collect::<Vec<_>>()).unwrap_or_default();
                            names = ix.iter().map(|i| inputs.iter().find(|x| x.0 == *i).map_or(String::new(), |x| x.1.clone())).collect();
                        }
                    }
                }
            }
        });
        if sig == *b"PACK" {
            self.proc_tree(ui, k);
        }
        let slots: &[(Slot, &str)] = match &sig {
            b"INFO" => &[(Slot::Begin, t!("При начале реплики")), (Slot::End, t!("При завершении реплики"))],
            b"PACK" => &[(Slot::Begin, t!("При начале пакета")), (Slot::End, t!("При завершении пакета")), (Slot::Change, t!("При смене пакета"))],
            _ => &[],
        };
        if !slots.is_empty() {
            egui::CollapsingHeader::new(t!("Код Papyrus")).default_open(true).show(ui, |ui| {
                for (s, t) in slots {
                    self.fragment_box(ui, k, *s, t);
                }
                for e in self.s.fragments(k).unwrap_or_default().into_iter().filter(|e| matches!(e.slot, Slot::Lost(_))) {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(ERR, tf!("Фрагмент {} записан без флага: игра его не выполнит.", e.func));
                        for (s, t) in [(Slot::Begin, t!("Включить при начале")), (Slot::End, t!("Включить при завершении"))] {
                            if ui.button(t).clicked() {
                                let r = self.s.wake_fragment(k, e.slot, s);
                                self.done(r, |_| None);
                            }
                        }
                    });
                }
            });
        }
        names
    }

    fn compare(&mut self, ui: &mut Ui, k: Key) {
        let vers = self.s.versions(k);
        if self.cmp_cache.as_ref().is_none_or(|c| (c.0, c.1, c.3) != (k, self.s.revision, self.cmp_diff)) {
            let mut rows: Vec<(String, Vec<Option<String>>)> = vec![];
            let mut at: HashMap<String, usize> = HashMap::new();
            for (vi, &p) in vers.iter().enumerate() {
                let Ok((_, _, d)) = self.s.decode(k, p) else { continue };
                tree::leaves(&d.nodes, &mut |path, n| {
                    let t = match &n.kind {
                        tree::Kind::Leaf(ty, v) => self.s.fmt_val(p, ty, v),
                        tree::Kind::Opaque(_) => n.label.to_string(),
                        _ => return,
                    };
                    let i = *at.entry(path.to_string()).or_insert_with(|| {
                        rows.push((path.to_string(), vec![None; vers.len()]));
                        rows.len() - 1
                    });
                    rows[i].1[vi] = Some(t);
                });
            }
            if self.cmp_diff && vers.len() > 1 {
                rows.retain(|r| r.1.windows(2).any(|w| w[0] != w[1]));
            }
            self.cmp_cache = Some((k, self.s.revision, rows, self.cmp_diff));
        }
        ui.checkbox(&mut self.cmp_diff, t!("только различия"));
        let rows = &self.cmp_cache.as_ref().unwrap().2;
        if rows.is_empty() {
            ui.weak(t!("Различий нет."));
            return;
        }
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let mut t = TableBuilder::new(ui).id_salt(("cmp", k)).striped(true).resizable(true).auto_shrink(false).column(Column::initial(190.0).clip(true));
            for _ in &vers {
                t = t.column(Column::initial(180.0).clip(true));
            }
            t.header(22.0, |mut h| {
                h.col(|ui| {
                    ui.strong(t!("Поле"));
                });
                for &p in &vers {
                    h.col(|ui| {
                        ui.label(RichText::new(&self.s.plugin(p).name).strong().color(if p == self.s.active.idx { ACCENT } else { ui.visuals().text_color() }));
                    });
                }
            })
            .body(|b| {
                b.rows(20.0, rows.len(), |mut r| {
                    let (path, v) = &rows[r.index()];
                    r.col(|ui| {
                        ui.add(egui::Label::new(path).truncate());
                    });
                    for (i, x) in v.iter().enumerate() {
                        r.col(|ui| {
                            let t = RichText::new(x.as_deref().unwrap_or(t!("нет"))).color(if i > 0 && v[i] != v[i - 1] { ACCENT } else { ui.visuals().text_color() });
                            ui.add(egui::Label::new(t).truncate());
                        });
                    }
                });
            });
        });
    }

    fn refs_ui(&mut self, ui: &mut Ui, k: Key) {
        let RefState::Ready(refs) = &self.refs else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Индекс ссылок ещё строится…"));
            });
            return;
        };
        if self.ref_cache.as_ref().is_none_or(|c| (c.0, c.1) != (k, self.s.revision)) {
            let mut v: Vec<Key> = refs.of(k).iter().map(|x| x.1).filter(|x| !self.s.active.records.contains_key(x)).collect();
            v.extend(self.s.active_refs(k));
            v.sort_unstable();
            v.dedup();
            self.ref_cache = Some((k, self.s.revision, v));
        }
        let v = &self.ref_cache.as_ref().unwrap().2;
        let shown: Vec<Key> = v.iter().copied().filter(|x| self.s.row(*x).is_some()).collect();
        ui.label(tf!("Ссылаются записей: {}. Размещено в мире и диалогах: {}.", shown.len(), v.len() - shown.len()));
        ui.weak(t!("У типов из раздела «Прочее» учитываются только скрипты, условия и ключевые слова."));
        let mut go = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, shown.len(), |ui, r| {
            for &x in &shown[r] {
                if ui.link(self.s.describe(x)).clicked() {
                    go = Some(x);
                }
            }
        });
        if let Some(g) = go {
            self.goto(g);
        }
    }

    fn nested_ui(&mut self, ui: &mut Ui, k: Key, sig: Sig) {
        let mut act = None;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.nested_q).hint_text(t!("Фильтр")).desired_width(220.0));
            if sig == *b"DIAL" && ui.button(t!("+ Реплика")).clicked() {
                act = Some(None);
            }
        });
        let stale = self.nested.as_ref().is_none_or(|n| (n.0, n.1, &n.2) != (k, self.s.revision, &self.nested_q));
        if stale {
            let q = self.nested_q.to_lowercase();
            let all = self.s.children(k);
            let v: Vec<(Key, String)> = all.par_iter().map(|&c| (c, self.s.describe_nested(c))).filter(|x| q.is_empty() || x.1.to_lowercase().contains(&q)).collect();
            self.nested = Some((k, self.s.revision, self.nested_q.clone(), v));
        }
        let v = &self.nested.as_ref().unwrap().3;
        ui.weak(tf!("Записей: {}", v.len()));
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, v.len(), |ui, r| {
            for (c, t) in &v[r] {
                let mine = self.s.active.records.contains_key(c);
                let t = RichText::new(t).color(if !mine { ui.visuals().text_color() } else if key_plugin(*c) == self.s.active.idx { OKC } else { ACCENT });
                if ui.add(egui::Label::new(t).truncate().sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    act = Some(Some(*c));
                }
            }
        });
        match act {
            Some(None) => {
                let r = self.s.create_info(k);
                if let Some(i) = self.done(r, |_| Some(t!("Реплика создана").into())) {
                    self.open(i);
                    self.tab = Tab::Fields;
                }
            }
            Some(Some(c)) => {
                self.open(c);
                self.tab = if self.s.sig_of(c) == Some(*b"CELL") { Tab::Nested } else { Tab::Fields };
            }
            None => {}
        }
    }

    fn issues_ui(&mut self, ui: &mut Ui) {
        let mut again = false;
        let Some(v) = self.issues.take() else {
            if ui.button(t!("Проверить плагин")).clicked() {
                self.validate();
            }
            return;
        };
        let mut go = None;
        ui.horizontal(|ui| {
            let n = |s| v.iter().filter(|i| i.sev == s).count();
            ui.strong(tf!("Проверка: ошибок {}, предупреждений {}, сведений {}", n(Severity::Error), n(Severity::Warn), n(Severity::Info)));
            again = ui.small_button(t!("Проверить снова")).clicked();
        });
        if v.is_empty() {
            ui.colored_label(OKC, t!("Замечаний нет."));
        }
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, v.len(), |ui, r| {
            for i in &v[r] {
                ui.horizontal(|ui| {
                    let (c, t) = match i.sev {
                        Severity::Error => (ERR, t!("Ошибка")),
                        Severity::Warn => (ACCENT, t!("Внимание")),
                        Severity::Info => (egui::Color32::GRAY, t!("Сведения")),
                    };
                    ui.colored_label(c, t);
                    if let Some(k) = i.key {
                        if ui.link(self.s.describe(k)).clicked() {
                            go = Some(k);
                        }
                    }
                    ui.label(&i.text);
                });
            }
        });
        self.issues = Some(v);
        if again {
            self.validate();
        }
        if let Some(k) = go {
            self.goto(k);
        }
    }

    fn ask_ui(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.ask.take() else { return };
        let title = match a.kind {
            AskKind::Quest => t!("Новый квест"),
            AskKind::Branch(_) => t!("Новая ветка диалога"),
            AskKind::Topic(..) => t!("Новая тема"),
            AskKind::Scene(_) => t!("Новая сцена"),
            AskKind::Package(_) => t!("Новый пакет ИИ"),
            AskKind::Story(..) => t!("Новый узел"),
            AskKind::Cell(None) => t!("Новая внутренняя ячейка"),
            AskKind::Cell(_) => t!("Копия ячейки"),
            AskKind::World => t!("Новый мир"),
            AskKind::Region => t!("Новый регион"),
            AskKind::Script => t!("Новый скрипт"),
        };
        let script = matches!(a.kind, AskKind::Script);
        let (mut open, mut go) = (true, false);
        egui::Window::new(title).id(egui::Id::unique("ask")).open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            egui::Grid::new("ask").num_columns(2).show(ui, |ui| {
                ui.label(if script { t!("Имя:") } else { "EditorID:" });
                let r = named(ui.add(egui::TextEdit::singleline(&mut a.text).desired_width(300.0)), if script { t!("Имя") } else { "EditorID" });
                go = r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                if std::mem::take(&mut a.focus) {
                    r.request_focus();
                }
                ui.end_row();
                if script {
                    ui.label(t!("Наследует:"));
                    named(ui.add(egui::TextEdit::singleline(&mut a.ext).desired_width(300.0)), t!("Наследует"));
                    ui.end_row();
                }
            });
            if let Some(e) = &a.err {
                ui.colored_label(ERR, e);
            }
            go |= ui.button(t!("Создать")).clicked();
        });
        if !open || ctx.input(|i| i.key_pressed(K::Escape)) {
            return;
        }
        if !go {
            self.ask = Some(a);
            return;
        }
        let name = a.text.trim().to_string();
        // Что открыть после создания.
        let r: anyhow::Result<Option<Key>> = match a.kind {
            AskKind::Quest => self.s.create(*b"QUST", &name).map(|k| {
                self.qw = quest::QuestWin { key: Some(k), ..Default::default() };
                Some(k)
            }),
            AskKind::Branch(q) => self.s.new_branch(q, &name).map(|(_, t)| {
                self.qw.graph.focus = Some(t);
                Some(t)
            }),
            AskKind::Topic(q, b) => self.s.new_topic(q, &name, b).map(|t| {
                self.qw.graph.focus = Some(t);
                Some(t)
            }),
            AskKind::Scene(q) => self.s.new_scene(q, &name).map(|k| {
                self.qw.scene = Some(k);
                Some(k)
            }),
            AskKind::Package(q) => self.s.new_package(q, &name).map(Some),
            AskKind::Story(s, p) => self.s.new_story_node(s, &name, p).map(Some),
            AskKind::Cell(from) => match from { None => self.s.create_cell(&name), Some(c) => self.s.copy_cell(c, &name) }.map(|k| {
                self.open_cell(k, None);
                Some(k)
            }),
            AskKind::Region => self.new_region(&name),
            AskKind::World => self.s.create_world(&name).map(|k| {
                self.cells_view.world = Some(k);
                self.world.open(fk_core::stage::Area::Outside(k, (0, 0)), None);
                Some(k)
            }),
            AskKind::Script => self.new_script(&name, &a.ext).map(|_| None),
        };
        self.last_edit = Instant::now();
        match r {
            Ok(k) => {
                if let Some(k) = k {
                    self.open(k);
                }
            }
            Err(e) => {
                a.err = Some(format!("{e:#}"));
                self.ask = Some(a);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut b) = self.bulk.take() {
            let act = b.ui(ctx, &self.s);
            let show = |mut b: BulkDlg| {
                move |e: &mut Editor, r: anyhow::Result<BulkReport>| match r {
                    Ok(r) => {
                        e.last_edit = Instant::now() - Duration::from_secs(1);
                        e.say(tf!("Изменено: {}, без изменений: {}. Отмена — Ctrl+Z", r.changed, r.skipped), false);
                    }
                    Err(x) => {
                        b.err = Some(format!("{x:#}"));
                        e.bulk = Some(b);
                    }
                }
            };
            let n = b.keys.len();
            match act {
                None => self.bulk = Some(b),
                Some(BulkAct::Close) => {}
                Some(BulkAct::Pick(s)) => {
                    self.picker = Some(Picker::new(Target::Bulk, &s));
                    self.bulk = Some(b);
                }
                Some(BulkAct::Apply(p, o)) => {
                    let k = b.keys.clone();
                    self.run(t!("Массовая правка"), n, move |s| s.bulk(&k, &p, &o), show(b));
                }
                Some(BulkAct::List(l, f, add)) => {
                    let k = b.keys.clone();
                    self.run(t!("Массовая правка"), n, move |s| s.bulk_list(&k, &l, f, add), show(b));
                }
            }
        }
        if let Some(mut p) = self.picker.take() {
            match p.ui(ctx, &self.s) {
                None => self.picker = Some(p),
                Some(None) => {}
                Some(Some(f)) => self.picked(p.target, f),
            }
        }
        if self.picker.as_ref().is_some_and(|p| p.world) {
            let t = self.picker.take().unwrap().target;
            self.pick_ref(t, None);
        }
        self.ref_picker_ui(ctx);
        self.palette_ui(ctx);
        self.ask_ui(ctx);
        if let Some(t) = self.work.heavy_label() {
            egui::Modal::new(egui::Id::unique("heavy")).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("{t}…"));
                });
            });
        }
        if let Some((k, mut t, mut err)) = self.renum.take() {
            let (mut open, mut ok) = (true, false);
            egui::Window::new(t!("Изменить ObjectID")).open(&mut open).collapsible(false).resizable(false).default_width(420.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                ui.label(self.s.describe(k));
                ui.horizontal(|ui| {
                    ui.label(t!("Новый номер (hex):"));
                    let r = named(ui.add(egui::TextEdit::singleline(&mut t).desired_width(90.0).char_limit(8)), t!("Новый номер"));
                    ok = r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                    if !ok && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                });
                ui.add(egui::Label::new(RichText::new(tf!("Ссылки внутри плагина обновятся сами. {}", id_warn())).weak()).wrap());
                if let Some(e) = &err {
                    ui.colored_label(ERR, e);
                }
                ok |= ui.button(t!("Изменить")).clicked();
            });
            if ctx.input(|i| i.key_pressed(K::Escape)) {
                open = false;
            }
            if ok {
                let r = u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).map_err(|_| anyhow::anyhow!(tf!("«{t}» — не шестнадцатеричное число"))).and_then(|id| self.s.renumber(&[(k, id)]).map(|_| id));
                match r {
                    Ok(id) => {
                        self.last_edit = Instant::now() - Duration::from_secs(1);
                        self.say(t!("FormID изменён, ссылки обновлены"), false);
                        self.current = None;
                        self.goto(key(self.s.active.idx, id));
                    }
                    Err(e) => {
                        err = Some(format!("{e:#}"));
                        self.renum = Some((k, t, err));
                    }
                }
            } else if open {
                self.renum = Some((k, t, err));
            }
        }
        if let Some(mut d) = self.script.take() {
            let k = d.key;
            match d.ui(ctx) {
                None => self.script = Some(d),
                Some(ScriptAct::Close) => {}
                Some(ScriptAct::Script(n)) => {
                    let ops: Vec<EOp> = d.paths.iter().map(|p| EOp::AddScript(p.clone(), n.clone())).collect();
                    let r = self.s.edit(k, &ops);
                    self.done(r, |_| Some(t!("Скрипт добавлен").into()));
                }
                Some(ScriptAct::Prop(n, t)) => {
                    let ops: Vec<EOp> = d.paths.iter().map(|p| EOp::AddProp(p.clone(), n.clone(), t)).collect();
                    let r = self.s.edit(k, &ops);
                    self.done(r, |_| Some(t!("Свойство добавлено").into()));
                }
            }
        }
        if let Some(mut c) = self.create.take() {
            let mut open = true;
            let mut go = false;
            egui::Window::new(t!("Новая запись")).open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                egui::Grid::new("cr").num_columns(2).show(ui, |ui| {
                    ui.label(t!("Тип:"));
                    let r = egui::ComboBox::from_id_salt("ct").width(260.0).height(400.0).selected_text(schema().get(c.sig).map_or("", |d| d.label)).show_ui(ui, |ui| {
                        for d in schema().records.iter().filter(|d| no_create(d.sig).is_none()) {
                            ui.selectable_value(&mut c.sig, d.sig, format!("{} · {}", d.label, sig_str(d.sig)));
                        }
                    });
                    named(r.response, t!("Тип"));
                    ui.end_row();
                    ui.label("EditorID:");
                    let r = ui.add(egui::TextEdit::singleline(&mut c.edid).desired_width(260.0).hint_text(t!("например, MyModSteelSword")));
                    if std::mem::take(&mut c.focus) {
                        r.request_focus();
                    }
                    go = r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                    ui.end_row();
                });
                if c.sig == *b"GMST" {
                    ui.weak(t!("Первая буква задаёт тип: f — дробное, i — целое, s — текст, b — да/нет"));
                }
                if c.sig == *b"RACE" {
                    ui.horizontal(|ui| {
                        ui.label(t!("Основа:"));
                        let r = egui::ComboBox::from_id_salt("basis").width(240.0).height(400.0).selected_text(c.basis.and_then(|k| self.s.row(k)).map_or(t!("пустая раса").into(), |r| r.edid.to_string())).show_ui(ui, |ui| {
                            let mut all: Vec<(Key, String)> = self.s.rows.iter().filter(|r| r.alive && r.sig == *b"RACE").map(|r| (r.key, r.edid.to_string())).collect();
                            all.sort_by_key(|x| x.1.to_lowercase());
                            ui.selectable_value(&mut c.basis, None, t!("пустая раса"));
                            for (k, n) in all { ui.selectable_value(&mut c.basis, Some(k), n); }
                        });
                        named(r.response, t!("Основа расы"));
                    });
                    if c.basis.is_some() {
                        ui.weak(t!("Скелет, движения, фонемы и слоты — от основы, броня подходит та же. Имя, описание, способности и навыки — чистые."));
                        ui.checkbox(&mut c.heads, t!("Разрешить расе причёски, глаза и лица основы")).on_hover_text(t!("Раса добавляется в списки игры, по которым подбираются части головы"));
                    } else {
                        ui.weak(t!("Без скелета, движений и частей тела раса в игре не работает: их нужно задать самим."));
                    }
                }
                ui.weak(t!("Быстрее бывает продублировать похожую запись: Ctrl+D"));
                if let Some(e) = &c.err {
                    ui.colored_label(ERR, e);
                }
                go |= ui.button(t!("Создать")).clicked();
                if ui.input(|i| i.key_pressed(K::Escape)) {
                    c.edid.clear();
                    go = false;
                    c.focus = true;
                }
            });
            let esc = std::mem::take(&mut c.focus);
            if go {
                let made = match c.basis.filter(|_| c.sig == *b"RACE") {
                    Some(b) => self.s.create_race(c.edid.trim(), b, fk_core::race::RaceWith { heads: c.heads }).map(|(k, n)| (k, if n > 0 { tf!("Раса создана и добавлена в списки частей головы: {n}") } else { t!("Раса создана").into() })),
                    None => self.s.create(c.sig, c.edid.trim()).map(|k| (k, t!("Запись создана").to_string())),
                };
                match made {
                    Ok((k, t)) => {
                        self.say(t, false);
                        self.goto(k);
                    }
                    Err(e) => {
                        c.err = Some(format!("{e:#}"));
                        self.create = Some(c);
                    }
                }
            } else if open && !esc {
                self.create = Some(c);
            }
        }
        if let Some(mut m) = self.meta.take() {
            let (mut open, mut ok) = (true, false);
            egui::Window::new(t!("Свойства плагина")).open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                egui::Grid::new("mt").num_columns(2).show(ui, |ui| {
                    ui.label(t!("Автор:"));
                    named(ui.add(egui::TextEdit::singleline(&mut m.author).desired_width(360.0)), t!("Автор"));
                    ui.end_row();
                    ui.label(t!("Описание:"));
                    named(ui.add(egui::TextEdit::multiline(&mut m.desc).desired_width(360.0).desired_rows(4)), t!("Описание"));
                    ui.end_row();
                    ui.label(t!("Формат:"));
                    ui.checkbox(&mut m.light, t!("лёгкий плагин (ESL)"));
                    ui.end_row();
                    ui.label(t!("Мастера:"));
                    ui.add(egui::Label::new(self.s.active.header.masters.join(", ")).wrap());
                    ui.end_row();
                });
                if let Some(e) = &m.err {
                    ui.colored_label(ERR, e);
                }
                ok = ui.button(t!("Применить")).clicked();
            });
            if ok {
                match self.s.set_meta(&m.author, &m.desc, m.light) {
                    Ok(()) => self.say(t!("Свойства плагина изменены"), false),
                    Err(e) => {
                        m.err = Some(format!("{e:#}"));
                        self.meta = Some(m);
                    }
                }
            } else if open {
                self.meta = Some(m);
            }
        }
        if let Some(c) = self.confirm.take() {
            let n = self.s.active_name().to_string();
            let (title, text, yes, save) = match &c {
                Confirm::Overwrite => (t!("Файл изменён снаружи"), tf!("{n} изменила другая программа после открытия. Перезаписать её версию? Копия сохранится в папке backups."), t!("Перезаписать"), false),
                Confirm::Close => (t!("Есть несохранённые правки"), tf!("Сохранить изменения в {n}?"), t!("Выйти без сохранения"), true),
                Confirm::CloseDoc(n) => (t!("Скрипт не сохранён"), tf!("Закрыть {n}.psc и потерять правки?"), t!("Закрыть без сохранения"), false),
                Confirm::Back => (t!("Есть несохранённые правки"), tf!("Сохранить изменения в {n}?"), t!("Не сохранять"), true),
                Confirm::Remove(k) => {
                    // Вместе с темой уходят её реплики, с ячейкой — объекты.
                    let all = self.s.with_nested(k);
                    let own = all.iter().filter(|k| key_plugin(**k) == self.s.active.idx).count();
                    let used = k.iter().take(200).filter(|k| key_plugin(**k) == self.s.active.idx && self.s.active_refs(**k).iter().any(|r| !self.sel.contains(r))).count();
                    let mut t = tf!("Новых записей будет удалено: {own}. Изменённых вернётся к оригиналу: {}.", all.len() - own);
                    if used > 0 {
                        t += &tf!("\nНа удаляемые записи ({used}) ссылаются другие — эти ссылки станут битыми.");
                    }
                    (t!("Удалить из плагина?"), t, t!("Удалить"), false)
                }
            };
            let mut ans = None;
            egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.heading(title);
                ui.add_space(6.0);
                ui.label(text);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if save && ui.button(t!("Сохранить")).clicked() {
                        ans = Some(2);
                    }
                    if ui.button(yes).clicked() {
                        ans = Some(1);
                    }
                    if ui.button(t!("Отмена")).clicked() || ui.input(|i| i.key_pressed(K::Escape)) {
                        ans = Some(0);
                    }
                });
            });
            match (ans, c) {
                (None, c) => self.confirm = Some(c),
                (Some(0), _) => self.work.after = None,
                (Some(a), c) => {
                    if a == 2 {
                        // Выйдем, когда сохранение закончится удачно.
                        self.work.after = match c {
                            Confirm::Close => Some(work::After::Close),
                            Confirm::Back => Some(work::After::Back),
                            _ => None,
                        };
                        return self.save(false);
                    }
                    match c {
                        Confirm::Overwrite => self.save(true),
                        Confirm::CloseDoc(n) => self.close_doc(&n),
                        Confirm::Close => {
                            self.discard_recovery();
                            self.quit = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Confirm::Back => {
                            self.discard_recovery();
                            self.leave = true;
                        }
                        Confirm::Remove(k) => {
                            let r = self.s.remove(&k);
                            self.done(r, |n| Some(tf!("Убрано записей: {n}")));
                            self.sel.retain(|k| self.s.exists(*k));
                            if self.current.is_some_and(|k| !self.s.exists(k)) {
                                self.current = None;
                            }
                        }
                    }
                }
            }
        }
        self.options_window(ctx);
        self.keys_window(ctx);
        self.checks_window(ctx);
        self.relief_window(ctx);
        self.wide_window(ctx);
        self.copies_window(ctx);
        self.pack_window(ctx);
        self.texts_window(ctx);
        self.manager_window(ctx);
        self.faces_window(ctx);
        self.lod_window(ctx);
        if self.help {
            let own = self.keymap.changed(self.world.handling.keys);
            egui::Window::new(t!("Справка")).open(&mut self.help).collapsible(false).default_width(560.0).show(ctx, |ui| {
                for (h, t) in [
                    (t!("Как это работает"), t!("Исходные файлы не меняются: правка любой записи создаёт её копию в активном плагине. Нужные мастер-файлы добавляются сами. Перед каждым сохранением прежняя версия плагина копируется в папку backups.")),
                    (t!("Цвета"), t!("Зелёный — новая запись активного плагина, жёлтый — изменённая чужая.")),
                    (t!("Поиск"), t!("iron sword · damage>=10 вес<5 · kw:silver · mod:dawnguard · is:edited · -unique")),
                    (t!("Клавиши"), t!("Ctrl+S сохранить · Ctrl+Z / Ctrl+Y отмена и повтор · Ctrl+F поиск\nCtrl+N создать · Ctrl+D дублировать · Ctrl+F4 лица NPC · Ctrl+B массовая правка · Del удалить\nCtrl/Shift+щелчок, Ctrl+A — выделение · ↑ ↓ по таблице · Alt+← → история · F5 проверка\nCtrl+1…6 таблица, квест, скрипты, менеджер сюжетов, мир, озвучка · F7 собрать скрипт\nCtrl+H тексты и выгрузки\nВ коде: подсказки сами или по Ctrl+Space · ↑ ↓ выбрать, Tab или Enter вставить, Esc закрыть")),
                    (t!("Окно мира: камера"), if self.world.handling.modern() { t!("правая кнопка + мышь — смотреть вокруг · правая + WASD — лететь, Q и E вниз и вверх, Shift быстрее, Ctrl медленнее, колесо — скорость · Alt+левая — облёт выбранного или точки под курсором · средняя кнопка или пробел — сдвиг · колесо — к точке под курсором · F или Shift+F к выбранному · T сверху · C следующий вид · 0 без перспективы\nУправление как в CK: «Правка → Настройки»") } else { t!("Shift+мышь облёт · пробел или средняя кнопка — сдвиг · колесо или V+мышь — ближе · Shift+F к выбранному · T сверху · C следующий вид · 0 без перспективы") }),
                    (t!("Окно мира: правка"), if self.world.handling.keys == drive::Style::Modern { t!("щелчок выбрать, Ctrl+щелчок добавить, протянуть по пустому месту — рамка · тянуть выбранное — сдвиг, S+мышь — размер · W, E, R ручки сдвига, поворота, размера · Z, X, C держат ось Z, X, Y · G свои оси · Q сетка, Ctrl+Q угол, Shift+Q сетка от объекта · End на поверхность · стрелки, PgUp, PgDn — шаг · D снять выбор\nCtrl+C, X, V копировать, вырезать, вставить; Ctrl+Shift+V на прежнее место · Ctrl+M перенести · Ctrl+D дублировать · Del удалить") } else { t!("щелчок выбрать, Ctrl+щелчок добавить, протянуть по пустому месту — рамка · тянуть выбранное — сдвиг, правой кнопкой — поворот, S+мышь — размер · Z, X, C держат ось Z, X, Y · E, W, 2 ручки сдвига, поворота, размера · G свои оси · Q сетка, Ctrl+Q угол, Shift+Q сетка от объекта · F на поверхность · стрелки, PgUp, PgDn — шаг · D снять выбор\nCtrl+C, X, V копировать, вырезать, вставить; Ctrl+Shift+V на прежнее место · Ctrl+M перенести · Ctrl+D дублировать · Del удалить") }),
                    (t!("Навмеш (Ctrl+E)"), t!("ошибки обведены красным, список — Ctrl+F · V точки, G стороны, T треугольники · правая кнопка — новая точка или треугольник от стороны · A создать, Q слить, S повернуть сторону, X разрезать, F на пол или всё связанное, I остальное · P предпочтительный или переход, Shift+P спрыгивание, O вода · R удалить, D снять выбор · W вид, H спрятать, N только средняя ячейка · Ctrl+1 связать границы и двери, Ctrl+2 найти укрытия, Ctrl+F проверка\n«Построить»: навмеш ячейки по столкновениям, вырезать по предмету, упростить · «Проверить путь»: выберите треугольник и нажмите «Начало здесь», потом «Конец здесь»")),
                    (t!("Выпуск мода"), t!("Ctrl+F4 — лица выбранных NPC (FaceGen) · «Файл → Дальняя земля (LOD)» — плитки для дальнего вида · «Файл → Упаковать мод в архив» — нужные файлы, чего не хватает, запись BSA")),
                    (t!("Земля (H)"), t!("левая кнопка — выбранное действие, правая (в современном управлении Shift+левая) — текстура · [ и ] радиус · I взять текстуру под указателем · Esc во время мазка — отменить его")),
                    (t!("Окно мира: вид"), t!("Y небо · 8 трава · 1 прозрачно, скрыто · Alt+1 показать всё · M маркеры · L радиусы света · A свет ячейки · 7 каркас · F4 столкновения · Shift+W вода · B границы ячеек · P движение огня · F5 обновить")),
                    (t!("Числа"), t!("Тяните поле мышью или щёлкните и введите значение.")),
                ] {
                    ui.strong(h);
                    // Ниже перечислены обычные клавиши: свои действуют вместо них.
                    if h == t!("Клавиши") && !own.is_empty() { ui.colored_label(ACCENT, tf!("Вы сменили: {}", own.join(" · "))); }
                    ui.label(t);
                    ui.add_space(6.0);
                }
                ui.weak(tf!("Настройки, копии и автосохранения: {}", env::config_dir().display()));
                ui.weak(t!("Журнал программы — forgekit.log в той же папке."));
            });
        }
    }
}
