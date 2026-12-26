//! Какие файлы нужны моду: по записям активного плагина и дальше по моделям и скриптам.
//!
//! Берутся только файлы, которые лежат в `Data` отдельно или в прежнем архиве этого же мода. Всё, что уже есть в
//! архивах игры и мастеров, моду не нужно; отдельная замена такого файла отмечается: она могла остаться от чужого мода.
use crate::assets::Assets;
use crate::nif::{Block, Nif};
use anyhow::Result;
use fk_core::bsa::{Bsa, From};
use fk_core::session::{key_id, key_plugin, Session};
use fk_core::tree::{Node, Val};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// Отдельный файл в `Data`.
    Loose,
    /// Отдельный файл поверх такого же из этого архива игры или мастера.
    Over(String),
    /// Есть только в прежнем архиве мода.
    Inside(String),
}
#[derive(Clone, Debug)]
pub struct Need {
    /// Путь внутри `Data`, в нижнем регистре.
    pub path: String,
    pub how: How,
    pub size: u64,
    /// Кому нужен: запись или файл.
    pub why: String,
    pub from: From,
}
#[derive(Default)]
pub struct Needs {
    pub list: Vec<Need>,
    /// Файла нет нигде: (путь, кому нужен).
    pub missing: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// Расширение → папка, от которой пишут путь.
fn root(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "nif" | "tri" | "egt" | "egm" | "hkx" | "btr" | "bto" | "btt" => "meshes",
        "dds" => "textures",
        "wav" | "xwm" => "sound",
        "swf" => "interface",
        _ => return None,
    })
}
fn ext(p: &str) -> &str {
    p.rsplit_once('.').map_or("", |x| x.1)
}
/// Строка из записи или модели → путь внутри `Data`.
fn file(text: &str) -> Option<String> {
    let l = text.trim().trim_end_matches('\0').to_lowercase().replace('/', "\\");
    let r = root(ext(&l))?;
    // У музыки своя папка, и пишут её всегда.
    let bare = l.trim_start_matches('\\');
    let bare = bare.strip_prefix("data\\").unwrap_or(bare);
    Some(if r == "sound" && bare.starts_with("music\\") { bare.into() } else { Assets::normal(&l, r) })
}
/// Картинки в тексте книги: `<img src='img://Textures/…'>`.
fn pictures(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split("img://").skip(1).filter_map(|t| file(&t[..t.find(['\'', '"', '>']).unwrap_or(t.len())]))
}
/// Строки, похожие на путь к файлу поведения: такие файлы называют друг друга обычным текстом.
fn chains(b: &[u8]) -> Vec<String> {
    b.split(|c| !(0x20..0x7F).contains(c)).filter(|s| s.len() > 4 && s.len() < 260 && s[s.len() - 4..].eq_ignore_ascii_case(b".hkx")).map(|s| String::from_utf8_lossy(s).to_lowercase().replace('/', "\\")).collect()
}

