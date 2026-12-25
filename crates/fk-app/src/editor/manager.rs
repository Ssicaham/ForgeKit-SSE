//! Окно «Скрипты мода»: собрать много скриптов сразу, найти, где скрипт используется, переименовать его.
//! Здесь же «где используется» для алиаса и заполнение свойств по именам.
use super::*;
use crate::jobs::{Course, Job, Poll};
use fk_core::papyrus_ast::Diag;
use fk_core::scripts;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Default, PartialEq, Clone, Copy, Debug)]
pub enum Page {
    #[default]
    Build,
    Uses,
    Rename,
}
/// Какие скрипты показать для сборки.
#[derive(Default, PartialEq, Clone, Copy, Debug)]
pub enum Which {
    /// Исходник новее собранного или ещё не собран.
    #[default]
    Changed,
    /// Названные в активном плагине.
    Own,
    /// Все, у кого исходник лежит в папке.
    All,
}
pub struct Item {
    pub name: String,
    pub on: bool,
    /// Почему отмечать не стоит или нельзя.
    pub note: Option<&'static str>,
    can: bool,
}
/// Итог сборки одного скрипта: сообщения и записан ли файл.
pub struct Outcome {
    pub name: String,
    pub diags: Vec<Diag>,
    pub done: Result<bool, String>,
}
/// Где используется скрипт: записи и как, исходники.
type Used = (Vec<(Key, String)>, Vec<String>);

#[derive(Default)]
pub struct Manager {
    pub open: bool,
    pub page: Page,
    pub which: Which,
    q: String,
    pub list: Vec<Item>,
    listing: Option<Job<Vec<Item>>>,
    building: Option<(usize, Arc<Course>, Job<Vec<Outcome>>)>,
    pub built: Vec<Outcome>,
    /// Скрипт, о котором спрашивают, и его новое имя.
    pub name: String,
    pub to: String,
    /// Ответ и то, для чего он получен: имя и ревизия записей.
    pub used: Option<((String, u64), Used)>,
    seeking: Option<((String, u64), Job<Used>)>,
    pub said: Option<(String, bool)>,
}
impl Manager {
    pub fn busy(&self) -> bool {
        self.listing.is_some() || self.building.is_some() || self.seeking.is_some()
    }
}
/// Окно «где используется» для алиаса.
#[derive(Default)]
pub struct AliasUses {
    pub title: String,
    pub list: Option<Vec<(Key, String)>>,
    job: Option<Job<Vec<(Key, String)>>>,
}

fn list(s: &Session, data: &std::path::Path, lib: &Library, which: Which, open: &[String]) -> Vec<Item> {
    let dirs = env::source_dirs(data);
    let source = |n: &str| dirs.iter().any(|d| d.join(format!("{n}.psc")).is_file());
    let ready = env::subdir(data, "Scripts");
    let mut names = match which {
        Which::Changed => scripts::stale(data).into_iter().chain(open.iter().cloned()).collect(),
        Which::Own => s.own_scripts(),
        Which::All => dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".psc")?.to_string())).collect::<Vec<_>>(),
    };
    names.sort_by_cached_key(|x| x.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names.into_par_iter().map(|name| {
        let mine = open.iter().any(|o| o.eq_ignore_ascii_case(&name));
        // Скрипт игры или чужого мода. Если рядом лежит отдельный файл, это правка SKSE или другого мода, и затереть её нельзя
        // случайно: такие отмечает только сам пользователь.
        let foreign = lib.foreign(&name.to_lowercase(), s.active_name());
        let can = mine || source(&name);
        let note = if !can { Some(t!("нет исходника")) } else if !foreign { None } else if ready.join(format!("{name}.pex")).is_file() { Some(t!("скрипт игры или мода; сборка заменит отдельный файл, например от SKSE")) } else { Some(t!("уже собран в архиве игры или мода")) };
        Item { on: can && (mine || !foreign), name, note, can }
    }).collect()
}

