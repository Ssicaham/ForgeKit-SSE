//! Файлы восстановления: несохранённые правки плагина и тексты скриптов на случай сбоя.
//!
//! Один файл на открытый плагин. Он пишется целиком через временный файл и проверяется контрольной суммой,
//! поэтому обрыв записи не портит прежнюю копию. Рядом лежит файл-замок: пока программа жива, он занят.
use crate::plugin::write_atomic;
use crate::session::{Recovered, Stamp, Texts};
use crate::strings::Table;
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"FKREC1\0\0";

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub path: PathBuf,
    pub text: String,
}

pub struct Package {
    pub time: SystemTime,
    pub data: PathBuf,
    pub name: String,
    pub lang: String,
    pub order: Vec<String>,
    pub stamp: Stamp,
    /// `None` — менялись только скрипты.
    pub plugin: Option<Vec<u8>>,
    pub text: Texts,
    pub scripts: Vec<Script>,
}
impl Package {
    pub fn recovered(&mut self) -> Option<Recovered> {
        Some(Recovered { plugin: self.plugin.take()?, text: std::mem::take(&mut self.text), stamp: self.stamp })
    }
}

struct W(Vec<u8>);
impl W {
    fn n(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }
    fn b(&mut self, b: &[u8]) {
        self.n(b.len() as u64);
        self.0.extend(b);
    }
    fn s(&mut self, s: &str) {
        self.b(s.as_bytes());
    }
}
struct R<'a>(&'a [u8]);
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(n <= self.0.len(), t!("файл восстановления обрезан"));
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn n(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn b(&mut self) -> Result<&'a [u8]> {
        let n = self.n()?;
        self.take(usize::try_from(n)?)
    }
    fn s(&mut self) -> Result<String> {
        Ok(String::from_utf8(self.b()?.to_vec())?)
    }
    fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        (0..self.n()?).map(|_| f(self)).collect()
    }
}
fn since(t: SystemTime) -> (u64, u64) {
    t.duration_since(UNIX_EPOCH).map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos() as u64))
}
fn crc(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

pub fn write(path: &Path, p: &Package) -> Result<()> {
    let mut w = W(vec![]);
    let time = |w: &mut W, t: SystemTime| {
        let (a, b) = since(t);
        w.n(a);
        w.n(b);
    };
    time(&mut w, p.time);
    w.s(&p.data.to_string_lossy());
    w.s(&p.name);
    w.s(&p.lang);
    w.n(p.order.len() as u64);
    p.order.iter().for_each(|o| w.s(o));
    w.n(p.stamp.is_some() as u64);
    if let Some((t, len)) = p.stamp {
        time(&mut w, t);
        w.n(len);
    }
    w.n(p.plugin.is_some() as u64);
    w.b(p.plugin.as_deref().unwrap_or_default());
    w.n(p.text.len() as u64);
    for (id, (t, s)) in &p.text {
        w.n(*id as u64);
        w.n(match t {
            Table::Strings => 0,
            Table::Dl => 1,
            Table::Il => 2,
        });
        w.s(s);
    }
    w.n(p.scripts.len() as u64);
    for s in &p.scripts {
        w.s(&s.name);
        w.s(&s.path.to_string_lossy());
        w.s(&s.text);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    write_atomic(path, &[&MAGIC[..], &crc(&w.0).to_le_bytes(), &w.0].concat())
}

pub fn read(path: &Path) -> Result<Package> {
    let b = std::fs::read(path)?;
    ensure!(b.len() > 12 && b[..8] == *MAGIC, t!("это не файл восстановления"));
    ensure!(crc(&b[12..]) == u32::from_le_bytes(b[8..12].try_into().unwrap()), t!("файл восстановления повреждён"));
    let mut r = R(&b[12..]);
    let time = |r: &mut R| -> Result<SystemTime> {
        let (s, n) = (r.n()?, r.n()?);
        UNIX_EPOCH.checked_add(Duration::from_secs(s) + Duration::from_nanos(n)).context(t!("неверное время"))
    };
    Ok(Package {
        time: time(&mut r)?,
        data: r.s()?.into(),
        name: r.s()?,
        lang: r.s()?,
        order: r.list(|r| r.s())?,
        stamp: if r.n()? != 0 { Some((time(&mut r)?, r.n()?)) } else { None },
        plugin: {
            let has = r.n()? != 0;
            let b = r.b()?;
            has.then(|| b.to_vec())
        },
        text: r
            .list(|r| {
                let id = u32::try_from(r.n()?)?;
                let t = match r.n()? {
                    0 => Table::Strings,
                    1 => Table::Dl,
                    _ => Table::Il,
                };
                Ok((id, (t, r.s()?)))
            })?
            .into_iter()
            .collect(),
        scripts: r.list(|r| Ok(Script { name: r.s()?, path: r.s()?.into(), text: r.s()? }))?,
    })
}

/// Место для копий одного открытого плагина. Занято, пока существует.
pub struct Slot {
    pub path: PathBuf,
    _lock: std::fs::File,
}
fn lock_of(p: &Path) -> PathBuf {
    p.with_extension("lock")
}
impl Slot {
    /// Свободное место: чужие незабранные копии того же плагина не затираются.
    pub fn new(dir: &Path, name: &str) -> Result<Slot> {
        std::fs::create_dir_all(dir)?;
        for i in 0..1000 {
            let p = dir.join(if i == 0 { format!("{name}.fkrec") } else { format!("{name}.{i}.fkrec") });
            if !p.exists() {
                if let Some(s) = Slot::claim(&p) {
                    return Ok(s);
                }
            }
        }
        anyhow::bail!(tf!("в папке {} слишком много файлов восстановления", dir.display()))
    }
    /// Занять место существующей копии. `None` — её держит другая запущенная программа.
    pub fn claim(p: &Path) -> Option<Slot> {
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(lock_of(p)).ok()?;
        f.try_lock().ok()?;
        Some(Slot { path: p.to_path_buf(), _lock: f })
    }
    /// Правки сохранены или отброшены пользователем: копия больше не нужна.
    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(lock_of(&self.path));
    }
}

/// Копии, оставшиеся после сбоя: те, чья программа уже не работает.
pub fn list(dir: &Path) -> Vec<(PathBuf, Result<Package>)> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "fkrec")).collect();
    v.sort();
    v.into_iter().filter(|p| Slot::claim(p).is_some()).map(|p| (p.clone(), read(&p))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn package() -> Package {
        Package {
            time: UNIX_EPOCH + Duration::new(1_766_000_000, 123_456_700),
            data: "D:\\Игра\\Data".into(),
            name: "Мой.esp".into(),
            lang: "russian".into(),
            order: vec!["Skyrim.esm".into(), "Мой.esp".into()],
            stamp: Some((UNIX_EPOCH + Duration::new(1_765_000_000, 5), 77)),
            plugin: Some(vec![1, 2, 3]),
            text: [(7, (Table::Dl, "Текст\nв две строки".to_string()))].into_iter().collect(),
            scripts: vec![Script { name: "A".into(), path: "Scripts\\A.psc".into(), text: "ScriptName A\n; ё".into() }],
        }
    }
    #[test]
    fn package_survives_and_damage_is_noticed() {
        let t = tempfile::tempdir().unwrap();
        let s = Slot::new(t.path(), "Мой.esp").unwrap();
        write(&s.path, &package()).unwrap();
        let (a, b) = (package(), read(&s.path).unwrap());
        assert_eq!((a.time, a.data, a.name, a.lang, a.order), (b.time, b.data, b.name, b.lang, b.order));
        assert_eq!((a.stamp, a.plugin, a.text, a.scripts), (b.stamp, b.plugin, b.text, b.scripts));
        let good = std::fs::read(&s.path).unwrap();
        for n in (0..good.len()).step_by(3) {
            let mut x = good.clone();
            x[n] ^= 0x10;
            std::fs::write(&s.path, &x).unwrap();
            assert!(read(&s.path).is_err(), "порча байта {n} не замечена");
            std::fs::write(&s.path, &good[..n]).unwrap();
            assert!(read(&s.path).is_err());
        }
    }
    #[test]
    fn live_copies_are_hidden_and_never_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let a = Slot::new(t.path(), "M.esp").unwrap();
        write(&a.path, &package()).unwrap();
        assert!(list(t.path()).is_empty(), "копия работающей программы — не след сбоя");
        let old = a.path.clone();
        drop(a);
        assert_eq!(list(t.path()).len(), 1);
        // Второй сеанс того же плагина пишет в другое место.
        let b = Slot::new(t.path(), "M.esp").unwrap();
        assert_ne!(b.path, old);
        assert!(Slot::claim(&old).is_some());
        b.clear();
        assert!(old.exists());
    }
}
