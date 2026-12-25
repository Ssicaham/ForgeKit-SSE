//! Окно «Лица NPC (FaceGen)»: каким NPC нужен готовый файл головы, чего нет, создание файлов.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::face::{self, Face};
use fk_core::{log, plugin::write_atomic};
use fk_model::assets::Assets;
use fk_model::facegen::{apart, pack, Shop};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Файлов нет: в игре лицо будет тёмным или чужим.
    Lost,
    /// Файл сделан по другой записи.
    Old,
    Ready,
}
pub struct Row {
    pub key: Key,
    pub name: String,
    pub face: Face,
    pub state: State,
    pub notes: Vec<String>,
}
#[derive(Default)]
struct Course {
    done: AtomicUsize,
    stop: AtomicBool,
}
type Made = Vec<(Key, Result<Vec<String>, String>)>;
#[derive(Default)]
pub struct Faces {
    pub open: bool,
    pub rows: Option<Vec<Row>>,
    pub on: HashSet<Key>,
    /// Правка, для которой составлен список.
    seen: u64,
    looking: Option<(u64, Job<Vec<Row>>)>,
    making: Option<(usize, Arc<Course>, Job<Made>)>,
    pub said: Option<(String, bool)>,
}
impl Faces {
    pub fn busy(&self) -> bool {
        self.looking.is_some() || self.making.is_some()
    }
}

fn look(s: &Session, data: &Path, plugins: &[String]) -> Vec<Row> {
    let a = Assets::open(data, plugins);
    let shop = Shop::new(&a);
    face::needed(s).into_par_iter().map(|(key, face)| {
        let file = a.read(&face.model()).ok().flatten();
        let tint = a.find(&face.tint()).is_some();
        let (state, notes) = match (shop.head(&face), file) {
            (Err(e), f) => (if f.is_some() { State::Ready } else { State::Lost }, vec![format!("{e:#}")]),
            (Ok(b), Some(f)) if tint => (if apart(&f, &b.nif).is_some_and(|d| d < 0.1) { State::Ready } else { State::Old }, b.notes),
            (Ok(b), _) => (State::Lost, b.notes),
        };
        Row { key, name: s.describe(key), face, state, notes }
    }).collect()
}
/// Записать голову и окраску. Прежние файлы сначала копируются.
fn write(data: &Path, spare: &Path, time: &str, f: &Face, shop: &Shop) -> anyhow::Result<Vec<String>> {
    let b = shop.head(f)?;
    let (dots, more) = shop.skin(f);
    for (path, kind, body) in [(f.model(), "facegeom", b.nif), (f.tint(), "facetint", pack(dots))] {
        let to = path.split('\\').fold(data.to_path_buf(), |p, x| env::subdir(&p, x));
        if to.is_file() {
            std::fs::create_dir_all(spare)?;
            // В имени копии — чьё это лицо: одинаковые номера бывают у разных плагинов.
            std::fs::copy(&to, spare.join(format!("{kind}~{}~{}.{time}.bak", f.plugin, path.rsplit_once('\\').unwrap().1)))?;
        }
        std::fs::create_dir_all(to.parent().unwrap())?;
        write_atomic(&to, &body)?;
    }
    Ok(b.notes.into_iter().chain(more).collect())
}