/// Собрать и записать. Файл, который не изменился, не трогаем.
fn make(data: &std::path::Path, lib: Arc<Library>, open: &[(String, String)], names: &[String], c: &Course) -> Vec<Outcome> {
    let tick = || { c.done.fetch_add(1, Relaxed); !c.stop.load(Relaxed) };
    let to = env::subdir(data, "Scripts");
    scripts::build_all(data, Some(lib), open, names, &tick).into_iter().map(|b| {
        let done = match &b.pex {
            None => Ok(false),
            Some(x) => { let p = to.join(format!("{}.pex", b.name)); code::write_backed(&p, x).map(|_| true).map_err(|e| format!("{}: {e:#}", p.display())) }
        };
        Outcome { name: b.name, diags: b.diags, done }
    }).collect()
}

fn seek(s: &Session, data: &std::path::Path, name: &str) -> Used {
    let mut v: Vec<(Key, String)> = s.script_users(name).into_iter().map(|(k, how)| (k, how.to_string())).collect();
    v.sort_by_cached_key(|x| s.describe(x.0).to_lowercase());
    (v, scripts::mentions(&env::source_dirs(data), name).iter().filter_map(|p| Some(p.file_stem()?.to_str()?.to_string())).collect())
}

impl Editor {
    pub fn open_manager(&mut self, p: Page) {
        self.manager.open = true;
        self.manager.page = p;
        if p == Page::Build { self.list_scripts() }
        if self.manager.name.is_empty() || p != Page::Build { if let Some(n) = self.code.current() { self.manager.name = n } }
    }
    pub fn list_scripts(&mut self) {
        let Some(lib) = self.lib.clone() else { return self.manager.said = Some((t!("Список скриптов ещё читается, повторите через пару секунд").into(), true)) };
        let (s, data, w) = (self.s.share(), self.data(), self.manager.which);
        let open: Vec<String> = self.code.unsaved().into_iter().map(|x| x.name).collect();
        self.manager.listing = Some(Job::spawn(&self.work.ctx, move || list(&s, &data, &lib, w, &open)));
    }
    /// Собрать отмеченное. Правки в редакторе сначала сохраняются: собранный файл должен соответствовать исходнику на диске.
    pub fn build_scripts(&mut self) {
        let names: Vec<String> = self.manager.list.iter().filter(|x| x.on).map(|x| x.name.clone()).collect();
        let Some(lib) = self.lib.clone().filter(|_| !names.is_empty() && self.manager.building.is_none()) else { return };
        if let Err(e) = self.code_write(&names) { return self.manager.said = Some((format!("{e:#}"), true)) }
        let open: Vec<(String, String)> = self.code.docs.iter().map(|d| (d.name.clone(), d.text.clone())).collect();
        let (data, c, n) = (self.data(), Arc::new(Course::default()), names.len());
        let mine = c.clone();
        (self.manager.built, self.manager.said) = (vec![], None);
        self.manager.building = Some((n, c, Job::spawn(&self.work.ctx, move || make(&data, lib, &open, &names, &mine))));
    }
    pub fn find_script(&mut self) {
        let name = self.manager.name.trim().to_string();
        if name.is_empty() { return }
        let (s, data, at) = (self.s.share(), self.data(), (name.clone(), self.s.revision));
        self.manager.said = None;
        self.manager.seeking = Some((at, Job::spawn(&self.work.ctx, move || seek(&s, &data, &name))));
    }
    /// Переименовать: записи меняются сразу и отменяются, исходники открываются изменёнными и ждут сохранения.
    pub fn rename_script(&mut self) {
        let (old, new) = (self.manager.name.trim().to_string(), self.manager.to.trim().to_string());
        let Some((_, (users, texts))) = &self.manager.used else { return };
        let (n, texts) = (users.len(), texts.clone());
        let bad = if old.eq_ignore_ascii_case(&new) { Some(t!("Новое имя совпадает с прежним").to_string()) }
            else if self.has_script(&new) { Some(tf!("Скрипт {new} уже есть")) }
            else if self.code.at(&old).is_none() && !env::source_dirs(&self.data()).iter().any(|d| d.join(format!("{old}.psc")).is_file()) { Some(tf!("Исходника {old}.psc нет в папке: переименовать можно только свой скрипт")) }
            else { None };
        if let Some(t) = bad { return self.manager.said = Some((t, true)) }
        let (a, b) = (old.clone(), new.clone());
        self.run(t!("Переименование скрипта"), n, move |s| s.rename_script(&a, &b), move |e, r| {
            let r = r.map(|n| (n, e.rename_sources(&old, &new, &texts)));
            if let Some((n, m)) = e.done(r, |(n, _)| Some(tf!("Скрипт переименован, записей: {n}. Отмена — Ctrl+Z"))) {
                e.manager.said = Some((tf!("Записей изменено: {n}, исходников: {m}. Сохраните (Ctrl+S) — новые файлы соберутся. Прежние {old}.psc и {old}.pex останутся на диске: удалите их сами"), false));
                (e.manager.name, e.manager.to, e.manager.used) = (new, String::new(), None);
            }
        });
    }
    /// Заполнить незаданные свойства скриптов записи: по EditorID, а алиасы — по имени.
    pub fn fill_scripts(&mut self, k: Key) {
        let Some(lib) = self.lib.clone() else { return self.say(t!("Список скриптов ещё читается, повторите через пару секунд"), false) };
        // Имена размещённых объектов по всей игре читаются заметное время, поэтому работа всегда в фоне.
        self.run(t!("Заполнение свойств"), usize::MAX, move |s| {
            let refs = s.named_refs();
            let f = s.fills(k, &lib, &refs);
            let names: Vec<String> = f.iter().map(|f| format!("{} → {}", f.prop.name, if f.alias >= 0 { s.aliases(f.form).into_iter().find(|a| a.0 == f.alias).map_or(String::new(), |a| a.1) } else { s.describe(f.form) })).collect();
            if !f.is_empty() { s.fill(k, &f)?; }
            Ok(names)
        }, |e, r| {
            e.done(r, |v| Some(if v.is_empty() { t!("Заполнять нечего: подходящих по имени и типу записей нет").into() } else { tf!("Заполнено свойств: {}. {}", v.len(), v.join(", ")) }));
        });
    }
    /// Показать, где используется алиас.
    pub fn alias_seek(&mut self, q: Key, id: i64, name: &str) {
        let refs = if let RefState::Ready(r) = &self.refs { Some(r.clone()) } else { None };
        let s = self.s.share();
        let title = tf!("Где используется алиас {}", if name.is_empty() { id.to_string() } else { name.to_string() });
        self.alias_uses = Some(AliasUses { title, list: None, job: Some(Job::spawn(&self.work.ctx, move || {
            let mut v = s.alias_uses(q, id, refs.as_deref());
            v.sort_by_cached_key(|x| (x.0 != q, s.describe(x.0).to_lowercase()));
            v
        })) });
    }
    fn poll_manager(&mut self, ctx: &egui::Context) {
        let m = &mut self.manager;
        if let Some(j) = m.listing.take() {
            match j.poll() {
                Poll::Wait => m.listing = Some(j),
                Poll::Ready(v) => m.list = v,
                Poll::Dead => m.said = Some((t!("Поиск прервался, подробности в crash.log").into(), true)),
            }
        }
        if let Some((at, j)) = m.seeking.take() {
            match j.poll() {
                Poll::Wait => m.seeking = Some((at, j)),
                Poll::Ready(v) => m.used = Some((at, v)),
                Poll::Dead => m.said = Some((t!("Поиск прервался, подробности в crash.log").into(), true)),
            }
        }
        if let Some((n, c, j)) = m.building.take() {
            match j.poll() {
                Poll::Wait => { m.building = Some((n, c, j)); ctx.request_repaint_after(Duration::from_millis(100)) }
                Poll::Dead => m.said = Some((t!("Сборка прервалась, подробности в crash.log").into(), true)),
                Poll::Ready(mut v) => {
                    let (ok, bad) = (v.iter().filter(|b| b.done == Ok(true)).count(), v.iter().filter(|b| b.done != Ok(true)).count());
                    let left = n - v.len();
                    m.said = Some((tf!("Собрано: {ok}, с ошибками: {bad}{}", if left > 0 { tf!(", остановлено до сборки: {left}") } else { String::new() }), bad > 0));
                    v.retain(|b| !b.diags.is_empty() || b.done.is_err());
                    v.sort_by_cached_key(|b| (b.done == Ok(true), b.name.to_lowercase()));
                    m.built = v;
                    // Собранные скрипты дают новые свойства, а список устарел.
                    if ok > 0 { self.scan_lib() }
                    self.list_scripts();
                }
            }
        }
        if let Some(a) = &mut self.alias_uses {
            if let Some(j) = a.job.take() {
                match j.poll() { Poll::Wait => a.job = Some(j), Poll::Ready(v) => a.list = Some(v), Poll::Dead => a.list = Some(vec![]) }
            }
        }
    }

