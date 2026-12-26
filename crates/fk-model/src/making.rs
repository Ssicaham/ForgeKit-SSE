//! Готовые файлы мода: лица NPC, дальняя земля, архив. Одно и то же делают окно и командная строка.
use crate::assets::Assets;
use crate::facegen::{pack, Shop};
use crate::lodgen::{Means, Picture, Plan, Shelf};
use crate::lodland::Tile;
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
    /// Одна плитка: размер и любая её ячейка. Галочки размеров и «только правленное» тогда не важны.
    pub only: Option<(i32, (i32, i32))>,
}
impl Default for Order {
    fn default() -> Order {
        Order { world: None, mine: true, levels: [true; 4], land: true, things: true, trees: true, only: None }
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

/// Записать файл игры; прежний сначала копируется. `None` — такой файл уже есть, иначе — был ли прежний.
pub fn put_file(data: &Path, spare: &Path, path: &str, body: &[u8]) -> anyhow::Result<Option<bool>> {
    let to = path.split('\\').fold(data.to_path_buf(), |p, x| env::subdir(&p, x));
    let mut moved = false;
    if to.is_file() {
        if std::fs::read(&to).is_ok_and(|b| b == body) {
            return Ok(None);
        }
        let old = path.split('\\').fold(spare.to_path_buf(), |p, x| p.join(x));
        std::fs::create_dir_all(old.parent().unwrap())?;
        std::fs::copy(&to, &old)?;
        moved = true;
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    write_atomic(&to, body)?;
    Ok(Some(moved))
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
        let Some(moved) = put_file(self.data, &self.spare, path, body)? else { return Ok(()) };
        if moved { self.moved.store(true, Ordering::Relaxed) }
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
    let tiles = match o.only {
        Some((l, g)) => vec![plan.tile_of(l, g).filter(|_| LEVELS.contains(&l)).ok_or_else(|| anyhow::anyhow!(tf!("ячейка {}, {} вне дальней земли этого мира", g.0, g.1)))?],
        None => plan.tiles(&levels, o.mine),
    };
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


/// Осмотреть мир для работы с одной его плиткой.
fn survey(s: &Session, a: &Assets, world: Key, level: i32, cell: (i32, i32)) -> anyhow::Result<(Plan, Tile)> {
    anyhow::ensure!(LEVELS.contains(&level), t!("уровни: 4, 8, 16, 32 через запятую"));
    let plan = Plan::new(s, a, world, &|| true).ok_or_else(|| anyhow::anyhow!(t!("мир не выбран")))?;
    let t = plan.tile_of(level, cell).ok_or_else(|| anyhow::anyhow!(tf!("ячейка {}, {} вне дальней земли этого мира", cell.0, cell.1)))?;
    Ok((plan, t))
}
/// Сетка плитки текстом `.obj`: «Export Terrain Mesh».
pub fn export_mesh(s: &Session, data: &Path, plugins: &[String], world: Key, level: i32, cell: (i32, i32)) -> anyhow::Result<(Tile, String)> {
    let (plan, t) = survey(s, &Assets::open(data, plugins), world, level, cell)?;
    let l = plan.ground.lumps(t).ok_or_else(|| anyhow::anyhow!(t!("в этой плитке нет земли")))?;
    Ok((t, crate::obj::write(t, &plan.name, &l)))
}
/// Поставить свою сетку вместо посчитанной: «Re-Import Terrain Mesh». Картинки плитки остаются прежними.
pub fn import_mesh(s: &Session, data: &Path, to: &Path, plugins: &[String], world: Key, level: i32, cell: (i32, i32), text: &str) -> anyhow::Result<Outcome> {
    let (plan, t) = survey(s, &Assets::open(data, plugins), world, level, cell)?;
    let l = crate::obj::read(t, text)?;
    let mut notes = vec![];
    // Дыра в земле видна в игре насквозь: о ней лучше сказать сразу.
    let area: f64 = l.land.tris.iter().map(|f| { let c = f.map(|i| l.land.v[i as usize].map(|x| x as f64)); ((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[1][1] - c[0][1]) * (c[2][0] - c[0][0])).abs() / 2.0 }).sum();
    let part = area / (crate::lodland::WIDE as f64).powi(2);
    if part < 0.995 { notes.push(tf!("Земля закрывает только {:.0} % плитки: сквозь остальное будет видно пустоту", part * 100.0)) }
    if part > 1.005 { notes.push(t!("Части земли лежат одна на другой").into()) }
    let w = Writer { data: to, spare: env::config_dir().join("backups").join("LOD").join(format!("{}.{}", plan.name, stamp())), moved: Default::default(), files: Default::default(), bytes: Default::default() };
    w.put(&plan.land_path(t), &l.model(t, &plan.name))?;
    Ok(Outcome { files: w.files.into_inner(), bytes: w.bytes.into_inner() as u64, notes, spare: w.moved.into_inner().then_some(w.spare), stopped: false })
}
/// Таблица предметов дальней земли, от самых тяжёлых.
pub fn lod_stats(s: &Session, data: &Path, plugins: &[String], world: Key) -> anyhow::Result<fk_core::reports::Report> {
    use fk_core::reports::{Line, Report};
    let a = Assets::open(data, plugins);
    let plan = Plan::new(s, &a, world, &|| true).ok_or_else(|| anyhow::anyhow!(t!("мир не выбран")))?;
    let shelf = Shelf::new(&a);
    let n = |x: Option<usize>| x.map_or("—".into(), |x| x.to_string());
    let lines = plan.stats(&shelf).into_iter().map(|w| Line { key: Some(w.base), cells: vec![s.describe(w.base), w.refs.to_string(), n(w.tris[0]), n(w.tris[1]), n(w.tris[2]), w.total(0).to_string(), w.models.join(", ")] }).collect();
    Ok(Report { head: vec![t!("Предмет"), t!("Сколько стоит"), t!("Треугольников: 4"), "8", "16", t!("Всего на уровне 4"), t!("Модели")], lines })
}
