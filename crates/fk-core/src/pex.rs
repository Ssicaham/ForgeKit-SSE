//! Чтение скомпилированных скриптов Papyrus (.pex): имена, родитель и свойства.
use crate::bsa::Bsa;
use anyhow::Result;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    /// Тип, как в исходнике: `Int`, `Keyword[]`.
    pub ty: String,
    pub doc: String,
    /// Скрипт, где свойство объявлено.
    pub owner: String,
}
impl Prop {
    /// Код типа в VMAD.
    pub fn code(&self) -> u8 {
        let (t, arr) = match self.ty.strip_suffix("[]") {
            Some(t) => (t, 10),
            None => (self.ty.as_str(), 0),
        };
        arr + match t.to_lowercase().as_str() {
            "string" => 2,
            "int" => 3,
            "float" => 4,
            "bool" => 5,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub name: String,
    pub parent: String,
    pub doc: String,
    /// Свойства, которым можно задать значение в редакторе (auto).
    pub props: Vec<Prop>,
}

pub fn parse(b: &[u8]) -> Result<Script> {
    let o = crate::pexfile::read(b)?.object;
    // Значение задаётся только у автоматических свойств с записью.
    let props = o.props.into_iter().filter(|p| p.flags & 6 == 6).map(|p| Prop { name: p.name, ty: p.ty, doc: p.doc, owner: o.name.clone() }).collect();
    Ok(Script { name: o.name, parent: o.parent, doc: o.doc, props })
}

/// Все скрипты папки Data: сначала отдельные файлы, затем архивы.
pub struct Library {
    /// имя в нижнем регистре → (как пишется, откуда)
    index: FxHashMap<String, (String, Source)>,
    archives: Vec<Bsa>,
    /// Имена архивов и то, в каких из них лежит скрипт, даже если его перекрыл отдельный файл.
    titles: Vec<String>,
    packed: FxHashMap<String, Vec<u16>>,
    cache: Mutex<FxHashMap<String, Option<Script>>>,
}
enum Source {
    File(PathBuf),
    Archive(usize, String),
}

impl Library {
    pub fn scan(data: &Path) -> Library {
        let mut index = FxHashMap::default();
        for d in ["Scripts", "scripts"] {
            for e in std::fs::read_dir(data.join(d)).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if let Some(stem) = n.to_lowercase().strip_suffix(".pex") {
                    index.entry(stem.to_string()).or_insert((n[..stem.len().min(n.len())].to_string(), Source::File(e.path())));
                }
            }
        }
        let (mut archives, mut titles) = (vec![], vec![]);
        let mut packed: FxHashMap<String, Vec<u16>> = FxHashMap::default();
        let mut bsas: Vec<PathBuf> = std::fs::read_dir(data)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                n.ends_with(".bsa") && !["textures", "meshes", "voices", "sounds", "animations", "shaders"].iter().any(|x| n.contains(x))
            })
            .collect();
        bsas.sort();
        for p in bsas {
            let Ok(b) = Bsa::open(&p) else { continue };
            let i = archives.len();
            let mut any = false;
            for f in b.names() {
                if let Some(n) = f.strip_prefix("scripts\\").and_then(|n| n.strip_suffix(".pex")) {
                    index.entry(n.to_string()).or_insert((n.to_string(), Source::Archive(i, f.to_string())));
                    packed.entry(n.to_string()).or_default().push(i as u16);
                    any = true;
                }
            }
            if any {
                titles.push(p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
                archives.push(b);
            }
        }
        Library { index, archives, titles, packed, cache: Mutex::default() }
    }
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
    /// Лежит ли скрипт в чужом архиве: игры или другого мода. `me` — имя своего плагина, его архив чужим не считается.
    pub fn foreign(&self, low: &str, me: &str) -> bool {
        let me = me.to_lowercase();
        let own = format!("{}.bsa", me.rsplit_once('.').map_or(me.as_str(), |x| x.0));
        self.packed.get(low).is_some_and(|v| v.iter().any(|i| self.titles[*i as usize] != own))
    }
    /// Как пишется это имя.
    pub fn cased(&self, low: &str) -> Option<String> {
        self.index.get(low).map(|x| x.0.clone())
    }
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.index.values().map(|x| x.0.clone()).collect();
        v.sort_by_key(|x| x.to_lowercase());
        v
    }
    pub fn get(&self, name: &str) -> Option<Script> {
        let l = name.to_lowercase();
        if let Some(s) = self.cache.lock().unwrap().get(&l) {
            return s.clone();
        }
        let s = self.bytes(&l).and_then(|b| parse(&b).ok());
        self.cache.lock().unwrap().insert(l, s.clone());
        s
    }
    fn bytes(&self, l: &str) -> Option<Vec<u8>> {
        match &self.index.get(l)?.1 {
            Source::File(p) => std::fs::read(p).ok(),
            Source::Archive(i, n) => self.archives[*i].read(n).ok()?,
        }
    }
    /// Полное содержимое: нужно компилятору, если нет исходника.
    pub fn object(&self, name: &str) -> Option<crate::pexfile::Object> {
        self.file(name).map(|p| p.object)
    }
    /// Собранный скрипт вместе с отладочными сведениями.
    pub fn file(&self, name: &str) -> Option<crate::pexfile::Pex> {
        crate::pexfile::read(&self.bytes(&name.to_lowercase())?).ok()
    }
    /// Свойства скрипта вместе с унаследованными. Второе — имя родителя, которого не нашлось.
    pub fn props(&self, name: &str) -> (Vec<Prop>, Option<String>) {
        let (mut out, mut cur): (Vec<Prop>, String) = (vec![], name.to_string());
        for _ in 0..64 {
            let Some(s) = self.get(&cur) else { return (out, Some(cur)) };
            for p in s.props {
                if !out.iter().any(|x| x.name.eq_ignore_ascii_case(&p.name)) {
                    out.push(p);
                }
            }
            if s.parent.is_empty() {
                break;
            }
            cur = s.parent;
        }
        (out, None)
    }
}
