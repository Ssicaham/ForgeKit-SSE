//! Долгие операции в фоне: сохранение, проверка, поиск, массовые правки, файл восстановления.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::recovery::{self, Package, Script};
use fk_core::{log, session};
use std::path::PathBuf;

/// Что сделать после удачного сохранения.
#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Close,
    Back,
}
type Finish = Box<dyn FnOnce(&mut Editor) + Send>;
/// Правка стольких записей ещё незаметна глазу, больше — выполняется в фоне.
const BIG: usize = 2000;

pub struct Work {
    pub ctx: Option<egui::Context>,
    saving: Option<(Job<anyhow::Result<Saved>>, Scripts)>,
    pub after: Option<After>,
    checking: Option<Job<Vec<Issue>>>,
    finding: Option<(ViewKey, Job<Vec<u32>>)>,
    heavy: Option<(String, Job<Finish>)>,
    slot: Option<recovery::Slot>,
    copying: Option<Job<anyhow::Result<()>>>,
    /// Что уже попало в файл восстановления: правка плагина и правка скриптов.
    copied: (u64, Option<Instant>),
    copied_at: Instant,
    /// Правки сохранены: когда текущая запись копии закончится, копию нужно убрать.
    drop_copy: bool,
    pub copy_every: Duration,
}
/// Итог сохранения скриптов, показываемый вместе с итогом сохранения плагина.
struct Scripts {
    text: String,
    ok: bool,
}
impl Default for Work {
    fn default() -> Work {
        Work { ctx: None, saving: None, after: None, checking: None, finding: None, heavy: None, slot: None, copying: None, copied: (0, None), copied_at: Instant::now(), drop_copy: false, copy_every: Duration::from_secs(15) }
    }
}

impl Work {
    /// Что происходит в фоне — для строки состояния.
    pub fn label(&self) -> Option<&'static str> {
        if self.saving.is_some() {
            Some(t!("Сохранение…"))
        } else if self.checking.is_some() {
            Some(t!("Проверка…"))
        } else if self.finding.is_some() {
            Some(t!("Поиск…"))
        } else {
            None
        }
    }
    pub fn heavy_label(&self) -> Option<&str> {
        self.heavy.as_ref().map(|h| h.0.as_str())
    }
}

pub fn recovery_dir() -> PathBuf {
    env::config_dir().join("recovery")
}

impl Editor {
    /// Есть незаконченная работа в фоне.
    /// Идёт долгая правка: до её конца плагин менять нельзя.
    pub(super) fn editing(&self) -> bool {
        self.work.heavy.is_some()
    }
    pub fn busy(&self) -> bool {
        let w = &self.work;
        self.lib_rx.is_some() || w.saving.is_some() || w.checking.is_some() || w.finding.is_some() || w.heavy.is_some() || w.copying.is_some()
    }
    pub(super) fn heavy(&self) -> bool {
        self.work.heavy.is_some()
    }

