//! Стартовый экран: папка Data, выбор плагинов и активного файла.
use crate::{ago, named, Opened, ACCENT, ERR};
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use fk_core::env::{self, Found};
use fk_core::recovery;
use fk_core::session::{is_official, ActiveSpec, Session};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

/// Правки, оставшиеся после сбоя.
#[derive(Clone)]
struct Left {
    path: PathBuf,
    name: String,
    data: PathBuf,
    text: Result<String, String>,
}

#[derive(Clone)]
pub struct Start {
    left: Vec<Left>,
    data: String,
    lang: String,
    found: Vec<Found>,
    /// `None` — создаётся новый плагин.
    active: Option<String>,
    new_name: String,
    new_light: bool,
    new_171: bool,
    filter: String,
    pub error: Option<String>,
    autoload: bool,
}

fn cfg_path() -> PathBuf {
    env::config_dir().join("settings.txt")
}

fn leftovers() -> Vec<Left> {
    recovery::list(&crate::editor::work::recovery_dir())
        .into_iter()
        .map(|(path, r)| match r {
            Ok(p) => {
                let mut what = vec![];
                if p.plugin.is_some() {
                    what.push(t!("плагин").to_string());
                }
                if !p.scripts.is_empty() {
                    what.push(tf!("скриптов: {}", p.scripts.len()));
                }
                Left { path, text: Ok(format!("{} ({})", ago(p.time), what.join(", "))), name: p.name, data: p.data }
            }
            Err(e) => Left { name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), path, data: PathBuf::new(), text: Err(format!("{e:#}")) },
        })
        .collect()
}
/// Открыть копию, оставшуюся после сбоя.
fn restore(path: &std::path::Path) -> anyhow::Result<Opened> {
    let slot = recovery::Slot::claim(path).ok_or_else(|| anyhow::anyhow!(t!("эту копию уже открыла другая программа")))?;
    let mut p = recovery::read(path)?;
    fk_core::strings::set_legacy_cyrillic(p.lang == "russian");
    let file = p.data.join(&p.name);
    let spec = if file.exists() { ActiveSpec::Existing(p.name.clone()) } else { ActiveSpec::New { name: p.name.clone(), light: false, version: 1.7 } };
    let unsaved = p.recovered();
    let mut s = Session::load_with(&p.data, &p.order, spec, &p.lang, unsaved)?;
    let now = std::fs::metadata(&file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    if now != p.stamp {
        s.warnings.push(tf!("файл {} изменился после сбоя: при сохранении программа спросит, чью версию оставить", p.name));
    }
    Ok(Opened { session: s, lang: p.lang, recovered: Some((slot, p.scripts, p.time)) })
}

impl Start {
    pub fn new(data: Option<String>, active: Option<String>, new: Option<String>) -> Start {
        let cfg = std::fs::read_to_string(cfg_path()).unwrap_or_default();
        let get = |k: &str| cfg.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=').map(String::from));
        let autoload = data.is_some() && (active.is_some() || new.is_some());
        let data = data
            .or_else(|| get("data").filter(|d| PathBuf::from(d).is_dir()))
            .or_else(|| env::guess_data().map(|p| p.display().to_string()))
            .unwrap_or_default();
        let left = leftovers();
        // Сначала пользователь решает, что делать с прежними правками.
        let autoload = autoload && !left.iter().any(|l| l.text.is_ok() && active.as_ref().or(new.as_ref()).is_some_and(|n| n.eq_ignore_ascii_case(&l.name)));
        let mut s = Start {
            left,
            data,
            lang: get("lang").unwrap_or_else(|| if fk_lang::english() { "english" } else { "russian" }.into()),
            found: vec![],
            active: active.or_else(|| if new.is_some() { None } else { get("active") }),
            new_name: new.unwrap_or_else(|| "MyMod.esp".into()),
            new_light: true,
            new_171: false,
            filter: String::new(),
            error: None,
            autoload,
        };
        s.scan();
        s
    }

    fn scan(&mut self) {
        self.error = None;
        self.found.clear();
        if self.data.is_empty() {
            return;
        }
        let mut p = PathBuf::from(self.data.trim());
        // Часто указывают корень игры, а не Data.
        if !p.ends_with("Data") && p.join("Data").is_dir() {
            p = p.join("Data");
            self.data = p.display().to_string();
        }
        match env::discover(&p, env::plugins_txt().as_deref()) {
            Ok(f) => self.found = f,
            Err(e) => self.error = Some(tf!("Не удалось прочитать папку: {e}")),
        }
        if self.active.as_ref().is_some_and(|a| !self.found.iter().any(|f| f.name == *a && f.error.is_none())) {
            self.active = None;
        }
    }

    fn spawn(ctx: &egui::Context, f: impl FnOnce() -> anyhow::Result<Opened> + Send + 'static) -> Receiver<Result<Opened, String>> {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f().map_err(|e| {
                let e = format!("{e:#}");
                fk_core::log::error(&e);
                e
            }));
            ctx.request_repaint();
        });
        rx
    }
    /// Копии, оставшиеся после сбоя: восстановить или убрать.
    fn left_ui(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        if self.left.is_empty() {
            return None;
        }
        let (mut open, mut hide) = (None, None);
        egui::Frame::group(ui.style()).stroke(egui::Stroke::new(1.0, ACCENT)).show(ui, |ui| {
            ui.colored_label(ACCENT, t!("Прошлый сеанс закончился сбоем. Остались несохранённые правки:"));
            for (i, l) in self.left.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.strong(&l.name).on_hover_text(l.data.display().to_string());
                    match &l.text {
                        Ok(t) => {
                            ui.label(t);
                            if ui.button(t!("Восстановить")).clicked() {
                                open = Some(l.path.clone());
                            }
                        }
                        Err(e) => {
                            ui.colored_label(ERR, e);
                        }
                    }
                    if ui.button(t!("Убрать")).on_hover_text(t!("Копия переместится в папку backups")).clicked() {
                        hide = Some(i);
                    }
                });
            }
        });
        ui.add_space(6.0);
        if let Some(i) = hide {
            let l = &self.left[i];
            let to = env::config_dir().join("backups");
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let r = std::fs::create_dir_all(&to).and_then(|_| std::fs::rename(&l.path, to.join(format!("{}.{}.fkrec", l.name, env::utc_stamp(secs)))));
            match r {
                Ok(()) => drop(self.left.remove(i)),
                Err(e) => self.error = Some(tf!("Не удалось убрать копию: {e}")),
            }
        }
        open
    }

    fn load(&mut self, ctx: &egui::Context) -> Option<Receiver<Result<Opened, String>>> {
        let mut pick: Vec<String> = self.found.iter().filter(|f| f.enabled).map(|f| f.name.clone()).collect();
        pick.extend(self.active.clone());
        let order = match env::with_masters(&self.found, &pick) {
            Ok(o) => o,
            Err(e) => {
                self.error = Some(tf!("{e}. Снимите отметку с этого плагина или установите недостающий файл."));
                return None;
            }
        };
        let _ = std::fs::create_dir_all(env::config_dir());
        let _ = std::fs::write(cfg_path(), format!("data={}\nlang={}\nactive={}\n", self.data, self.lang, self.active.clone().unwrap_or_default()));
        fk_core::strings::set_legacy_cyrillic(self.lang == "russian");
        let spec = match &self.active {
            Some(a) => ActiveSpec::Existing(a.clone()),
            None => ActiveSpec::New { name: self.new_name.clone(), light: self.new_light, version: if self.new_171 { 1.71 } else { 1.7 } },
        };
        let (data, lang) = (PathBuf::from(&self.data), self.lang.clone());
        Some(Self::spawn(ctx, move || Ok(Opened { session: Session::load(&data, &order, spec, &lang)?, lang, recovered: None })))
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<Receiver<Result<Opened, String>>> {
        if std::mem::take(&mut self.autoload) {
            return self.load(&ui.ctx().clone());
        }
        let mut go = false;
        let mut left = None;
        egui::Panel::bottom("start_bottom").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let n = self.found.iter().filter(|f| f.enabled).count();
                let ok = !self.data.is_empty();
                if ui.add_enabled(ok, egui::Button::new(egui::RichText::new(t!("Загрузить")).strong().size(16.0)).min_size([140.0, 30.0].into())).clicked() {
                    go = true;
                }
                ui.label(tf!("Отмечено плагинов: {n}. Мастер-файлы добавятся сами."));
            });
            if let Some(e) = &self.error {
                ui.colored_label(ERR, e);
            }
            ui.add_space(6.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("ForgeKit").color(ACCENT));
                ui.weak(t!("редактор плагинов Skyrim Special Edition"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let was = fk_lang::lang();
                    let mut l = was;
                    crate::language_box(ui, &mut l);
                    if l != was {
                        fk_lang::set(l);
                        if let Err(e) = env::save_language(l) {
                            self.error = Some(e.to_string());
                        }
                        // Сообщения о плагинах написаны на прежнем языке.
                        self.scan();
                    }
                });
            });
            ui.add_space(6.0);
            left = self.left_ui(ui);
            ui.horizontal(|ui| {
                ui.label(t!("Папка Data:"));
                let w = (ui.available_width() - 330.0).max(200.0);
                if ui.add(egui::TextEdit::singleline(&mut self.data).desired_width(w).hint_text(r"C:\…\Skyrim Special Edition\Data")).lost_focus() {
                    self.scan();
                }
                if ui.button(t!("Обзор…")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title(t!("Папка Data игры")).pick_folder() {
                        self.data = p.display().to_string();
                        self.scan();
                    }
                }
                let name = ui.label(t!("Язык текстов:")).id;
                let r = egui::ComboBox::from_id_salt("lang").selected_text(&self.lang).show_ui(ui, |ui| {
                    for l in env::LANGS {
                        ui.selectable_value(&mut self.lang, l.to_string(), *l);
                    }
                });
                r.response.labelled_by(name);
            });
            ui.separator();
            ui.label(egui::RichText::new(t!("Активный плагин — в него сохраняются все изменения")).strong());
            ui.horizontal(|ui| {
                let new = ui.radio(self.active.is_none(), t!("Новый:"));
                if new.clicked() {
                    self.active = None;
                }
                ui.add_enabled_ui(self.active.is_none(), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_name).desired_width(200.0)).labelled_by(new.id);
                    ui.checkbox(&mut self.new_light, t!("лёгкий (ESL)")).on_hover_text(t!("Не занимает место среди 254 обычных плагинов. До 2048 новых записей."));
                    ui.checkbox(&mut self.new_171, t!("формат 1.71")).on_hover_text(t!("До 4096 записей в лёгком плагине. Нужна игра 1.6.1130 или новее (или мод Backported ESL Support)."));
                });
            });
            if let Some(a) = &self.active {
                ui.colored_label(ACCENT, tf!("Выбран существующий: {a}"));
            } else {
                ui.weak(t!("Или выберите существующий плагин кружком в столбце «Активный»."));
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t!("Фильтр плагинов")).desired_width(220.0));
                if ui.button(t!("Как в игре")).on_hover_text(t!("Отметки из plugins.txt")).clicked() {
                    self.scan();
                }
                if ui.button(t!("Отметить все")).clicked() {
                    self.found.iter_mut().for_each(|f| f.enabled = f.error.is_none());
                }
                if ui.button(t!("Снять все")).clicked() {
                    self.found.iter_mut().for_each(|f| f.enabled = false);
                }
            });
            ui.add_space(4.0);
            let q = self.filter.to_lowercase();
            let vis: Vec<usize> = (0..self.found.len()).filter(|&i| self.found[i].name.to_lowercase().contains(&q)).collect();
            if vis.is_empty() {
                ui.weak(t!("Плагинов нет. Проверьте путь к папке Data."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .column(Column::exact(70.0))
                .column(Column::exact(80.0))
                .column(Column::initial(380.0).clip(true).resizable(true))
                .column(Column::exact(80.0))
                .column(Column::remainder().clip(true))
                .header(22.0, |mut h| {
                    for t in [t!("Загрузить"), t!("Активный"), t!("Плагин"), t!("Тип"), t!("Мастера")] {
                        h.col(|ui| {
                            ui.strong(t);
                        });
                    }
                })
                .body(|b| {
                    b.rows(22.0, vis.len(), |mut r| {
                        let f = &mut self.found[vis[r.index()]];
                        let bad = f.error.clone();
                        r.col(|ui| {
                            named(ui.add_enabled(bad.is_none(), egui::Checkbox::without_text(&mut f.enabled)), &tf!("Загружать {}", f.name));
                        });
                        r.col(|ui| {
                            if !is_official(&f.name) && bad.is_none() {
                                let on = self.active.as_deref() == Some(&f.name);
                                if named(ui.radio(on, ""), &tf!("Править {}", f.name)).clicked() {
                                    self.active = Some(f.name.clone());
                                }
                            }
                        });
                        r.col(|ui| {
                            ui.label(&f.name);
                        });
                        r.col(|ui| {
                            ui.weak(match (f.esm, f.light) {
                                (true, true) => "ESM · ESL",
                                (true, false) => "ESM",
                                (false, true) => "ESP · ESL",
                                _ => "ESP",
                            });
                        });
                        r.col(|ui| match &bad {
                            Some(e) => {
                                ui.colored_label(ERR, e);
                            }
                            None => {
                                ui.weak(f.masters.join(", "));
                            }
                        });
                    });
                });
        });
        if let Some(p) = left {
            return Some(Self::spawn(ui.ctx(), move || restore(&p)));
        }
        if go {
            return self.load(&ui.ctx().clone());
        }
        None
    }
}
