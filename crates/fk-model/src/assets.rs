//! Поиск файлов игры: отдельный файл в `Data` важнее архива, поздний архив важнее раннего.
use anyhow::Result;
use fk_core::bsa::Bsa;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};

pub struct Assets {
    data: PathBuf,
    archives: Vec<(String, Bsa)>,
    /// Путь в нижнем регистре с «\» → (архив, номер файла).
    index: FxHashMap<String, (u32, u32)>,
    pub warnings: Vec<String>,
}

/// Откуда взят файл.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Loose(PathBuf),
    Archive(String),
}

impl Assets {
    /// `plugins` — в порядке загрузки: архивы плагинов подключаются вместе с ними.
    pub fn open(data: &Path, plugins: &[String]) -> Assets {
        Assets::only(data, plugins, &["meshes\\", "textures\\", "materials\\"])
    }
    /// Только файлы из названных папок; архивы, где их нет, не держатся открытыми.
    pub fn only(data: &Path, plugins: &[String], roots: &[&str]) -> Assets {
        let all = roots.contains(&"meshes\\");
        let mut a = Assets { data: data.into(), archives: vec![], index: FxHashMap::default(), warnings: vec![] };
        for n in Assets::used(data, plugins) {
            match Bsa::open(&data.join(&n)) {
                Ok(b) => {
                    let k = a.archives.len() as u32;
                    let mut any = all;
                    for (i, f) in b.names().enumerate() {
                        if roots.iter().any(|r| f.starts_with(r)) {
                            a.index.insert(f.into(), (k, i as u32));
                            any = true;
                        }
                    }
                    if any {
                        a.archives.push((n, b));
                    }
                }
                Err(e) => a.warnings.push(format!("{n}: {e:#}")),
            }
        }
        a
    }
    /// Архивы, которые игра подключит с этими плагинами, по порядку: поздний важнее.
    pub fn used(data: &Path, plugins: &[String]) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(data).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.to_lowercase().ends_with(".bsa")).collect();
        names.sort_by_key(|n| n.to_lowercase());
        // Архивы самой игры перечислены в её настройках, остальные подключает одноимённый плагин.
        let rank = |n: &str| {
            let l = n.to_lowercase();
            if l.starts_with("skyrim - ") {
                return Some(0);
            }
            let stem = l.strip_suffix(".bsa")?;
            plugins.iter().position(|p| {
                let p = p.to_lowercase();
                let p = p.rsplit_once('.').map_or(p.as_str(), |x| x.0);
                stem == p || stem.strip_prefix(p) == Some(" - textures")
            }).map(|i| i + 1)
        };
        let mut used: Vec<(usize, String)> = names.into_iter().filter_map(|n| Some((rank(&n)?, n))).collect();
        used.sort_by_key(|x| x.0);
        used.into_iter().map(|x| x.1).collect()
    }
    /// Имена файлов архивов в этой папке.
    pub fn packed<'a>(&'a self, dir: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.index.keys().filter(move |k| k.starts_with(dir)).map(|k| k.as_str())
    }
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Путь из модели или записи → путь внутри `Data`: там пишут и без папки, и с `data\` впереди.
    pub fn normal(path: &str, root: &str) -> String {
        let p = path.trim().trim_end_matches('\0').replace('/', "\\").to_lowercase();
        let p = p.trim_start_matches('\\');
        // Пути вида «c:\…\data\textures\x.dds» остаются от компьютера автора.
        let p = p.rfind(&format!("\\data\\{root}\\")).map_or(p, |i| &p[i + 6..]);
        let p = p.strip_prefix("data\\").unwrap_or(p);
        if p.starts_with(&format!("{root}\\")) { p.into() } else { format!("{root}\\{p}") }
    }

    /// То же для файлов вне моделей и текстур: в общий список они не входят.
    pub fn read_any(&self, path: &str) -> Result<Option<Vec<u8>>> {
        if let Some(b) = self.read(path)? {
            return Ok(Some(b));
        }
        self.archives.iter().rev().find_map(|a| a.1.read(path).transpose()).transpose()
    }
    pub fn find(&self, path: &str) -> Option<Source> {
        if let Some(p) = self.loose(path) {
            return Some(Source::Loose(p));
        }
        self.index.get(path).map(|x| Source::Archive(self.archives[x.0 as usize].0.clone()))
    }
    /// Все файлы папки вместе с вложенными, по алфавиту; `dir` в виде `meshes\\actors\\wolf\\`.
    pub fn list(&self, dir: &str, ext: &str) -> Vec<String> {
        let mut v: Vec<String> = self.index.keys().filter(|k| k.starts_with(dir) && k.ends_with(ext)).cloned().collect();
        v.extend(self.on_disk(dir).into_iter().filter(|n| n.ends_with(ext)));
        v.sort();
        v.dedup();
        v
    }
    /// Отдельные файлы папки вместе с вложенными.
    pub fn on_disk(&self, dir: &str) -> Vec<String> {
        let mut v = vec![];
        let mut todo = vec![dir.trim_end_matches('\\').to_string()];
        while let Some(d) = todo.pop() {
            let Some(p) = self.place(&d).filter(|p| p.is_dir()) else { continue };
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                let name = format!("{d}\\{}", e.file_name().to_string_lossy().to_lowercase());
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    todo.push(name);
                } else {
                    v.push(name);
                }
            }
        }
        v
    }
    /// Размер файла без чтения.
    pub fn size(&self, path: &str) -> Option<u64> {
        if let Some(p) = self.loose(path) { return std::fs::metadata(p).ok().map(|m| m.len()) }
        self.index.get(path).map(|&(a, i)| self.archives[a as usize].1.size_at(i as usize))
    }
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        if let Some(p) = self.loose(path) {
            return Ok(Some(std::fs::read(p)?));
        }
        self.index.get(path).map(|&(a, i)| self.archives[a as usize].1.read_at(i as usize)).transpose()
    }
    /// Отдельный файл. На Windows регистр не важен; в других системах ищем без его учёта.
    pub fn loose(&self, path: &str) -> Option<PathBuf> {
        self.place(path).filter(|p| p.is_file())
    }
    fn place(&self, path: &str) -> Option<PathBuf> {
        if path.split('\\').any(|x| x == ".." || x.contains(':')) {
            return None;
        }
        let mut p = self.data.clone();
        if cfg!(windows) {
            p.push(path);
            return Some(p);
        }
        for part in path.split('\\').filter(|x| !x.is_empty()) {
            let direct = p.join(part);
            p = if direct.exists() { direct } else { std::fs::read_dir(&p).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == part)?.path() };
        }
        Some(p)
    }
}
