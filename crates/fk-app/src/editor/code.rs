//! Редактор скриптов Papyrus и код фрагментов.
use super::*;
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};
use fk_core::fragments::{self, Entry, Slot};
use fk_core::papyrus::{self, Env};
use fk_core::papyrus_ast::Diag;
use std::path::PathBuf;

pub struct Doc {
    pub name: String,
    pub path: PathBuf,
    pub text: String,
    saved: Option<String>,
    pub diags: Vec<Diag>,
    checked: String,
    changed: Instant,
    job: (String, LayoutJob),
    jump: Option<(u32, u32)>,
}
impl Doc {
    fn dirty(&self) -> bool {
        self.saved.as_ref() != Some(&self.text)
    }
    fn errors(&self) -> usize {
        self.diags.iter().filter(|d| !d.warn).count()
    }
}

/// Исходники и имена всех скриптов; собирается в фоне вместе со списком собранных.
pub struct Sources {
    env: Env,
    names: Vec<String>,
}
impl Sources {
    pub fn new(data: &std::path::Path, lib: &Arc<Library>) -> Sources {
        let env = Env::of_data(data, Some(lib.clone()));
        let mut names = env.names();
        names.extend(lib.names());
        names.sort_by_cached_key(|x| x.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Sources { env, names }
    }
}

/// Правка текста скрипта, сделанная вместе с правкой записи: отменяются они одновременно.
struct Linked {
    script: String,
    sig: Sig,
    func: String,
    added: bool,
    code: String,
    /// Текст без фрагмента и с ним сразу после правки.
    without: String,
    with: String,
}

#[derive(Default)]
pub struct Code {
    linked: HashMap<u64, Linked>,
    pub docs: Vec<Doc>,
    cur: usize,
    env: Option<Env>,
    names: Vec<String>,
    q: String,
    find: String,
    find_from: usize,
    /// Полный вывод компилятора CK.
    out: String,
    ext: Option<(String, Receiver<Result<(bool, Vec<Diag>, String), String>>)>,
    frags: Option<(Key, u64, Vec<Entry>, String, Option<String>)>,
    pub assist: super::assist::Assist,
}
impl Code {
    pub fn dirty(&self) -> bool {
        self.docs.iter().any(|d| d.dirty())
    }
    pub fn set_sources(&mut self, s: Sources) {
        self.env = Some(s.env);
        self.names = s.names;
        // Появились новые определения: открытые скрипты нужно проверить заново.
        self.docs.iter_mut().for_each(|d| d.checked = "\0".into());
    }
    /// Момент последней правки несохранённых скриптов.
    pub fn changed(&self) -> Option<Instant> {
        self.docs.iter().filter(|d| d.dirty()).map(|d| d.changed).max()
    }
    pub fn unsaved(&self) -> Vec<fk_core::recovery::Script> {
        self.docs.iter().filter(|d| d.dirty()).map(|d| fk_core::recovery::Script { name: d.name.clone(), path: d.path.clone(), text: d.text.clone() }).collect()
    }
    /// Открыть скрипт из файла восстановления. Сохранённым считается то, что лежит на диске.
    pub fn restore(&mut self, s: fk_core::recovery::Script) {
        let saved = std::fs::read(&s.path).ok().map(|b| unix(papyrus::decode_source(&b)));
        self.docs.push(Doc { name: s.name, path: s.path, saved, text: s.text, diags: vec![], checked: "\0".into(), changed: Instant::now(), job: Default::default(), jump: None });
    }
    /// Имя скрипта, открытого в редакторе.
    pub fn current(&self) -> Option<String> {
        self.docs.get(self.cur).map(|d| d.name.clone())
    }
    pub(super) fn at(&self, name: &str) -> Option<usize> {
        self.docs.iter().position(|d| d.name.eq_ignore_ascii_case(name))
    }
}
fn unix(s: String) -> String {
    if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s }
}

const KEYWORDS: &[&str] = &[
    "as", "auto", "autoreadonly", "conditional", "else", "elseif", "endevent", "endfunction", "endif", "endproperty", "endstate", "endwhile", "event", "extends", "false", "function", "global", "hidden", "if", "import", "length", "native", "new", "none", "parent", "property", "return", "scriptname", "self", "state", "true", "while",
];
const TYPES: &[&str] = &["bool", "float", "int", "string"];