struct Search {
    a: Assets,
    /// Файлы архивов игры и мастеров → номер архива.
    stock: FxHashMap<String, u32>,
    names: Vec<String>,
    /// Прежние архивы мода: имя, содержимое, путь → номер.
    old: Vec<(String, Arc<Bsa>, FxHashMap<String, usize>)>,
    seen: FxHashSet<String>,
    /// Путь → место в списке.
    at: FxHashMap<String, usize>,
    todo: Vec<(String, String)>,
    out: Needs,
}
impl Search {
    fn ask(&mut self, path: String, why: &str) {
        self.todo.push((path, why.into()));
    }
    /// Добавить файл, если он есть у мода. `false` — нет.
    fn take(&mut self, path: &str, why: &str) -> bool {
        if self.seen.contains(path) {
            return true;
        }
        let over = self.stock.get(path).map(|i| self.names[*i as usize].clone());
        let (how, size, from) = if let Some(p) = self.a.loose(path) {
            (over.map_or(How::Loose, How::Over), std::fs::metadata(&p).map_or(0, |m| m.len()), From::File(p))
        } else if let Some((n, b, i)) = self.old.iter().find_map(|(n, b, m)| Some((n, b, *m.get(path)?))) {
            (How::Inside(n.clone()), b.size_at(i), From::Archive(b.clone(), i))
        } else {
            return false;
        };
        self.seen.insert(path.into());
        self.at.insert(path.into(), self.out.list.len());
        self.out.list.push(Need { path: path.into(), how, size, why: why.into(), from });
        true
    }
    fn have(&self, path: &str) -> bool {
        self.stock.contains_key(path)
    }
    fn body(&self, path: &str) -> Option<Vec<u8>> {
        self.out.list[*self.at.get(path)?].from.read().ok()
    }
    /// Все файлы папки мода: отдельные и из прежнего архива.
    fn folder(&mut self, dir: &str, why: &str, keep: &dyn Fn(&str) -> bool) {
        let mut v = self.a.on_disk(dir);
        v.extend(self.old.iter().flat_map(|o| o.2.keys()).filter(|k| k.starts_with(dir)).cloned());
        v.sort();
        v.dedup();
        // `.fuz` уже содержит звук и губы: лежащие рядом заготовки игре не нужны.
        let whole: FxHashSet<String> = v.iter().filter_map(|p| p.strip_suffix(".fuz").map(String::from)).collect();
        let spare = |p: &str| [".wav", ".xwm", ".lip"].iter().any(|e| p.strip_suffix(e).is_some_and(|s| whole.contains(s)));
        for p in v.iter().filter(|p| keep(p) && !spare(p)) {
            self.pair(p.clone(), why);
        }
    }
    fn run(&mut self) {
        while let Some((path, why)) = self.todo.pop() {
            if self.seen.contains(&path) {
                continue;
            }
            let mut found = path.clone();
            if !self.take(&path, &why) {
                // Звук в записи назван .wav, а лежит часто сжатым .xwm.
                let other = match ext(&path) {
                    "wav" => path.replace(".wav", ".xwm"),
                    "xwm" => path.replace(".xwm", ".wav"),
                    _ => String::new(),
                };
                if other.is_empty() || !self.take(&other, &why) {
                    if !self.have(&path) && !self.have(&other) && self.seen.insert(path.clone()) {
                        self.out.missing.push((path, why));
                    }
                    continue;
                }
                found = other;
            }
            self.follow(&found);
        }
    }
    /// Что нужно самому файлу.
    fn follow(&mut self, path: &str) {
        match ext(path) {
            "nif" | "btr" | "bto" => {
                // Две крайние фигуры тела: в записи названа одна.
                if let Some(s) = path.strip_suffix("_1.nif") {
                    self.pair(format!("{s}_0.nif"), path);
                } else if let Some(s) = path.strip_suffix("_0.nif") {
                    self.pair(format!("{s}_1.nif"), path);
                }
                self.pair(format!("{}.tri", path.trim_end_matches(".nif").trim_end_matches("_1").trim_end_matches("_0")), path);
                let Some(b) = self.body(path) else { return };
                let n = match Nif::read(&b) {
                    Ok(n) => n,
                    Err(e) => return self.out.notes.push(tf!("{path}: модель не разобрана, её текстуры не найдены: {e:#}")),
                };
                for t in n.files().iter().filter_map(|t| file(t)) {
                    self.ask(t, path);
                }
            }
            "hkx" => {
                let Some(b) = self.body(path) else { return };
                let dir = path.rsplit_once('\\').map_or("", |x| x.0).to_string();
                let up = dir.rsplit_once('\\').map_or("", |x| x.0).to_string();
                for c in chains(&b) {
                    for d in [&dir, &up] {
                        let p = format!("{d}\\{c}");
                        if !p.contains("..") && !self.seen.contains(&p) && self.take(&p, path) {
                            self.follow(&p);
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    /// Спутник файла: берётся, если есть, и не считается пропажей.
    fn pair(&mut self, p: String, why: &str) {
        if !self.seen.contains(&p) && self.take(&p, why) {
            self.follow(&p);
        }
    }
}

/// Имена скриптов и строки записи. Второй довод `f` — строка из блока скриптов.
fn texts<'n>(nodes: &'n [Node], vm: bool, f: &mut dyn FnMut(&'n str, bool)) {
    for n in nodes {
        let vm = vm || n.key == "Scripts" || n.key == "Script";
        if n.key == "Script" {
            f(&n.label, true);
        }
        match n.val() {
            Some(Val::Str(s)) | Some(Val::LStr(_, Some(s))) => f(s, vm),
            // Модели статики для дали: путь лежит в поле постоянной длины.
            Some(Val::Bytes(b)) if b.len() == 260 => {
                if let Ok(s) = std::str::from_utf8(b.split(|c| *c == 0).next().unwrap_or(b)) { f(s, vm) }
            }
            _ => {}
        }
        texts(&n.children, vm, f);
    }
}

/// Архивы мода: основной и текстуры.
pub fn archives(plugin: &str) -> [String; 2] {
    let stem = plugin.rsplit_once('.').map_or(plugin, |x| x.0);
    [format!("{stem}.bsa"), format!("{stem} - Textures.bsa")]
}

/// Собрать список. `plugins` — порядок загрузки, `me` — как называется мод: по этому имени лежат его озвучка, лица и
/// архивы; `sources` — брать ли исходники скриптов.
pub fn gather(s: &Session, data: &Path, plugins: &[String], me: &str, sources: bool) -> Result<Needs> {
    let mine = archives(me);
    let own = |n: &str| mine.iter().any(|m| m.eq_ignore_ascii_case(n));
    let a = Assets::open(data, plugins);
    let (mut stock, mut names, mut old) = (FxHashMap::default(), vec![], vec![]);
    let mut notes = a.warnings.clone();
    for n in Assets::used(data, plugins).into_iter().chain(mine.iter().filter(|m| data.join(m).is_file()).cloned()).collect::<Vec<_>>() {
        if own(&n) && old.iter().any(|o: &(String, Arc<Bsa>, FxHashMap<String, usize>)| o.0.eq_ignore_ascii_case(&n)) {
            continue;
        }
        let Ok(b) = Bsa::open(&data.join(&n)) else { continue };
        if own(&n) {
            let index = b.names().enumerate().map(|(i, f)| (f.to_string(), i)).collect();
            old.push((n, Arc::new(b), index));
        } else {
            for f in b.names() {
                stock.insert(f.to_string(), names.len() as u32);
            }
            names.push(n);
        }
    }
    let mut x = Search { a, stock, names, old, seen: Default::default(), at: Default::default(), todo: vec![], out: Needs::default() };
    let idx = s.active.idx;
    let mut scripts: Vec<(String, String)> = vec![];
    // Озвучка и лица чужих записей лежат в папке их плагина.
    let (mut voices, mut faces): (FxHashMap<u16, FxHashSet<String>>, Vec<(String, String)>) = Default::default();
    let mut unread = 0;
    for &k in s.active.records.keys() {
        let Ok((_, h, d)) = s.decode(k, idx) else { unread += 1; continue };
        let why = s.describe(k);
        texts(&d.nodes, false, &mut |t, vm| {
            if vm {
                scripts.push((t.to_lowercase(), why.clone()));
                // Свойство скрипта — любая строка: пропажей её не считаем.
                if let Some(p) = file(t).filter(|p| x.a.loose(p).is_some()) {
                    x.todo.push((p, why.clone()));
                }
                return;
            }
            if let Some(p) = file(t) {
                x.todo.push((p, why.clone()));
            }
            x.todo.extend(pictures(t).map(|p| (p, why.clone())));
        });
        let (p, id) = (key_plugin(k), key_id(k));
        if p == idx {
            continue;
        }
        let master = s.plugin(p).name.to_lowercase();
        match &h.sig {
            b"INFO" => drop(voices.entry(p).or_default().insert(format!("_{id:08x}_"))),
            b"NPC_" => faces.push((format!("facegendata\\facegeom\\{master}\\{id:08x}.nif"), why)),
            _ => {}
        }
    }
    if unread > 0 {
        notes.push(tf!("записей не разобрано: {unread}; их файлы добавьте вручную"));
    }
    for (p, why) in faces {
        x.pair(format!("meshes\\actors\\character\\{p}"), &why);
        x.pair(format!("textures\\actors\\character\\{}", p.replace("facegeom", "facetint").replace(".nif", ".dds")), &why);
    }
    x.run();
    let name = me.to_lowercase();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |x| x.0).to_string();
    for (p, ids) in voices {
        let dir = format!("sound\\voice\\{}\\", s.plugin(p).name.to_lowercase());
        x.folder(&dir, t!("озвучка изменённых реплик"), &|f| ids.iter().any(|i| f.rsplit_once('\\').is_some_and(|n| n.1.contains(i.as_str()))));
    }
    x.folder(&format!("sound\\voice\\{name}\\"), t!("озвучка плагина"), &|_| true);
    for d in ["meshes\\actors\\character\\facegendata\\facegeom", "textures\\actors\\character\\facegendata\\facetint"] {
        x.folder(&format!("{d}\\{name}\\"), t!("лица NPC плагина"), &|_| true);
    }
    x.pair(format!("seq\\{stem}.seq"), t!("квесты, которые стартуют вместе с игрой"));
    x.folder("strings\\", t!("тексты плагина"), &|f| f.strip_prefix("strings\\").and_then(|f| f.strip_prefix(stem.as_str())).is_some_and(|r| r.starts_with('_') && f.ends_with("strings")));
    x.folder("interface\\translations\\", t!("переводы меню"), &|f| f.strip_prefix("interface\\translations\\").and_then(|f| f.strip_prefix(stem.as_str())).is_some_and(|r| r.starts_with('_') && f.ends_with(".txt")));
    // Дальняя земля и трава своих миров.
    for (&k, r) in s.active.records.iter() {
        let Some(w) = s.row(k).filter(|_| r.h.sig == *b"WRLD" && key_plugin(k) == idx).map(|r| r.edid.to_lowercase()).filter(|w| !w.is_empty()) else { continue };
        for d in [format!("meshes\\terrain\\{w}\\"), format!("textures\\terrain\\{w}\\")] {
            x.folder(&d, t!("дальняя земля мира"), &|_| true);
        }
        x.pair(format!("lodsettings\\{w}.lod"), t!("дальняя земля мира"));
        x.folder("grass\\", t!("трава мира"), &|f| f[6..].starts_with(w.as_str()));
    }
    // Скрипты: названные в записях и те, которые нужны им самим.
    while let Some((n, why)) = scripts.pop() {
        // Имя с пространством «папка:имя» в Skyrim не бывает, а путь из строки сюда попасть не должен.
        if n.is_empty() || n.contains(['\\', '/', '.', ':']) || n.len() > 100 {
            continue;
        }
        let p = format!("scripts\\{n}.pex");
        if x.seen.contains(&p) || !x.take(&p, &why) {
            continue;
        }
        if let Some(w) = x.body(&p).and_then(|b| fk_core::pexfile::words(&b).ok()) {
            scripts.extend(w.into_iter().map(|w| (w.to_lowercase(), p.clone())));
        }
        if sources {
            for d in ["source\\scripts", "scripts\\source"] {
                x.pair(format!("{d}\\{n}.psc"), &p);
            }
        }
    }
    x.run();
    // Прочее содержимое прежнего архива терять нельзя.
    let rest: Vec<String> = x.old.iter().flat_map(|o| o.2.keys()).filter(|k| !x.seen.contains(*k)).cloned().collect();
    for p in rest {
        x.take(&p, t!("уже было в архиве мода"));
    }
    let mut out = x.out;
    out.notes.splice(0..0, notes);
    out.list.sort_by(|a, b| a.path.cmp(&b.path));
    out.missing.sort();
    Ok(out)
}

/// Любой файл из `Data`, добавленный вручную.
pub fn by_hand(data: &Path, file: &Path) -> Option<Need> {
    let p = file.strip_prefix(data).ok()?.to_string_lossy().to_lowercase().replace('/', "\\");
    Some(Need { size: std::fs::metadata(file).ok()?.len(), how: How::Loose, why: t!("добавлен вручную").into(), from: From::File(PathBuf::from(file)), path: p })
}

impl Nif {
    /// Все названные в модели файлы.
    pub fn files(&self) -> Vec<String> {
        // Из имён заголовка нужны только файлы поведения: остальные — названия узлов, и сам файл бывает среди них.
        let mut v: Vec<String> = self.names.iter().filter(|n| ext(n).eq_ignore_ascii_case("hkx")).cloned().collect();
        for b in &self.blocks {
            match b {
                Block::Textures(t) => v.extend(t.iter().cloned()),
                Block::Effect(e) => v.extend([e.source.clone(), e.greyscale.clone()]),
                Block::Sky { texture, .. } => v.push(texture.clone()),
                _ => {}
            }
        }
        v.retain(|t| !t.trim().is_empty());
        v
    }
}