impl Editor {
    fn plugin_names(&self) -> Vec<String> {
        self.s.base.plugins.iter().map(|p| p.name.clone()).collect()
    }
    pub(super) fn open_faces(&mut self) {
        self.faces.open = true;
        self.faces.said = None;
        self.list_faces();
    }
    fn list_faces(&mut self) {
        if self.faces.busy() {
            return;
        }
        let (s, data, names) = (self.s.share(), self.data(), self.plugin_names());
        self.faces.looking = Some((self.s.revision, Job::spawn(&self.work.ctx, move || look(&s, &data, &names))));
    }
    /// Создать файлы для этих NPC.
    pub(super) fn make_faces(&mut self, list: Vec<(Key, Face)>) {
        if list.is_empty() || self.faces.busy() {
            return;
        }
        let (data, names, course) = (self.data(), self.plugin_names(), Arc::new(Course::default()));
        let (n, mine) = (list.len(), course.clone());
        self.faces.said = None;
        self.faces.making = Some((n, course, Job::spawn(&self.work.ctx, move || {
            let a = Assets::open(&data, &names);
            let shop = Shop::new(&a);
            let time = env::utc_stamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            let spare = env::config_dir().join("backups");
            list.into_par_iter().filter(|_| !mine.stop.load(Ordering::Relaxed)).map(|(k, f)| {
                let r = write(&data, &spare, &time, &f, &shop).map_err(|e| format!("{e:#}"));
                mine.done.fetch_add(1, Ordering::Relaxed);
                (k, r)
            }).collect()
        })));
    }
    /// Ctrl+F4, как в CK: лица выбранных NPC.
    pub(super) fn make_selected_faces(&mut self) {
        let keys: Vec<Key> = self.selected().into_iter().filter(|k| self.s.sig_of(*k) == Some(*b"NPC_")).collect();
        self.open_faces();
        if keys.is_empty() {
            return;
        }
        let list: Vec<(Key, Face)> = keys.iter().filter_map(|k| Some((*k, face::face(&self.s, *k).filter(|f| !f.borrowed)?))).collect();
        if list.is_empty() {
            self.faces.said = Some((t!("Выбранным NPC своё лицо не нужно: у них голова без FaceGen или внешность шаблона").into(), true));
            return;
        }
        self.faces.looking = None;
        self.make_faces(list);
    }
    fn poll_faces(&mut self, ctx: &egui::Context) {
        if let Some((at, j)) = self.faces.looking.take() {
            match j.poll() {
                Poll::Wait => self.faces.looking = Some((at, j)),
                Poll::Ready(v) => {
                    self.faces.on = v.iter().filter(|r| r.state != State::Ready).map(|r| r.key).collect();
                    (self.faces.rows, self.faces.seen) = (Some(v), at);
                }
                Poll::Dead => self.faces.said = Some((t!("Проверка лиц прервалась, подробности в crash.log").into(), true)),
            }
        }
        if let Some((n, c, j)) = self.faces.making.take() {
            match j.poll() {
                Poll::Wait => {
                    self.faces.making = Some((n, c, j));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Poll::Ready(v) => {
                    let bad: Vec<String> = v.iter().filter_map(|(k, r)| r.as_ref().err().map(|e| format!("{}: {e}", self.s.describe(*k)))).collect();
                    let notes: Vec<String> = v.iter().filter_map(|(k, r)| r.as_ref().ok().filter(|n| !n.is_empty()).map(|n| format!("{}: {}", self.s.describe(*k), n.join("; ")))).collect();
                    bad.iter().chain(&notes).for_each(log::warn);
                    let ok = v.len() - bad.len();
                    log::info(tf!("лица NPC: создано {ok}, не вышло {}", bad.len()));
                    let mut t = tf!("Создано лиц: {ok}");
                    if !bad.is_empty() { t += &tf!(". Не вышло: {}", bad.iter().take(5).cloned().collect::<Vec<_>>().join("; ")) }
                    if !notes.is_empty() { t += &tf!(". Замечания: {}", notes.iter().take(5).cloned().collect::<Vec<_>>().join("; ")) }
                    self.faces.said = Some((t, !bad.is_empty()));
                    self.preview.again += 1;
                    self.list_faces();
                }
                Poll::Dead => self.faces.said = Some((t!("Создание лиц прервалось, подробности в crash.log").into(), true)),
            }
        }
    }
    pub(super) fn faces_window(&mut self, ctx: &egui::Context) {
        self.poll_faces(ctx);
        if !self.faces.open {
            return;
        }
        let (mut open, mut make, mut again, mut stop, mut show) = (true, false, false, false, None);
        let (rev, busy) = (self.s.revision, self.faces.busy());
        egui::Window::new(t!("Лица NPC (FaceGen)")).open(&mut open).collapsible(false).default_width(640.0).default_height(460.0).show(ctx, |ui| {
            let f = &mut self.faces;
            ui.label(t!("Игра берёт голову NPC из готовых файлов. Без них у нового или изменённого NPC лицо тёмное."));
            if let Some((t, bad)) = &f.said {
                ui.colored_label(if *bad { ERR } else { OKC }, t);
            }
            if f.looking.is_some() {
                ui.horizontal(|ui| { ui.spinner(); ui.label(t!("Сверяю файлы с записями…")) });
            }
            if let Some((n, c, _)) = &f.making {
                let k = c.done.load(Ordering::Relaxed);
                ui.add(egui::ProgressBar::new(k as f32 / (*n).max(1) as f32).text(tf!("Лиц {k} из {n}")));
                if ui.button(t!("Остановить")).clicked() { stop = true }
            }
            let Some(rows) = &f.rows else { return };
            if rows.is_empty() {
                ui.weak(t!("В активном плагине нет NPC, которым нужно своё лицо."));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy && !f.on.is_empty(), egui::Button::new(RichText::new(tf!("Создать отмеченные: {}", f.on.len())).strong())).on_hover_text(t!("Прежние файлы попадут в резервные копии")).clicked() { make = true }
                if ui.add_enabled(!busy, egui::Button::new(if f.seen == rev { t!("Обновить") } else { t!("Обновить: записи изменились") })).clicked() { again = true }
                if ui.button(t!("Отметить все")).clicked() { f.on = rows.iter().map(|r| r.key).collect() }
                if ui.button(t!("Снять все")).clicked() { f.on.clear() }
            });
            ui.separator();
            let h = ui.spacing().interact_size.y;
            let on = &mut f.on;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, rows.len(), |ui, range| {
                for r in &rows[range] {
                    ui.horizontal(|ui| {
                        let mut x = on.contains(&r.key);
                        if named(ui.checkbox(&mut x, ""), &tf!("Лицо {}", r.name)).changed() {
                            if x { on.insert(r.key); } else { on.remove(&r.key); }
                        }
                        let (t, c) = match r.state { State::Lost => (t!("нет файлов"), ERR), State::Old => (t!("не по записи"), ACCENT), State::Ready => (t!("готово"), OKC) };
                        ui.add_sized([110.0, h], egui::Label::new(RichText::new(t).color(c)));
                        if ui.link(&r.name).clicked() { show = Some(r.key) }
                        if !r.notes.is_empty() { ui.colored_label(ACCENT, t!("замечания")).on_hover_text(r.notes.join("\n")); }
                    });
                }
            });
        });
        self.faces.open = open;
        if stop {
            if let Some((_, c, _)) = &self.faces.making { c.stop.store(true, Ordering::Relaxed) }
        }
        if let Some(k) = show { self.open(k) }
        if again { self.list_faces() }
        if make {
            let on = self.faces.on.clone();
            // Лицо берётся из записи сейчас, а не когда составлялся список.
            let list = face::needed(&self.s).into_iter().filter(|x| on.contains(&x.0)).collect();
            self.make_faces(list);
        }
    }
    /// Куда вернуть копию лица.
    pub(super) fn face_home(&self, file: &str) -> Option<PathBuf> {
        let mut p = file.split('~');
        let (kind, plugin, name) = (p.next()?, p.next()?, p.next()?);
        let top = match kind { "facegeom" => "meshes", "facetint" => "textures", _ => return None };
        Some([top, "actors", "character", "facegendata", kind, plugin, name].iter().fold(self.data(), |p, x| env::subdir(&p, x)))
    }
}