    /// Сохранить всё: сначала скрипты, затем плагин в фоне. Править можно, не дожидаясь конца.
    pub fn save(&mut self, force: bool) {
        if self.work.saving.is_some() {
            return self.say(t!("Сохранение уже идёт"), false);
        }
        let scripts = match self.save_scripts() {
            Ok(t) => Scripts { text: t.map(|t| format!(" · {t}")).unwrap_or_default(), ok: true },
            Err(e) => Scripts { text: format!(" · {e}"), ok: false },
        };
        let scripts = match self.save_flow() {
            Ok(None) => scripts,
            Ok(Some(t)) => Scripts { text: format!("{} · {t}", scripts.text), ok: scripts.ok },
            Err(e) => Scripts { text: format!("{} · {e}", scripts.text), ok: false },
        };
        let path = &self.s.plugin(self.s.active.idx).path;
        if !force && !self.s.dirty() && path.exists() {
            let t = if scripts.text.is_empty() { t!("Изменений нет").into() } else { tf!("Плагин не менялся{}", scripts.text) };
            self.say(t, !scripts.ok);
            return self.saved_all(scripts.ok);
        }
        let snap = self.s.snapshot();
        let dir = env::config_dir().join("backups");
        self.work.saving = Some((Job::spawn(&self.work.ctx, move || snap.save(&dir, force)), scripts));
    }
    fn saved_all(&mut self, ok: bool) {
        let after = self.work.after.take();
        if self.dirty() {
            // Пока шло сохранение, появились новые правки, а программу просили закрыть: сохраняем и их.
            if ok && after.is_some() {
                self.work.after = after;
                self.save(false);
            }
            return;
        }
        self.drop_recovery();
        if !ok {
            return;
        }
        if after.is_some() {
            self.discard_recovery();
        }
        match after {
            Some(After::Close) => {
                self.quit = true;
                if let Some(c) = &self.work.ctx {
                    c.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Some(After::Back) => self.leave = true,
            None => {}
        }
    }

    pub fn validate(&mut self) {
        if self.work.checking.is_none() {
            let s = self.s.share();
            self.work.checking = Some(Job::spawn(&self.work.ctx, move || s.validate()));
        }
    }

    /// Правка, которая на большом выборе занимает заметное время. `done` получает итог в потоке окна.
    pub fn run<T: Send + 'static>(&mut self, label: &str, records: usize, f: impl FnOnce(&mut Session) -> anyhow::Result<T> + Send + 'static, done: impl FnOnce(&mut Editor, anyhow::Result<T>) + Send + 'static) {
        if records < BIG {
            let r = f(&mut self.s);
            return done(self, r);
        }
        let mut fork = self.s.fork();
        self.work.heavy = Some((
            label.to_string(),
            Job::spawn(&self.work.ctx, move || -> Finish {
                let r = f(&mut fork.s);
                Box::new(move |e: &mut Editor| {
                    let r = r.and_then(|v| e.s.adopt(fork).map(|_| v));
                    done(e, r)
                })
            }),
        ));
    }

    /// Список таблицы. Прежний остаётся на экране, пока считается новый.
    pub fn refresh_view(&mut self) {
        let key: ViewKey = (self.query.clone(), self.scope, self.s.revision, self.sort, self.s.rows.len());
        if let Some((k, job)) = self.work.finding.take() {
            match job.poll() {
                Poll::Ready(v) => self.set_view(k, v),
                Poll::Wait => return self.work.finding = Some((k, job)),
                Poll::Dead => self.say(t!("Поиск прервался, подробности в crash.log"), true),
            }
        }
        if self.view_key.as_ref() == Some(&key) {
            return self.scroll_to_shown();
        }
        // Пока пользователь печатает в форме, список не перестраиваем на каждую букву.
        if let Some(o) = &self.view_key {
            let only_rev = (&o.0, o.1, o.3, o.4) == (&key.0, key.1, key.3, key.4);
            if only_rev && self.show.is_none() && self.last_edit.elapsed() < Duration::from_millis(350) {
                return;
            }
        }
        let (s, k) = (self.s.share(), key.clone());
        let job = Job::spawn(&self.work.ctx, move || find(&s, &k));
        match job.wait(Duration::from_millis(8)) {
            Poll::Ready(v) => self.set_view(key, v),
            Poll::Wait => self.work.finding = Some((key, job)),
            Poll::Dead => {
                self.view_key = Some(key);
                self.say(t!("Поиск прервался, подробности в crash.log"), true);
            }
        }
    }
    fn set_view(&mut self, key: ViewKey, v: Vec<u32>) {
        if self.cells_rev != (key.1, key.2) {
            self.cells.clear();
            self.cells_rev = (key.1, key.2);
        }
        self.view = v;
        self.view_key = Some(key);
        self.scroll_to_shown();
    }
    /// Показать запись, к которой только что перешли.
    fn scroll_to_shown(&mut self) {
        if let Some(k) = self.show {
            if let Some(i) = self.view.iter().position(|&i| self.s.rows[i as usize].key == k) {
                self.scroll_to = Some(i);
                self.show = None;
            } else if self.view_key.as_ref().is_some_and(|v| v.2 == self.s.revision && v.0 == self.query && v.1 == self.scope) {
                self.show = None;
            }
        }
    }

    /// Забрать готовые результаты. Вызывается в начале каждого кадра.
    pub(super) fn poll_work(&mut self) {
        if let Some((job, scripts)) = self.work.saving.take() {
            match job.poll() {
                Poll::Wait => self.work.saving = Some((job, scripts)),
                Poll::Dead => {
                    self.work.after = None;
                    self.say(t!("Сохранение прервалось, прежний файл цел. Подробности в crash.log"), true);
                }
                Poll::Ready(Err(e)) if e.to_string().starts_with("CHANGED") => self.confirm = Some(Confirm::Overwrite),
                Poll::Ready(Err(e)) => {
                    self.work.after = None;
                    self.say(format!("{e:#}"), true);
                }
                Poll::Ready(Ok(done)) => {
                    self.s.saved(&done);
                    let n = self.s.active_name();
                    let t = match &done.backup {
                        Some(b) => tf!("Сохранено: {n}{}. Прежняя версия — {}", scripts.text, b.display()),
                        None => tf!("Сохранено: {n}{}", scripts.text),
                    };
                    log::info(&t);
                    done.notes.iter().for_each(log::warn);
                    // Замечание важнее пути к копии: его показываем первым.
                    let t = if done.notes.is_empty() { t } else { format!("{}. {t}", done.notes.join("; ")) };
                    self.say(t, !scripts.ok || !done.notes.is_empty());
                    self.after_save();
                    self.saved_all(scripts.ok);
                }
            }
        }
        if let Some(job) = self.work.checking.take() {
            match job.poll() {
                Poll::Wait => self.work.checking = Some(job),
                Poll::Dead => self.say(t!("Проверка прервалась, подробности в crash.log"), true),
                Poll::Ready(v) => {
                    self.say(tf!("Проверка: замечаний {}", v.len()), v.iter().any(|i| i.sev == Severity::Error));
                    self.issues = Some(v);
                    self.show_pane(dock::Pane::Issues);
                }
            }
        }
        if let Some((label, job)) = self.work.heavy.take() {
            match job.poll() {
                Poll::Wait => self.work.heavy = Some((label, job)),
                Poll::Dead => self.say(tf!("{label}: операция прервалась, данные не изменены. Подробности в crash.log"), true),
                Poll::Ready(f) => f(self),
            }
        }
        self.recovery_tick();
    }

    /// Раз в несколько секунд записать несохранённое в файл восстановления.
    fn recovery_tick(&mut self) {
        if let Some(job) = self.work.copying.take() {
            match job.poll() {
                Poll::Wait => return self.work.copying = Some(job),
                Poll::Ready(Ok(())) => {}
                Poll::Ready(Err(e)) => self.say(tf!("Копия на случай сбоя не записана: {e:#}"), true),
                Poll::Dead => self.say(t!("Копия на случай сбоя не записана, подробности в crash.log"), true),
            }
            if self.work.drop_copy {
                self.drop_recovery();
            }
        }
        let now = (self.s.revision, self.code.changed());
        if !self.dirty() || self.work.copied == now || self.work.copied_at.elapsed() < self.work.copy_every || self.work.heavy.is_some() {
            return;
        }
        self.work.copied_at = Instant::now();
        if self.work.slot.is_none() {
            match recovery::Slot::new(&recovery_dir(), self.s.active_name()) {
                Ok(s) => self.work.slot = Some(s),
                Err(e) => return self.say(tf!("Копия на случай сбоя не записана: {e:#}"), true),
            }
        }
        let path = self.work.slot.as_ref().unwrap().path.clone();
        let scripts: Vec<Script> = self.code.unsaved();
        let (s, data) = (self.s.share(), self.data());
        let lang = self.lang.clone();
        self.work.drop_copy = false;
        self.work.copied = now;
        self.work.copying = Some(Job::spawn(&self.work.ctx, move || {
            let p = Package {
                time: std::time::SystemTime::now(),
                data,
                name: s.active_name().to_string(),
                lang,
                order: s.base.plugins.iter().map(|p| p.name.clone()).collect(),
                stamp: s.stamp(),
                plugin: if s.dirty() { Some(s.build()?) } else { None },
                text: (*s.active.text).clone(),
                scripts,
            };
            recovery::write(&path, &p)
        }));
    }
    /// Правки сохранены или отброшены: копия не нужна.
    pub(super) fn drop_recovery(&mut self) {
        if self.work.copying.is_some() {
            return self.work.drop_copy = true;
        }
        self.work.drop_copy = false;
        if let Some(s) = &self.work.slot {
            s.clear();
        }
    }
    /// То же перед выходом: дождаться записи, которая уже идёт, иначе она оставит файл после нас.
    pub(super) fn discard_recovery(&mut self) {
        if let Some(job) = self.work.copying.take() {
            let _ = job.wait(Duration::from_secs(10));
        }
        self.drop_recovery();
    }
    /// Продолжить с файла восстановления: он становится файлом этого сеанса.
    pub fn restored(&mut self, slot: recovery::Slot, scripts: Vec<Script>, time: std::time::SystemTime) {
        self.work.slot = Some(slot);
        let n = scripts.len();
        for s in scripts {
            self.code.restore(s);
        }
        self.work.copied = (self.s.revision, self.code.changed());
        let t = tf!("Восстановлены правки, сделанные {}{}. Они ещё не сохранены", crate::ago(time), if n > 0 { tf!(", и скриптов: {n}") } else { String::new() });
        log::info(format!("{}: {t}", self.s.active_name()));
        self.say(t, false);
    }

    /// Записать в журнал, что открыто и чего программа не понимает.
    pub(super) fn log_opened(&mut self) {
        let s = self.s.share();
        let warnings = self.s.warnings.clone();
        std::thread::spawn(move || {
            log::info(tf!("открыт {}: записей {}, плагинов {}", s.active_name(), s.active.records.len(), s.base.plugins.len()));
            warnings.iter().for_each(log::warn);
            let v = s.unknown();
            for (k, sig, n) in v.iter().take(500) {
                log::warn(tf!("{} {}: подзапись {}, {n} байт — нет в схеме, сохраняется как есть", s.active_name(), s.describe(*k), sig_str(*sig)));
            }
            if v.len() > 500 {
                log::warn(tf!("{}: ещё {} подзаписей не описаны схемой", s.active_name(), v.len() - 500));
            }
        });
    }
}

/// Поиск и сортировка таблицы.
fn find(s: &session::Snapshot, (query, scope, _, (col, desc), _): &ViewKey) -> Vec<u32> {
    let mut v = Query::parse(query).run(s, &|sig| match *scope {
        Scope::All => true,
        Scope::Sig(s) => s == sig,
        Scope::Cat(c) => schema().get_or_common(sig).category == c,
    });
    let rows = &s.rows;
    let r = |i: &u32| &rows[*i as usize];
    match *col {
        0 => v.par_sort_by(|a, b| r(a).lower.cmp(&r(b).lower)),
        1 => v.par_sort_by(|a, b| r(a).name.cmp(&r(b).name)),
        2 => v.par_sort_by_key(|a| r(a).key),
        3 => v.par_sort_by(|a, b| s.plugin(r(a).plugin).name.cmp(&s.plugin(r(b).plugin).name)),
        4 => v.par_sort_by_key(|a| r(a).sig),
        c => {
            let cols = if let Scope::Sig(x) = scope { columns(*x) } else { &[] };
            let Some(col) = cols.get(c - 5..c - 4) else { return v };
            let mut x: Vec<(Cell, u32)> = v.par_iter().map(|&i| (cells(s, r(&i).key, col).remove(0), i)).collect();
            x.par_sort_by(|a, b| a.0.order(&b.0));
            v = x.into_iter().map(|x| x.1).collect();
        }
    }
    if *desc {
        v.reverse();
    }
    v
}