/// Раскраска по байтам: комментарии, строки, числа, ключевые слова.
fn highlight(t: &str, size: f32) -> LayoutJob {
    let b = t.as_bytes();
    let mut job = LayoutJob { text: t.to_string(), ..Default::default() };
    job.wrap.max_width = f32::INFINITY;
    let (plain, com, st, num, kw, ty, call) = (
        // Простому тексту цвет даёт само поле: его можно сменить в настройках.
        Color32::PLACEHOLDER, Color32::from_rgb(120, 150, 110), Color32::from_rgb(214, 157, 133), Color32::from_rgb(181, 206, 168), Color32::from_rgb(110, 165, 225), Color32::from_rgb(90, 200, 180), Color32::from_rgb(220, 215, 165),
    );
    let font = FontId::monospace(size);
    let mut push = |a: usize, e: usize, c: Color32| {
        if a < e {
            match job.sections.last_mut() {
                Some(l) if l.format.color == c => l.byte_range.end = e.into(),
                _ => job.sections.push(egui::text::LayoutSection { leading_space: 0.0, wrap_indent: 0.0, byte_range: a.into()..e.into(), format: TextFormat::simple(font.clone(), c) }),
            }
        }
    };
    let find = |from: usize, pat: &str| t.get(from..).and_then(|s| s.find(pat)).map_or(b.len(), |n| from + n + pat.len());
    let mut i = 0;
    while i < b.len() {
        let s = i;
        match b[i] {
            b';' if b.get(i + 1) == Some(&b'/') => {
                i = find(i + 2, "/;");
                push(s, i, com);
            }
            b';' => {
                i = t[i..].find('\n').map_or(b.len(), |n| i + n);
                push(s, i, com);
            }
            b'{' => {
                i = find(i + 1, "}");
                push(s, i, com);
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                while !t.is_char_boundary(i) {
                    i += 1;
                }
                push(s, i, st);
            }
            c if c.is_ascii_digit() => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                push(s, i, num);
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let w = t[s..i].to_ascii_lowercase();
                let col = if KEYWORDS.contains(&w.as_str()) { kw } else if TYPES.contains(&w.as_str()) { ty } else if b.get(i) == Some(&b'(') { call } else { plain };
                push(s, i, col);
            }
            _ => {
                i += 1;
                while !t.is_char_boundary(i) {
                    i += 1;
                }
                push(s, i, plain);
            }
        }
    }
    job
}

/// Поле с раскраской. Возвращает вывод виджета, чтобы вызвавший дорисовал своё.
fn code_field(ui: &mut Ui, id: egui::Id, text: &mut String, cache: &mut (String, LayoutJob), rows: usize) -> egui::text_edit::TextEditOutput {
    let size = 13.0;
    let mut lay = |ui: &Ui, b: &dyn egui::TextBuffer, _: f32| {
        if cache.0 != b.as_str() || cache.1.text.is_empty() {
            *cache = (b.as_str().to_string(), highlight(b.as_str(), size));
        }
        ui.ctx().fonts_mut(|f| f.layout_job(cache.1.clone()))
    };
    // Пометка для Ctrl+Z: в этом поле отмена относится к тексту.
    ui.data_mut(|d| d.insert_temp(id, true));
    let (ink, paper) = ui.data(|d| d.get_temp(egui::Id::unique("sheet"))).unwrap_or((Color32::from_gray(215), ui.visuals().text_edit_bg_color()));
    let o = egui::TextEdit::multiline(text).id(id).code_editor().text_color(ink).background_color(paper).desired_width(f32::INFINITY).desired_rows(rows).layouter(&mut lay).show(ui);
    crate::named(o.response.response.clone(), t!("Код Papyrus"));
    o
}

/// Записать файл скрипта, если он изменился; прежний уходит в резервные копии.
pub(super) fn write_backed(p: &std::path::Path, b: &[u8]) -> anyhow::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    if std::fs::read(p).is_ok_and(|o| o != b) {
        let dir = env::config_dir().join("backups").join("Scripts");
        std::fs::create_dir_all(&dir)?;
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        std::fs::copy(p, dir.join(format!("{n}.{}.bak", env::utc_stamp(secs))))?;
    }
    fk_core::plugin::write_atomic(p, b)
}