    pub(super) fn manager_window(&mut self, ctx: &egui::Context) {
        self.poll_manager(ctx);
        self.alias_window(ctx);
        if !self.manager.open { return }
        let (mut open, mut again, mut build, mut find, mut rename) = (true, false, false, false, false);
        let (mut go, mut show) = (None, None);
        let (rev, heavy) = (self.s.revision, self.heavy());
        egui::Window::new(t!("Скрипты мода")).open(&mut open).collapsible(false).default_width(760.0).default_height(520.0).show(ctx, |ui| {
            let (m, s) = (&mut self.manager, &self.s);
            ui.horizontal(|ui| for (p, n) in [(Page::Build, t!("Сборка")), (Page::Uses, t!("Где используется")), (Page::Rename, t!("Переименование"))] { ui.selectable_value(&mut m.page, p, n); });
            ui.separator();
            if let Some((x, bad)) = &m.said { ui.colored_label(if *bad { ERR } else { OKC }, x); }
            if m.page == Page::Build {
                ui.horizontal_wrapped(|ui| {
                    for (w, n, h) in [(Which::Changed, t!("Изменённые"), t!("Исходник новее собранного файла или ещё не собран")), (Which::Own, t!("Из плагина"), t!("Скрипты, которые названы в активном плагине")), (Which::All, t!("Все исходники"), t!("Всё, что лежит в папке исходников"))] {
                        again |= ui.selectable_value(&mut m.which, w, n).on_hover_text(h).changed();
                    }
                    again |= ui.small_button(t!("Обновить")).clicked();
                    ui.add(egui::TextEdit::singleline(&mut m.q).hint_text(t!("Найти скрипт")).desired_width(160.0));
                });
                let n = m.list.iter().filter(|x| x.on).count();
                ui.horizontal_wrapped(|ui| {
                    build = ui.add_enabled(n > 0 && m.building.is_none(), egui::Button::new(tf!("Собрать отмеченные ({n})"))).on_hover_text(t!("Правки в редакторе сначала сохраняются. Прежние .pex уходят в резервные копии")).clicked();
                    if let Some((all, c, _)) = &m.building {
                        let k = c.done.load(Relaxed).min(*all);
                        ui.add(egui::ProgressBar::new(k as f32 / (*all).max(1) as f32).desired_width(200.0).text(format!("{k} / {all}")));
                        if ui.button(t!("Остановить")).clicked() { c.stop.store(true, Relaxed) }
                    }
                    if m.listing.is_some() { ui.spinner(); }
                    if ui.small_button(t!("Отметить все")).clicked() { m.list.iter_mut().for_each(|x| x.on = x.can) }
                    if ui.small_button(t!("Снять все")).clicked() { m.list.iter_mut().for_each(|x| x.on = false) }
                });
                let q = m.q.to_lowercase();
                let rows: Vec<usize> = (0..m.list.len()).filter(|&i| m.list[i].name.to_lowercase().contains(&q)).collect();
                let h = if m.built.is_empty() { ui.available_height() } else { ui.available_height() * 0.5 };
                if m.list.is_empty() && m.listing.is_none() { ui.weak(t!("Здесь пусто: всё собрано.")); }
                egui::ScrollArea::vertical().id_salt("скрипты").max_height(h).auto_shrink([false, true]).show_rows(ui, ui.spacing().interact_size.y, rows.len(), |ui, r| for &i in &rows[r] {
                    let x = &mut m.list[i];
                    ui.horizontal(|ui| {
                        ui.add_enabled(x.can, egui::Checkbox::new(&mut x.on, &x.name));
                        if let Some(n) = x.note { ui.weak(n); }
                    });
                });
                if !m.built.is_empty() {
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt("итог").auto_shrink(false).show(ui, |ui| for b in m.built.iter().take(300) {
                        ui.strong(&b.name);
                        if let Err(e) = &b.done { ui.colored_label(ERR, e); }
                        for d in b.diags.iter().take(20) {
                            let t = RichText::new(format!("{}:{}  {}", d.line, d.col, d.msg)).color(if d.warn { ACCENT } else { ERR });
                            if ui.add(egui::Label::new(t).sense(egui::Sense::click())).clicked() { show = Some((b.name.clone(), Some(d.line.max(1)))) }
                        }
                    });
                }
                return;
            }
            ui.horizontal(|ui| {
                ui.label(t!("Скрипт:"));
                let r = named(ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(280.0)), t!("Имя скрипта"));
                find |= r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter));
                find |= ui.add_enabled(m.seeking.is_none() && !m.name.trim().is_empty(), egui::Button::new(t!("Найти"))).clicked();
                if m.seeking.is_some() { ui.spinner(); }
            });
            let fresh = m.used.as_ref().is_some_and(|u| u.0 .0.eq_ignore_ascii_case(m.name.trim()) && u.0 .1 == rev);
            if m.page == Page::Rename {
                ui.horizontal(|ui| {
                    ui.label(t!("Новое имя:"));
                    named(ui.add(egui::TextEdit::singleline(&mut m.to).desired_width(280.0)), t!("Новое имя скрипта"));
                    rename = ui.add_enabled(fresh && !heavy && !m.to.trim().is_empty(), egui::Button::new(t!("Переименовать"))).on_disabled_hover_text(t!("Сначала «Найти»: нужно видеть, что изменится")).clicked();
                });
                ui.weak(t!("Меняются записи, сам исходник и исходники, где скрипт упомянут. Записи чужих плагинов станут правками активного."));
            }
            let Some((_, (users, texts))) = m.used.as_ref().filter(|_| fresh) else { return };
            ui.separator();
            ui.label(tf!("Записей: {}, исходников: {}", users.len(), texts.len())).on_hover_text(t!("Исходники ищутся в папках, а не в Scripts.zip"));
            if users.is_empty() && texts.is_empty() { ui.weak(t!("Нигде не используется.")); }
            let row = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row, users.len() + texts.len(), |ui, r| for i in r {
                ui.horizontal(|ui| match users.get(i) {
                    Some((k, how)) => { if ui.link(s.describe(*k)).clicked() { go = Some(*k) } ui.weak(how); }
                    None => { let n = &texts[i - users.len()]; if ui.link(format!("{n}.psc")).clicked() { show = Some((n.clone(), None)) } ui.weak(t!("исходник")); }
                });
            });
        });
        self.manager.open = open;
        if again { self.list_scripts() }
        if build { self.build_scripts() }
        if find { self.find_script() }
        if rename { self.rename_script() }
        if let Some((n, l)) = show { self.open_script(&n, l) }
        if let Some(k) = go { self.open(k) }
    }
    fn alias_window(&mut self, ctx: &egui::Context) {
        let Some(a) = &self.alias_uses else { return };
        let (mut open, mut go) = (true, None);
        egui::Window::new(&a.title).id(egui::Id::unique("alias-uses")).open(&mut open).collapsible(false).default_width(560.0).default_height(360.0).show(ctx, |ui| match &a.list {
            None => { ui.spinner(); }
            Some(v) if v.is_empty() => { ui.weak(t!("Нигде не используется.")); }
            Some(v) => {
                ui.label(tf!("Мест: {}", v.len()));
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ui.spacing().interact_size.y, v.len(), |ui, r| for (k, t) in &v[r] {
                    ui.horizontal(|ui| { if ui.link(self.s.describe_nested(*k)).clicked() { go = Some(*k) } ui.weak(t); });
                });
            }
        });
        if let Some(k) = go { self.open(k) }
        if !open { self.alias_uses = None }
    }
}
