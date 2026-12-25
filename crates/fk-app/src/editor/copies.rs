//! Окно «Резервные копии»: что сохранено, вернуть прежний файл, убрать старое.
use super::*;
use fk_core::backups::{self, Keep, Spare};
use fk_core::log;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Настройки хранения в файле.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Policy {
    pub last: usize,
    pub all_days: u64,
    pub daily: u64,
    /// Убирать старое после каждого сохранения.
    pub auto: bool,
}
impl Default for Policy {
    fn default() -> Policy {
        let k = Keep::default();
        Policy { last: k.last, all_days: k.all_days, daily: k.daily, auto: false }
    }
}
impl Policy {
    fn keep(&self) -> Keep {
        Keep { last: self.last, all_days: self.all_days, daily: self.daily }
    }
    fn file() -> PathBuf {
        env::config_dir().join("backups.ron")
    }
    fn load() -> Policy {
        std::fs::read_to_string(Policy::file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default()
    }
}
#[derive(Default)]
pub struct Copies {
    pub open: bool,
    pub policy: Option<Policy>,
    all: Option<Vec<Spare>>,
    /// Ждём подтверждения: убрать столько-то копий.
    sure: bool,
    pub find: String,
}
impl Copies {
    pub fn opened() -> Copies {
        Copies { open: true, ..Default::default() }
    }
}
/// Столько старых копий — уже повод о них напомнить.
const MUCH: u64 = 1 << 30;

fn folder() -> PathBuf {
    env::config_dir().join("backups")
}
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
pub fn size(b: u64) -> String {
    match b {
        0..=1023 => tf!("{b} Б"),
        1024..=1_048_575 => tf!("{} КБ", b / 1024),
        1_048_576..=1_073_741_823 => tf!("{:.1} МБ", b as f64 / 1_048_576.0),
        _ => tf!("{:.1} ГБ", b as f64 / 1_073_741_824.0),
    }
}

impl Editor {
    fn policy(&mut self) -> Policy {
        self.copies.policy.get_or_insert_with(Policy::load).clone()
    }
    /// После сохранения: убрать старое, если просили, или напомнить о нём.
    pub(super) fn after_save(&mut self) {
        let p = self.policy();
        self.copies.all = None;
        // Папка может быть большой: окно её чтения не ждёт.
        std::thread::spawn(move || {
            let all = backups::list(&folder());
            let go: Vec<Spare> = backups::stale(&all, &p.keep(), now()).into_iter().cloned().collect();
            if p.auto {
                let (n, b, bad) = backups::clean(&go);
                if n > 0 { log::info(tf!("убрано старых копий: {n}, {}", size(b))) }
                bad.iter().for_each(log::warn);
            } else if go.iter().map(|s| s.size).sum::<u64>() > MUCH {
                log::info(tf!("старых копий на {}: «Файл → Резервные копии…»", size(go.iter().map(|s| s.size).sum())));
            }
        });
    }
    /// Куда вернуть этот файл; `None` — место неизвестно.
    fn home_of(&self, s: &Spare) -> Option<PathBuf> {
        if s.file.contains('~') {
            return self.face_home(&s.file);
        }
        let data = self.data();
        let name = s.file.to_lowercase();
        let ext = name.rsplit_once('.')?.1.to_string();
        Some(match ext.as_str() {
            "esp" | "esm" | "esl" | "bsa" => data.join(&s.file),
            "seq" => env::subdir(&data, "Seq").join(&s.file),
            "strings" | "dlstrings" | "ilstrings" => env::subdir(&data, "Strings").join(&s.file),
            "pex" => env::subdir(&data, "Scripts").join(&s.file),
            "psc" => {
                let dirs = env::source_dirs(&data);
                dirs.iter().map(|d| d.join(&s.file)).find(|p| p.exists()).unwrap_or_else(|| dirs[0].join(&s.file))
            }
            _ => return None,
        })
    }
    pub(super) fn copies_window(&mut self, ctx: &egui::Context) {
        if !self.copies.open {
            return;
        }
        let was = self.policy();
        let mut p = was.clone();
        let all = self.copies.all.get_or_insert_with(|| backups::list(&folder())).clone();
        let go: Vec<Spare> = backups::stale(&all, &p.keep(), now()).into_iter().cloned().collect();
        let (mut open, mut back, mut clean) = (true, None, false);
        let me = self.s.active_name().to_lowercase();
        let dirty = self.dirty();
        egui::Window::new(t!("Резервные копии")).open(&mut open).collapsible(false).default_width(640.0).default_height(480.0).show(ctx, |ui| {
            let total: u64 = all.iter().map(|s| s.size).sum();
            ui.label(tf!("Копий: {}, вместе {}. Папка: {}", all.len(), size(total), folder().display()));
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Хранить всё за"));
                named(ui.add(egui::DragValue::new(&mut p.all_days).range(0..=365).suffix(t!(" дн."))), t!("Хранить всё, дней"));
                ui.label(t!("потом по одной в день ещё"));
                named(ui.add(egui::DragValue::new(&mut p.daily).range(0..=3650).suffix(t!(" дн."))), t!("По одной в день, дней"));
                ui.label(t!("и не меньше"));
                named(ui.add(egui::DragValue::new(&mut p.last).range(1..=1000)), t!("Последних копий"));
                ui.label(t!("последних каждого файла"));
            });
            ui.weak(t!("Самая первая копия файла — каким он был до ForgeKit — остаётся всегда."));
            ui.checkbox(&mut p.auto, t!("Убирать старые после каждого сохранения"));
            ui.horizontal(|ui| {
                let b: u64 = go.iter().map(|s| s.size).sum();
                if !self.copies.sure {
                    if ui.add_enabled(!go.is_empty(), egui::Button::new(tf!("Убрать старые: {} ({})", go.len(), size(b)))).on_hover_text(t!("Удаляются с диска насовсем")).clicked() {
                        self.copies.sure = true;
                    }
                } else {
                    ui.colored_label(ERR, tf!("Удалить с диска {} копий?", go.len()));
                    if ui.button(t!("Удалить")).clicked() { clean = true }
                    if ui.button(t!("Оставить")).clicked() { self.copies.sure = false }
                }
                if ui.button(t!("Обновить")).clicked() { self.copies.all = None }
                named(ui.add(egui::TextEdit::singleline(&mut self.copies.find).hint_text(t!("Файл")).desired_width(160.0)), t!("Поиск копии"));
            });
            ui.separator();
            let f = self.copies.find.to_lowercase();
            let list: Vec<&Spare> = all.iter().filter(|s| s.file.to_lowercase().contains(&f)).collect();
            let row = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row, list.len(), |ui, rows| {
                for s in &list[rows] {
                    ui.horizontal(|ui| {
                        let mine = s.file.to_lowercase() == me;
                        let old = go.contains(s);
                        ui.add_sized([250.0, row], egui::Label::new(if old { RichText::new(&s.file).weak() } else { RichText::new(&s.file) }).truncate());
                        ui.add_sized([150.0, row], egui::Label::new(crate::ago(UNIX_EPOCH + std::time::Duration::from_secs(s.time)))).on_hover_text(tf!("{} по Гринвичу", env::utc_stamp(s.time)));
                        ui.add_sized([80.0, row], egui::Label::new(size(s.size)));
                        if s.rescue {
                            ui.weak(t!("правки после сбоя"));
                        } else if ui.add_enabled(!(mine && dirty), egui::Button::new(t!("Вернуть"))).on_hover_text(if mine { t!("Плагин откроется заново. Нынешний файл тоже станет копией") } else { t!("Нынешний файл тоже станет копией") }).on_disabled_hover_text(t!("Сначала сохраните или отмените правки")).clicked() {
                            back = Some((*s).clone());
                        }
                    });
                }
            });
        });
        self.copies.open = open;
        if p != was {
            self.copies.policy = Some(p.clone());
            self.copies.sure = false;
            let r = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(Policy::file(), ron::to_string(&p).unwrap()));
            if let Err(e) = r { self.say(tf!("Настройки копий не записались: {e}"), true) }
        }
        if clean {
            let (n, b, bad) = backups::clean(&go);
            (self.copies.all, self.copies.sure) = (None, false);
            self.say(if bad.is_empty() { tf!("Убрано копий: {n}, освобождено {}", size(b)) } else { tf!("Убрано копий: {n}. Не вышло: {}", bad.join("; ")) }, !bad.is_empty());
        }
        if let Some(s) = back {
            let mine = s.file.to_lowercase() == me;
            let r = self.home_of(&s).ok_or_else(|| anyhow::anyhow!(tf!("не знаю, где лежал {}: скопируйте его из папки копий", s.file))).and_then(|to| backups::restore(&s, &to, &folder(), now()).map(|_| to));
            self.copies.all = None;
            if self.done(r, |to| Some(tf!("Возвращён {}", to.display()))).is_some() && mine {
                self.leave = true;
            }
        }
    }
}
