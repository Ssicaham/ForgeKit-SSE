//! Окно «Упаковать мод»: какие файлы нужны плагину, чего не хватает, запись архивов BSA.
use super::*;
use crate::jobs::{Course, Job, Poll};
use copies::size;
use fk_core::bsa::{self, From, Written};
use fk_core::log;
use fk_model::making::write_archives;
pub use fk_model::making::Choice;
use fk_model::needs::{self, How, Need, Needs};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn choice_file() -> PathBuf {
    env::config_dir().join("pack.ron")
}
fn load_choice() -> Choice {
    std::fs::read_to_string(choice_file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default()
}
/// Ход записи: сколько файлов готово и просьба остановиться.
#[derive(Default)]
pub struct Pack {
    pub open: bool,
    pub choice: Option<Choice>,
    pub found: Option<Needs>,
    /// Что класть: по строкам списка.
    pub on: Vec<bool>,
    pub find: String,
    seeking: Option<Job<anyhow::Result<Needs>>>,
    writing: Option<(usize, Arc<Course>, Job<anyhow::Result<Vec<(String, Written)>>>)>,
    pub said: Option<(String, bool)>,
}
impl Pack {
    pub fn busy(&self) -> bool {
        self.seeking.is_some() || self.writing.is_some()
    }
    fn chosen(&self) -> impl Iterator<Item = &Need> {
        self.found.iter().flat_map(|f| &f.list).zip(&self.on).filter(|x| *x.1).map(|x| x.0)
    }
}

impl Editor {
    fn choice(&mut self) -> Choice {
        self.pack.choice.get_or_insert_with(load_choice).clone()
    }
    pub(super) fn open_pack(&mut self) {
        self.pack.open = true;
        if !self.pack.busy() {
            self.seek_files();
        }
    }
    fn seek_files(&mut self) {
        let (s, data, c) = (self.s.share(), self.data(), self.choice());
        let plugins: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        (self.pack.found, self.pack.said) = (None, None);
        self.pack.seeking = Some(Job::spawn(&self.work.ctx, move || needs::gather(&s, &data, &plugins, s.active_name(), c.sources)));
    }
    fn accept_files(&mut self, n: Needs) {
        // Замену файла игры берём, только если её отметят: она могла остаться от чужого мода. Лица изменённых NPC — нужны.
        self.pack.on = n.list.iter().map(|x| bsa::fits(&x.path) && (!matches!(x.how, How::Over(_)) || x.path.contains("\\facegendata\\"))).collect();
        self.pack.found = Some(n);
    }
    pub(super) fn write_pack(&mut self) {
        let files: Vec<(String, From)> = self.pack.chosen().map(|n| (n.path.clone(), n.from.clone())).collect();
        let (data, me, c) = (self.data(), self.s.active_name().to_string(), self.choice());
        let (n, course) = (files.len(), Arc::new(Course::default()));
        // Список держит прежний архив открытым; после записи он всё равно соберётся заново.
        self.pack.found = None;
        self.pack.said = None;
        let mine = course.clone();
        self.pack.writing = Some((n, course, Job::spawn(&self.work.ctx, move || write_archives(&data, &me, files, &c, &env::config_dir().join("backups"), &mine))));
    }
    fn poll_pack(&mut self, ctx: &egui::Context) {
        if let Some(j) = self.pack.seeking.take() {
            match j.poll() {
                Poll::Wait => self.pack.seeking = Some(j),
                Poll::Ready(Ok(n)) => self.accept_files(n),
                Poll::Ready(Err(e)) => self.pack.said = Some((format!("{e:#}"), true)),
                Poll::Dead => self.pack.said = Some((t!("Поиск файлов прервался, подробности в crash.log").into(), true)),
            }
        }
        if let Some((n, c, j)) = self.pack.writing.take() {
            let said = match j.poll() {
                Poll::Wait => {
                    self.pack.writing = Some((n, c, j));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                Poll::Ready(Ok(v)) => {
                    let t: Vec<String> = v.iter().map(|(n, w)| tf!("{n}: файлов {}, {} (было {})", w.files, size(w.bytes), size(w.plain))).collect();
                    log::info(tf!("упаковано: {}", t.join("; ")));
                    (tf!("Готово и проверено чтением. {}. Отдельные файлы остались на месте", t.join("; ")), false)
                }
                Poll::Ready(Err(e)) => (tf!("Не упаковано: {e:#}"), true),
                Poll::Dead => (t!("Упаковка прервалась, подробности в crash.log").into(), true),
            };
            self.seek_files();
            self.pack.said = Some(said);
        }
    }
    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let data = self.data();
        let mut bad = 0;
        for p in paths {
            let Some(n) = needs::by_hand(&data, &p).filter(|n| bsa::fits(&n.path)) else { bad += 1; continue };
            let Some(f) = &mut self.pack.found else { return };
            match f.list.iter().position(|x| x.path == n.path) {
                Some(i) => self.pack.on[i] = true,
                None => {
                    f.list.push(n);
                    self.pack.on.push(true);
                }
            }
        }
        self.pack.said = (bad > 0).then(|| (tf!("Не добавлено: {bad}. Файл должен лежать в папке внутри Data, а его путь — состоять из латинских букв"), true));
    }
    pub(super) fn pack_window(&mut self, ctx: &egui::Context) {
        self.poll_pack(ctx);
        if !self.pack.open {
            return;
        }
        let was = self.choice();
        let mut c = was.clone();
        let (mut open, mut write, mut again, mut stop, mut add) = (true, false, false, false, None);
        let (dirty, me, busy) = (self.dirty(), self.s.active_name().to_string(), self.pack.busy());
        egui::Window::new(t!("Упаковать мод")).open(&mut open).collapsible(false).default_width(820.0).default_height(560.0).show(ctx, |ui| {
            let p = &mut self.pack;
            ui.label(tf!("Файлы, которые нужны {me} и которых нет в архивах игры и мастеров. Сам плагин остаётся рядом с архивом."));
            if dirty {
                ui.colored_label(ACCENT, t!("Плагин не сохранён: файлы Seq и текстов попадут в архив прежними."));
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.checkbox(&mut c.squeeze, t!("Сжать")).on_hover_text(t!("Звук не сжимается: игра такой не проигрывает"));
                    ui.checkbox(&mut c.apart, t!("Текстуры отдельным архивом")).on_hover_text(needs::archives(&me)[1].as_str());
                    ui.checkbox(&mut c.sources, t!("Исходники скриптов (.psc)"));
                    if ui.button(t!("Добавить файлы…")).on_hover_text(t!("Файлы из папки Data, о которых записи не знают: например, настройки MCM")).clicked() { add = Some(false) }
                    if ui.button(t!("Добавить папку…")).clicked() { add = Some(true) }
                    if ui.button(t!("Собрать список заново")).clicked() { again = true }
                });
            });
            if let Some((t, bad)) = &p.said {
                ui.colored_label(if *bad { ERR } else { OKC }, t);
            }
            if p.seeking.is_some() {
                ui.horizontal(|ui| { ui.spinner(); ui.label(t!("Ищу файлы мода…")) });
            }
            if let Some((n, course, _)) = &p.writing {
                let k = course.done.load(Ordering::Relaxed);
                ui.add(egui::ProgressBar::new(k as f32 / (*n).max(1) as f32).text(if k < *n { tf!("Файлов {k} из {n}") } else { t!("Проверяю чтением…").into() }));
                if ui.button(t!("Остановить")).clicked() { stop = true }
            }
            let Some(f) = &p.found else { return };
            let sum = |tex: bool| f.list.iter().zip(&p.on).filter(|(x, on)| **on && x.path.starts_with("textures\\") == tex).fold((0, 0), |a, (x, _)| (a.0 + 1, a.1 + x.size));
            let (a, b) = (sum(false), sum(true));
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy && a.0 + b.0 > 0, egui::Button::new(RichText::new(t!("Упаковать")).strong())).clicked() { write = true }
                ui.label(tf!("отмечено файлов {}, {}; из них текстур {}, {}", a.0 + b.0, size(a.1 + b.1), b.0, size(b.1)));
                named(ui.add(egui::TextEdit::singleline(&mut p.find).hint_text(t!("Найти в списке")).desired_width(180.0)), t!("Поиск файла мода"));
            });
            for n in &f.notes {
                ui.colored_label(ACCENT, n);
            }
            let over = f.list.iter().filter(|x| matches!(x.how, How::Over(_))).count();
            if over > 0 {
                ui.weak(tf!("Жёлтым — отдельные файлы поверх файлов игры ({over}): отметьте те, что сделаны для этого мода."));
            }
            if !f.missing.is_empty() {
                egui::CollapsingHeader::new(RichText::new(tf!("Не найдено файлов: {}", f.missing.len())).color(ERR)).show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("нет").max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                        for (p, w) in &f.missing {
                            ui.label(p).on_hover_text(w);
                            ui.weak(tf!("    нужен: {w}"));
                        }
                    });
                });
            }
            ui.separator();
            let q = p.find.to_lowercase();
            let rows: Vec<usize> = (0..f.list.len()).filter(|&i| q.is_empty() || f.list[i].path.contains(&q) || f.list[i].why.to_lowercase().contains(&q)).collect();
            ui.horizontal(|ui| {
                if ui.small_button(t!("Отметить видимые")).clicked() { rows.iter().for_each(|&i| p.on[i] = bsa::fits(&f.list[i].path)) }
                if ui.small_button(t!("Снять с видимых")).clicked() { rows.iter().for_each(|&i| p.on[i] = false) }
            });
            let row = ui.spacing().interact_size.y;
            let on = &mut p.on;
            egui::ScrollArea::vertical().id_salt("файлы").auto_shrink(false).show_rows(ui, row, rows.len(), |ui, r| {
                for &i in &rows[r] {
                    let x = &f.list[i];
                    ui.horizontal(|ui| {
                        let fits = bsa::fits(&x.path);
                        named(ui.add_enabled(fits, egui::Checkbox::without_text(&mut on[i])), &tf!("Взять {}", x.path)).on_disabled_hover_text(t!("Путь не из латинских букв: в архиве игра его не найдёт"));
                        let (color, tip) = match &x.how {
                            How::Loose => (None, t!("Отдельный файл в Data").to_string()),
                            How::Over(a) => (Some(ACCENT), tf!("Заменяет файл из {a}")),
                            How::Inside(a) => (None, tf!("Есть только в прежнем архиве {a}")),
                        };
                        let t = RichText::new(&x.path);
                        ui.add_sized([470.0, row], egui::Label::new(match color { Some(c) => t.color(c), None => t }).truncate()).on_hover_text(tip);
                        ui.add_sized([70.0, row], egui::Label::new(size(x.size)));
                        ui.add(egui::Label::new(RichText::new(&x.why).weak()).truncate());
                    });
                }
            });
        });
        self.pack.open = open;
        if c != was {
            let more = c.sources != was.sources;
            self.pack.choice = Some(c.clone());
            let r = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(choice_file(), ron::to_string(&c).unwrap()));
            if let Err(e) = r { self.say(tf!("Настройки упаковки не записались: {e}"), true) }
            again |= more;
        }
        if stop {
            if let Some((_, c, _)) = &self.pack.writing { c.stop.store(true, Ordering::Relaxed) }
        }
        if let Some(folder) = add {
            let d = rfd::FileDialog::new().set_directory(self.data());
            let v = if folder {
                let mut v = vec![];
                let mut todo: Vec<PathBuf> = d.pick_folder().into_iter().collect();
                while let Some(d) = todo.pop() {
                    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                        if e.path().is_dir() { todo.push(e.path()) } else { v.push(e.path()) }
                    }
                }
                v
            } else {
                d.pick_files().unwrap_or_default()
            };
            self.add_files(v);
        }
        if again { self.seek_files() }
        if write { self.write_pack() }
    }
}
