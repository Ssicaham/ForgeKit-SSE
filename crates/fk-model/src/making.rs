//! Готовые файлы мода: лица NPC, дальняя земля, архив. Одно и то же делают окно и командная строка.
use crate::assets::Assets;
use crate::facegen::{pack, Shop};
use crate::lodgen::{Means, Picture, Plan, Shelf};
use crate::needs;
use fk_core::bsa::{self, From, Written};
use fk_core::env;
use fk_core::face::Face;
use fk_core::plugin::write_atomic;
use fk_core::session::{Key, Session};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const LEVELS: [i32; 4] = [4, 8, 16, 32];

/// Ход долгой работы и просьба остановиться.
#[derive(Default)]
pub struct Course {
    pub done: AtomicUsize,
    pub all: AtomicUsize,
    pub stop: AtomicBool,
    pub what: Mutex<String>,
}
/// Время для имён резервных копий.
pub fn stamp() -> String {
    env::utc_stamp(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

/// Что класть в архив и как.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Choice {
    /// Сжимать всё, кроме звука.
    pub squeeze: bool,
    /// Текстуры в отдельный архив «Имя - Textures.bsa».
    pub apart: bool,
    /// Брать исходники скриптов.
    pub sources: bool,
}
impl Default for Choice {
    fn default() -> Choice {
        Choice { squeeze: true, apart: true, sources: false }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct Order {
    pub world: Option<Key>,
    /// Только плитки, где активный плагин что-то менял.
    pub mine: bool,
    pub levels: [bool; 4],
    pub land: bool,
    pub things: bool,
    pub trees: bool,
}
impl Default for Order {
    fn default() -> Order {
        Order { world: None, mine: true, levels: [true; 4], land: true, things: true, trees: true }
    }
}
#[derive(Default, Debug, Clone)]
pub struct Outcome {
    pub files: usize,
    pub bytes: u64,
    pub notes: Vec<String>,
    /// Куда убраны прежние файлы.
    pub spare: Option<PathBuf>,
    pub stopped: bool,
}
/// Записать голову и окраску. Прежние файлы сначала копируются.
pub fn write_face(data: &Path, spare: &Path, time: &str, f: &Face, shop: &Shop) -> anyhow::Result<Vec<String>> {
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

/// Записать архивы мода. Прежние сначала копируются в папку резервных копий.
pub fn write_archives(data: &Path, plugin: &str, files: Vec<(String, From)>, c: &Choice, spare: &Path, course: &Course) -> anyhow::Result<Vec<(String, Written)>> {
    let names = needs::archives(plugin);
    let (skin, body): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| c.apart && f.0.starts_with("textures\\"));
    let time = stamp();
    // Архив текстур игра подключает и без основного, но прежний лишний архив оставлять нельзя: его файлы уже в новом.
    let parts: Vec<(PathBuf, String, Vec<(String, From)>)> = [(&names[0], body), (&names[1], skin)].into_iter().map(|(n, f)| (data.join(n), n.clone(), f)).collect();
    for (to, n, _) in &parts {
        if to.is_file() {
            std::fs::create_dir_all(spare)?;
            std::fs::copy(to, spare.join(format!("{n}.{time}.bak"))).map_err(|e| anyhow::anyhow!(tf!("не удалось сделать копию прежнего архива {n}, он не тронут: {e}")))?;
        }
    }
    let mut out = vec![];
    let mut base = 0;
    // Новый архив может брать файлы из обоих прежних, поэтому сначала пишутся оба, и только потом заменяются.
    let mut ready: Vec<(PathBuf, PathBuf)> = vec![];
    let r = (|| -> anyhow::Result<()> {
        for (to, n, f) in &parts {
            if f.is_empty() {
                continue;
            }
            let new = to.with_extension("bsa-new");
            let w = bsa::write(&new, f, c.squeeze, &|k| {
                course.done.store(base + k, Ordering::Relaxed);
                !course.stop.load(Ordering::Relaxed)
            })?;
            base += f.len();
            ready.push((new, to.clone()));
            out.push((n.clone(), w));
        }
        Ok(())
    })();
    if let Err(e) = r {
        ready.iter().for_each(|x| drop(std::fs::remove_file(&x.0)));
        return Err(e);
    }
    let empty: Vec<PathBuf> = parts.iter().filter(|p| p.2.is_empty() && p.0.is_file()).map(|p| p.0.clone()).collect();
    // Прежние архивы больше не нужны: пока они открыты, Windows их не отдаст.
    drop(parts);
    for (i, (new, to)) in ready.iter().enumerate() {
        if let Err(e) = fk_core::plugin::replace(new, to) {
            ready[i..].iter().for_each(|x| drop(std::fs::remove_file(&x.0)));
            anyhow::bail!(tf!("{} занят другой программой: {e}. Закройте игру и программы, которые его открыли; прежний архив есть в резервных копиях", to.display()));
        }
    }
    for p in empty {
        std::fs::remove_file(&p).map_err(|e| anyhow::anyhow!(tf!("прежний архив {} остался, а его файлы уже в новом: {e}", p.display())))?;
    }
    Ok(out)
}

/// Записывает файлы, а прежние перекладывает в папку копий: их мог сделать другой генератор.
struct Writer<'a> {
    data: &'a Path,
    spare: PathBuf,
    moved: AtomicBool,
    files: AtomicUsize,
    bytes: AtomicUsize,
}
impl Writer<'_> {
    fn put(&self, path: &str, body: &[u8]) -> anyhow::Result<()> {
        let to = path.split('\\').fold(self.data.to_path_buf(), |p, x| env::subdir(&p, x));
        if to.is_file() {
            if std::fs::read(&to).is_ok_and(|b| b == body) {
                return Ok(());
            }
            let old = path.split('\\').fold(self.spare.clone(), |p, x| p.join(x));
            std::fs::create_dir_all(old.parent().unwrap())?;
            std::fs::copy(&to, &old)?;
            self.moved.store(true, Ordering::Relaxed);
        }
        std::fs::create_dir_all(to.parent().unwrap())?;
        write_atomic(&to, body)?;
        self.files.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(body.len(), Ordering::Relaxed);
        Ok(())
    }
}

/// `data` только читается, файлы пишутся в `to`: в окне это одна и та же папка.
pub fn make_lod(s: &Session, data: &Path, to: &Path, plugins: &[String], o: &Order, c: &Course, paint: &mut dyn FnMut(Key) -> Option<Picture>) -> anyhow::Result<Outcome> {
    let world = o.world.ok_or_else(|| anyhow::anyhow!(t!("мир не выбран")))?;
    let say = |t: &str| *c.what.lock().unwrap() = t.into();
    let go = || !c.stop.load(Ordering::Relaxed);
    say(t!("Читаю мир…"));
    let a = Assets::open(data, plugins);
    let stopped = Outcome { stopped: true, ..Default::default() };
    let Some(plan) = Plan::new(s, &a, world, &go) else { return Ok(stopped) };
    anyhow::ensure!(!plan.name.is_empty(), t!("у мира нет EditorID: по нему игра ищет файлы"));
    anyhow::ensure!(plan.size > 0, t!("в мире нет ни одной ячейки с землёй"));
    let levels: Vec<i32> = LEVELS.iter().zip(o.levels).filter(|x| x.1).map(|x| *x.0).collect();
    let tiles = plan.tiles(&levels, o.mine);
    let time = stamp();
    let w = Writer { data: to, spare: env::config_dir().join("backups").join("LOD").join(format!("{}.{time}", plan.name)), moved: Default::default(), files: Default::default(), bytes: Default::default() };
    let mut notes = plan.notes.clone();
    if tiles.is_empty() {
        notes.push(t!("Активный плагин этот мир не менял: создавать нечего").into());
    }
    let mut index = Default::default();
    if o.trees && !tiles.is_empty() && !plan.tree_kinds().is_empty() {
        say(t!("Собираю картинки деревьев…"));
        let (list, lost) = plan.tree_pictures(s, &a, paint);
        if !lost.is_empty() {
            notes.push(tf!("Нет картинки для дали у деревьев: {}", lost.iter().take(8).map(|k| s.describe(*k)).collect::<Vec<_>>().join(", ")));
        }
        if !list.is_empty() {
            let (files, at) = plan.tree_sheet(&list);
            for (p, b) in &files { w.put(p, b)? }
            index = at;
        }
    }
    say(t!("Плиток"));
    c.all.store(tiles.len(), Ordering::Relaxed);
    let (means, shelf) = (Means::new(&a), Shelf::new(&a));
    let mean = |p: &str| means.get(p);
    tiles.par_iter().filter(|_| go()).try_for_each(|t| -> anyhow::Result<()> {
        if o.land {
            for (p, b) in plan.land_files(*t, &mean) { w.put(&p, &b)? }
        }
        if o.things {
            if let Some((p, b)) = plan.object_file(*t, &shelf) { w.put(&p, &b)? }
        }
        if let Some((p, b)) = plan.tree_file(*t, &index) { w.put(&p, &b)? }
        c.done.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })?;
    if !tiles.is_empty() && a.read_any(&plan.settings_path())?.is_none() {
        w.put(&plan.settings_path(), &plan.settings())?;
    }
    let lost = shelf.lost.lock().unwrap();
    if !lost.is_empty() {
        notes.push(tf!("Нет моделей для дали ({}): {}", lost.len(), lost.iter().take(8).cloned().collect::<Vec<_>>().join(", ")));
    }
    Ok(Outcome { files: w.files.into_inner(), bytes: w.bytes.into_inner() as u64, notes, spare: w.moved.into_inner().then_some(w.spare), stopped: !go() })
}