impl Editor {
    pub fn data(&self) -> PathBuf {
        self.s.plugin(self.s.active.idx).path.parent().map(|p| p.to_path_buf()).unwrap_or_default()
    }
    fn env(&mut self) -> &mut Env {
        if self.code.env.is_none() {
            // Скрипт понадобился раньше, чем закончилось чтение в фоне.
            let lib = self.lib.clone().unwrap_or_else(|| Arc::new(Library::scan(&self.data())));
            self.code.set_sources(Sources::new(&self.data(), &lib));
            self.lib.get_or_insert(lib);
        }
        self.code.env.as_mut().unwrap()
    }
    /// Открыть исходник: уже открытый, с диска или из Scripts.zip.
    fn load_doc(&mut self, name: &str) -> Option<usize> {
        if let Some(i) = self.code.at(name) {
            return Some(i);
        }
        let text = unix(self.env().text(name)?);
        let on_disk = self.env().source(name).map(|p| p.to_path_buf());
        let path = on_disk.unwrap_or_else(|| self.new_path(name));
        self.code.docs.push(Doc { name: name.into(), path, saved: Some(text.clone()), text, diags: vec![], checked: "\0".into(), changed: Instant::now(), job: Default::default(), jump: None });
        Some(self.code.docs.len() - 1)
    }
    fn new_path(&self, name: &str) -> PathBuf {
        env::source_dirs(&self.data())[0].join(format!("{name}.psc"))
    }
    fn new_doc(&mut self, name: &str, text: String) -> usize {
        self.code.docs.push(Doc { name: name.into(), path: self.new_path(name), saved: None, text: unix(text), diags: vec![], checked: "\0".into(), changed: Instant::now(), job: Default::default(), jump: None });
        self.code.docs.len() - 1
    }
    /// Есть ли уже скрипт с таким именем: открытый, исходник или собранный.
    pub(super) fn has_script(&mut self, name: &str) -> bool {
        self.code.at(name).is_some() || self.env().source(name).is_some() || self.lib.as_ref().is_some_and(|l| l.cased(&name.to_lowercase()).is_some())
    }
    /// Записать на диск правки этих скриптов, не собирая их.
    pub(super) fn code_write(&mut self, names: &[String]) -> anyhow::Result<()> {
        for i in 0..self.code.docs.len() {
            if self.code.docs[i].dirty() && names.iter().any(|n| n.eq_ignore_ascii_case(&self.code.docs[i].name)) { self.save_doc(i, false)?; }
        }
        Ok(())
    }
    /// Исходники после переименования скрипта: он сам под новым именем и те, где он упомянут. На диск ничего не пишется.
    pub(super) fn rename_sources(&mut self, old: &str, new: &str, texts: &[String]) -> usize {
        let mut n = 0;
        if let Some(i) = self.load_doc(old) {
            let d = self.code.docs.remove(i);
            self.new_doc(new, fk_core::scripts::renamed_source(&d.text, old, new));
            n += 1;
        }
        for x in texts {
            let Some(i) = self.load_doc(x) else { continue };
            let d = &mut self.code.docs[i];
            let t = fk_core::scripts::renamed_source(&d.text, old, new);
            if t != d.text { (d.text, d.changed, n) = (t, Instant::now(), n + 1) }
        }
        if let Some(i) = self.code.at(new) { self.code.cur = i; self.go(Mode::Scripts) }
        n
    }
    /// Показать скрипт в редакторе, при желании — нужную строку.
    pub fn open_script(&mut self, name: &str, line: Option<u32>) {
        match self.load_doc(name) {
            Some(i) => {
                self.code.cur = i;
                self.code.docs[i].jump = line.map(|l| (l, 1));
                self.go(Mode::Scripts);
            }
            None => self.say(tf!("Исходник {name}.psc не найден. Искали в Source\\Scripts, Scripts\\Source и Scripts.zip"), true),
        }
    }
    pub(super) fn new_script(&mut self, name: &str, parent: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit()), t!("имя скрипта: латинские буквы, цифры и «_»"));
        anyhow::ensure!(self.code.at(name).is_none() && self.env().text(name).is_none(), tf!("скрипт {name} уже есть"));
        let ext = if parent.trim().is_empty() { String::new() } else { format!(" extends {}", parent.trim()) };
        self.code.cur = self.new_doc(name, format!("ScriptName {name}{ext}\n\n"));
        self.go(Mode::Scripts);
        Ok(())
    }

    /// Проверка текста после паузы в наборе.
    fn check_doc(&mut self, i: usize, ctx: &egui::Context) {
        let d = &self.code.docs[i];
        if d.checked == d.text {
            return;
        }
        if d.changed.elapsed() < Duration::from_millis(400) && d.checked != "\0" {
            ctx.request_repaint_after(Duration::from_millis(420));
            return;
        }
        self.compile_doc(i);
    }
    fn compile_doc(&mut self, i: usize) -> Option<fk_core::pexfile::Pex> {
        let open: Vec<(String, String)> = self.code.docs.iter().enumerate().filter(|(j, d)| *j != i && d.dirty()).map(|(_, d)| (d.name.clone(), d.text.clone())).collect();
        let env = self.env();
        for (n, t) in open {
            env.set_open(&n, &t);
        }
        let d = &self.code.docs[i];
        let r = papyrus::compile(&d.text, &format!("{}.psc", d.name), self.code.env.as_ref().unwrap());
        let d = &mut self.code.docs[i];
        d.diags = r.diags;
        d.checked = d.text.clone();
        r.pex
    }

    /// Записать исходник и, если ошибок нет, скомпилированный файл. `Ok(false)` — есть ошибки.
    pub(super) fn save_doc(&mut self, i: usize, compile: bool) -> anyhow::Result<bool> {
        let d = &self.code.docs[i];
        write_backed(&d.path, d.text.replace('\n', "\r\n").as_bytes())?;
        let d = &mut self.code.docs[i];
        d.saved = Some(d.text.clone());
        let (name, text) = (d.name.clone(), d.text.clone());
        self.env().set_open(&name, &text);
        if !compile {
            return Ok(true);
        }
        let Some(pex) = self.compile_doc(i) else { return Ok(false) };
        let b = fk_core::pexfile::write(&pex)?;
        anyhow::ensure!(fk_core::pexfile::read(&b)? == pex, t!("самопроверка .pex не прошла, файл не записан"));
        let p = env::subdir(&self.data(), "Scripts").join(format!("{}.pex", pex.object.name));
        write_backed(&p, &b)?;
        // Новые свойства должны появиться в списках.
        self.scan_lib();
        Ok(true)
    }
    /// Сохранить и собрать все изменённые скрипты; возвращает текст для строки состояния.
    pub(super) fn save_scripts(&mut self) -> Result<Option<String>, String> {
        let (mut ok, mut bad) = (0, vec![]);
        for i in 0..self.code.docs.len() {
            if self.code.docs[i].dirty() {
                match self.save_doc(i, true) {
                    Ok(true) => ok += 1,
                    Ok(false) => bad.push(tf!("{} (ошибок: {})", self.code.docs[i].name, self.code.docs[i].errors())),
                    Err(e) => return Err(format!("{}: {e:#}", self.code.docs[i].name)),
                }
            }
        }
        if !bad.is_empty() {
            return Err(tf!("Исходники записаны, но не собраны: {}", bad.join(", ")));
        }
        Ok((ok > 0).then(|| tf!("скриптов собрано: {ok}")))
    }

    fn run_ck(&mut self, i: usize, ctx: &egui::Context) {
        let data = self.data();
        let Some(exe) = papyrus::external(&data) else { return };
        if let Err(e) = self.save_doc(i, false) {
            return self.say(format!("{e:#}"), true);
        }
        let name = self.code.docs[i].name.clone();
        let (tx, rx) = channel();
        self.code.ext = Some((name.clone(), rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(papyrus::run_external(&exe, &name, &data).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
    }

    pub(super) fn scripts_ui(&mut self, ui: &mut Ui) {
        self.env();
        if let Some((n, rx)) = &self.code.ext {
            if let Ok(r) = rx.try_recv() {
                let n = n.clone();
                self.code.ext = None;
                match r {
                    Ok((ok, v, out)) => {
                        let ok = ok && v.is_empty();
                        if let Some(i) = self.code.at(&n) {
                            let d = &mut self.code.docs[i];
                            (d.diags, d.checked) = (v, d.text.clone());
                        }
                        self.code.out = if ok { String::new() } else { out };
                        self.say(if ok { tf!("Компилятор CK собрал {n}") } else { tf!("Компилятор CK не собрал {n}") }, !ok);
                    }
                    Err(e) => self.say(tf!("Компилятор CK не запустился: {e}"), true),
                }
            }
        }
        let (mut open, mut again, mut many) = (None, false, false);
        egui::Panel::left("scripts").resizable(true).default_size(230.0).max_size(side(ui.available_width(), 260.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.code.q).hint_text(t!("Найти скрипт")).desired_width(ui.available_width() - 90.0));
                if ui.button(t!("+ Скрипт")).clicked() {
                    self.ask = Some(Ask::new(AskKind::Script, String::new()));
                }
            });
            let q = self.code.q.to_lowercase();
            let v: Vec<&String> = self.code.names.iter().filter(|n| n.to_lowercase().contains(&q)).collect();
            ui.horizontal(|ui| {
                ui.weak(tf!("Скриптов: {}", v.len()));
                again = ui.small_button(t!("Обновить")).on_hover_text(t!("Перечитать папки скриптов: например, после распаковки исходников")).clicked();
                many = ui.small_button(t!("Собрать много…")).on_hover_text(t!("Собрать все изменённые или выбранные скрипты разом")).clicked();
            });
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 20.0, v.len(), |ui, r| {
                for n in &v[r] {
                    if ui.add(egui::Button::selectable(false, n.as_str()).min_size([ui.available_width(), 20.0].into())).clicked() {
                        open = Some(n.to_string());
                    }
                }
            });
        });
        if again {
            self.scan_lib();
        }
        if many { self.open_manager(manager::Page::Build) }
        if let Some(n) = open {
            self.open_script(&n, None);
        }
        if self.code.docs.is_empty() {
            ui.centered_and_justified(|ui| ui.weak(t!("Выберите скрипт слева или создайте новый.\n\nИсходники самой игры лежат в Scripts.zip из Creation Kit: распаковывать его не обязательно.")));
            return;
        }
        self.code.cur = self.code.cur.min(self.code.docs.len() - 1);
        let mut close = None;
        ui.horizontal_wrapped(|ui| {
            for i in 0..self.code.docs.len() {
                let d = &self.code.docs[i];
                let t = RichText::new(format!("{}{}", if d.dirty() { "● " } else { "" }, d.name));
                let t = if d.errors() > 0 { t.color(ERR) } else { t };
                if ui.selectable_label(i == self.code.cur, t).clicked() {
                    self.code.cur = i;
                }
                if i == self.code.cur && ui.small_button("✕").on_hover_text(t!("Закрыть")).clicked() {
                    close = Some(i);
                }
            }
        });
        if let Some(i) = close {
            if self.code.docs[i].dirty() {
                self.confirm = Some(Confirm::CloseDoc(self.code.docs[i].name.clone()));
            } else {
                self.code.docs.remove(i);
                return;
            }
        }
        let i = self.code.cur;
        let ctx = ui.ctx().clone();
        let mut next = false;
        let keys = self.bound();
        ui.horizontal(|ui| {
            let f7 = !self.modal() && keys.hit(&ctx, Cmd::Compile);
            if ui.button(t!("Собрать")).on_hover_text(tf!("Сохранить исходник и записать .pex ({})", keys.text(Cmd::Compile))).clicked() || f7 {
                match self.save_doc(i, true) {
                    Ok(true) => self.say(tf!("Скрипт {} собран", self.code.docs[i].name), false),
                    Ok(false) => self.say(tf!("Скрипт не собран, ошибок: {}", self.code.docs[i].errors()), true),
                    Err(e) => self.say(format!("{e:#}"), true),
                }
            }
            if papyrus::external(&self.data()).is_some() {
                let busy = self.code.ext.is_some();
                if ui.add_enabled(!busy, egui::Button::new(t!("Собрать компилятором CK"))).on_hover_text(t!("PapyrusCompiler.exe из установленного Creation Kit")).clicked() {
                    self.run_ck(i, &ctx);
                }
                if busy {
                    ui.spinner();
                }
            }
            if ui.button(t!("Где используется")).on_hover_text(t!("Записи, на которых висит скрипт, и исходники, где он назван")).clicked() { self.open_manager(manager::Page::Uses); self.find_script() }
            if ui.button(t!("Переименовать…")).clicked() { self.open_manager(manager::Page::Rename); self.find_script() }
            ui.separator();
            let r = ui.add(egui::TextEdit::singleline(&mut self.code.find).id(egui::Id::unique("codefind")).hint_text(t!("Найти в тексте")).desired_width(180.0));
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            next = r.lost_focus() && ui.input(|x| x.key_pressed(K::Enter)) || ui.button(t!("Далее")).clicked();
            ui.weak(self.code.docs[i].path.display().to_string());
        });
        if next && !self.code.find.is_empty() {
            let (t, q) = (self.code.docs[i].text.to_lowercase(), self.code.find.to_lowercase());
            let from = self.code.find_from.min(t.len());
            let from = (from..=t.len()).find(|x| t.is_char_boundary(*x)).unwrap();
            match t[from..].find(&q).map(|x| x + from).or_else(|| t.find(&q)) {
                Some(at) => {
                    self.code.find_from = at + q.len();
                    let line = t[..at].matches('\n').count() as u32 + 1;
                    let col = t[t[..at].rfind('\n').map_or(0, |x| x + 1)..at].chars().count() as u32 + 1;
                    self.code.docs[i].jump = Some((line, col));
                }
                None => self.say(t!("Не найдено"), true),
            }
        }
        self.check_doc(i, &ctx);
        if !self.code.docs[i].diags.is_empty() || !self.code.out.is_empty() {
            egui::Panel::bottom("diags").resizable(true).default_size(120.0).min_size(24.0).max_size(side(ui.available_height(), 120.0)).show(ui, |ui| {
                let d = &mut self.code.docs[i];
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for m in &d.diags {
                        let t = format!("{}:{}  {}", m.line, m.col, m.msg);
                        if ui.add(egui::Label::new(RichText::new(t).color(if m.warn { ACCENT } else { ERR })).sense(egui::Sense::click())).clicked() {
                            d.jump = Some((m.line, m.col));
                        }
                    }
                    if !self.code.out.is_empty() {
                        ui.collapsing(t!("Вывод компилятора CK"), |ui| ui.monospace(&self.code.out));
                    }
                });
            });
        }
        if self.code.env.is_none() { self.env(); }
        let mut help = std::mem::take(&mut self.code.assist);
        let (docs, env) = (&mut self.code.docs, self.code.env.as_ref());
        let d = &mut docs[i];
        egui::ScrollArea::both().id_salt(("code", &d.name)).auto_shrink(false).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let lines = d.text.matches('\n').count() + 1;
                let gw = 14.0 + 8.0 * lines.to_string().len() as f32;
                let (gutter, _) = ui.allocate_exact_size(egui::vec2(gw, 10.0), egui::Sense::hover());
                let id = egui::Id::unique(("codetext", &d.name));
                let before = d.text.len();
                let put = matches!(help.before(ui, id, &mut d.text), super::assist::Before::Put);
                let o = code_field(ui, id, &mut d.text, &mut d.job, 30);
                let typed = o.response.response.changed();
                if typed || d.text.len() != before {
                    d.changed = Instant::now();
                }
                if let (Some(at), Some(env)) = (help.wants(ui.ctx(), id, &d.text, typed || put), env) { help.count(id, &d.text, at, 0, env, typed) }
                if help.show(ui, id, &o, &mut d.text) { d.changed = Instant::now() }
                let clip = ui.clip_rect();
                let p = ui.painter();
                for (n, r) in o.galley.rows.iter().enumerate() {
                    let rect = r.rect().translate(o.galley_pos.to_vec2());
                    if rect.bottom() < clip.top() || rect.top() > clip.bottom() {
                        continue;
                    }
                    let m = d.diags.iter().filter(|m| m.line as usize == n + 1).min_by_key(|m| m.warn);
                    let c = m.map_or(Color32::from_gray(110), |m| if m.warn { ACCENT } else { ERR });
                    p.text(egui::pos2(gutter.right() - 4.0, rect.top()), egui::Align2::RIGHT_TOP, n + 1, FontId::monospace(12.0), c);
                    if m.is_some() {
                        p.hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, c));
                    }
                }
                if let Some((l, c)) = d.jump.take() {
                    let start: usize = d.text.split('\n').take(l as usize - 1).map(|x| x.chars().count() + 1).sum();
                    let cur = CCursor::new(start + c as usize - 1);
                    let mut st = o.state;
                    st.cursor.set_char_range(Some(CCursorRange::one(cur)));
                    st.store(ui.ctx(), id);
                    ui.ctx().memory_mut(|m| m.request_focus(id));
                    let r = o.galley.pos_from_cursor(cur).translate(o.galley_pos.to_vec2());
                    ui.scroll_to_rect(r.expand2(egui::vec2(40.0, 80.0)), Some(egui::Align::Center));
                }
            });
        });
        self.code.assist = help;
    }

    // ───── фрагменты ─────

    fn frag_entries(&mut self, k: Key) -> (Vec<Entry>, String, Option<String>) {
        if self.code.frags.as_ref().is_none_or(|f| (f.0, f.1) != (k, self.s.revision)) {
            let e = self.s.fragments(k);
            let n = self.s.fragment_script(k).unwrap_or_default();
            let err = e.as_ref().err().map(|e| format!("{e:#}"));
            self.code.frags = Some((k, self.s.revision, e.unwrap_or_default(), n, err));
        }
        let f = self.code.frags.as_ref().unwrap();
        (f.2.clone(), f.3.clone(), f.4.clone())
    }
    /// Поле с кодом фрагмента: тем самым, который CK показывает в «Papyrus Fragment».
    pub(super) fn fragment_box(&mut self, ui: &mut Ui, k: Key, slot: Slot, label: &str) {
        let (all, _, err) = self.frag_entries(k);
        if let Some(e) = err {
            ui.colored_label(ERR, e);
            return;
        }
        let Some(e) = all.into_iter().find(|e| e.slot == slot) else {
            ui.horizontal(|ui| {
                ui.weak(label);
                if ui.small_button(t!("+ Код")).on_hover_text(t!("Добавить фрагмент Papyrus")).clicked() {
                    let r = self.add_fragment(k, slot);
                    self.done(r, |_| None);
                }
            });
            return;
        };
        ui.push_id((k, slot), |ui| {
            let doc = self.load_doc(&e.script);
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).strong());
                ui.weak(format!("{} · {}", e.script, e.func));
                if doc.is_some() && ui.small_button(t!("В редактор")).clicked() {
                    let t = &self.code.docs[doc.unwrap()].text;
                    let at = t.to_lowercase().find(&format!("function {}(", e.func.to_lowercase())).unwrap_or(0);
                    let line = t[..at].matches('\n').count() as u32 + 1;
                    self.open_script(&e.script, Some(line));
                }
                if ui.small_button("✕").on_hover_text(t!("Удалить фрагмент")).clicked() {
                    let r = self.s.set_fragment(k, slot, &e.script, None);
                    if self.done(r, |_| None).is_some() {
                        if let Some(i) = doc {
                            let d = &mut self.code.docs[i];
                            let with = d.text.clone();
                            (d.text, d.changed) = (unix(fragments::remove(&with, &e.func)), Instant::now());
                            let l = Linked { script: e.script.clone(), sig: self.s.sig_of(k).unwrap_or_default(), func: e.func.clone(), added: false, code: fragments::get_code(&with, &e.func).unwrap_or_default(), without: d.text.clone(), with };
                            self.code.linked.insert(self.s.position(), l);
                        }
                    }
                }
            });
            let Some(i) = doc else {
                ui.weak(tf!("Исходник {}.psc не найден: код есть только в собранном виде", e.script));
                return;
            };
            let Some(code) = fragments::get_code(&self.code.docs[i].text, &e.func) else {
                ui.weak(t!("В исходнике нет пометок этого фрагмента — правьте его в редакторе скриптов"));
                return;
            };
            let id = ui.make_persistent_id("frag");
            // Свой текст поля: пробелы и переводы строк в конце не должны пропадать при наборе.
            let mut buf = ui.data(|d| d.get_temp::<String>(id)).filter(|b| b.trim_end() == code.trim_end()).unwrap_or(code);
            let mut job = ui.data(|d| d.get_temp::<(String, LayoutJob)>(id)).unwrap_or_default();
            if self.code.env.is_none() { self.env(); }
            let mut help = std::mem::take(&mut self.code.assist);
            let field = id.with("t");
            let mut put = matches!(help.before(ui, field, &mut buf), super::assist::Before::Put);
            let o = code_field(ui, field, &mut buf, &mut job, 4);
            let typed = o.response.response.changed();
            if let Some(at) = help.wants(ui.ctx(), field, &buf, typed || put) {
                // Фрагмент видит весь скрипт: его свойства, алиасы и параметры функции.
                let full = fragments::set_code(&self.code.docs[i].text, &e.func, &buf).ok().map(unix);
                if let Some((full, start)) = full.and_then(|f| { let s = fragments::code_start(&f, &e.func, &buf)?; Some((f, s)) }) {
                    help.count(field, &full, start + at, start, self.code.env.as_ref().unwrap(), typed);
                }
            }
            put |= help.show(ui, field, &o, &mut buf);
            self.code.assist = help;
            if typed || put {
                match fragments::set_code(&self.code.docs[i].text, &e.func, &buf) {
                    Ok(t) => {
                        let d = &mut self.code.docs[i];
                        (d.text, d.changed) = (unix(t), Instant::now());
                    }
                    Err(e) => self.say(format!("{e:#}"), true),
                }
            }
            ui.data_mut(|d| {
                d.insert_temp(id, buf);
                d.insert_temp(id, job);
            });
            self.check_doc(i, &ui.ctx().clone());
            self.frag_errors(ui, i, &e.func);
        });
    }
    fn frag_errors(&self, ui: &mut Ui, i: usize, func: &str) {
        let d = &self.code.docs[i];
        let low = d.text.to_lowercase();
        let line_of = |at: usize| low[..at].matches('\n').count() as u32 + 1;
        let Some(a) = low.find(&format!("function {}(", func.to_lowercase())) else { return };
        let e = low[a..].find(";end code").map_or(low.len(), |e| a + e);
        let begin = low[a..e].find(";begin code").map_or(line_of(a), |b| line_of(a + b));
        let last = line_of(e);
        for m in d.diags.iter().filter(|m| m.line >= begin && m.line <= last) {
            ui.colored_label(if m.warn { ACCENT } else { ERR }, tf!("строка {}: {}", m.line - begin, m.msg));
        }
    }
    pub fn add_fragment(&mut self, k: Key, slot: Slot) -> anyhow::Result<()> {
        let sig = self.s.sig_of(k).unwrap_or_default();
        let name = self.s.fragment_script(k)?;
        let i = match self.load_doc(&name) {
            Some(i) => i,
            // Имя уже записано в плагине, а исходника нет: новый файл потерял бы чужой код.
            None if !self.s.fragments(k)?.is_empty() => anyhow::bail!(tf!("исходник {name}.psc не найден. Добавление фрагмента затёрло бы уже собранный код, поэтому сначала положите исходник в Source\\Scripts")),
            None => self.new_doc(&name, fragments::new_source(sig, &name)),
        };
        let (t, f) = fragments::add(&self.code.docs[i].text, sig)?;
        self.s.set_fragment(k, slot, &name, Some(&f))?;
        let t = if sig == *b"QUST" {
            let props = self.s.alias_prop_names(k);
            let list: Vec<(String, bool, Option<String>)> = self.s.aliases(k).into_iter().map(|(id, n, loc)| (n, loc, props.iter().find(|(a, _)| *a == id).map(|(_, p)| p.clone()))).collect();
            fragments::sync_aliases(&t, &list)
        } else {
            t
        };
        let d = &mut self.code.docs[i];
        let without = std::mem::replace(&mut d.text, unix(t));
        d.changed = Instant::now();
        self.code.linked.insert(self.s.position(), Linked { script: name, sig, func: f, added: true, code: String::new(), without, with: d.text.clone() });
        Ok(())
    }
    /// Отмена или повтор шага `id` в тексте скрипта.
    pub(super) fn replay_fragment(&mut self, id: u64, redo: bool) {
        let Some(mut l) = self.code.linked.remove(&id) else { return };
        let put = l.added == redo;
        let i = match self.load_doc(&l.script) {
            Some(i) => i,
            None if put => self.new_doc(&l.script, fragments::new_source(l.sig, &l.script)),
            None => return,
        };
        let d = &mut self.code.docs[i];
        if put {
            // Другие правки, сделанные в скрипте после этого, не теряются.
            let t = if d.text == l.without { fragments::set_code(&l.with, &l.func, &l.code) } else { fragments::insert(&d.text, l.sig, &l.func, &l.code) }.map(unix);
            match t {
                Ok(t) => d.text = t,
                Err(e) => self.say(tf!("Код фрагмента не возвращён: {e:#}"), true),
            }
        } else {
            l.code = fragments::get_code(&d.text, &l.func).unwrap_or(l.code);
            d.text = if d.text == l.with { l.without.clone() } else { unix(fragments::remove(&d.text, &l.func)) };
        }
        self.code.docs[i].changed = Instant::now();
        // Скрипт появился только ради этого фрагмента: без него он не нужен.
        let d = &self.code.docs[i];
        if !put && d.saved.is_none() && !d.text.to_lowercase().contains(";begin fragment fragment_") {
            self.code.docs.remove(i);
        }
        self.code.linked.insert(id, l);
    }
    pub(super) fn close_doc(&mut self, name: &str) {
        if let Some(i) = self.code.at(name) {
            self.code.docs.remove(i);
            // Собранные раньше сведения относились к закрытому тексту.
            self.code.env = None;
        }
    }
}
