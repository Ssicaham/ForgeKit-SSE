//! Резервные копии: какие есть, какие можно убрать и как вернуть прежний файл.
//!
//! Программа узнаёт только свои копии — `Имя.esp.20261224-153000.bak` — и ничего другого в папке не трогает.
use crate::env::{stamp_secs, utc_stamp};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DAY: u64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spare {
    pub path: PathBuf,
    /// Чья это копия: `My.esp`, `MyScript.psc`.
    pub file: String,
    /// Когда сделана, в секундах с 1970 года.
    pub time: u64,
    pub size: u64,
    /// Правки после сбоя, а не прежняя версия файла.
    pub rescue: bool,
}
/// Что оставлять. Первая копия каждого файла остаётся всегда: это файл до ForgeKit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    /// Последних копий каждого файла.
    pub last: usize,
    /// Сколько дней хранить все копии.
    pub all_days: u64,
    /// Сколько дней хранить по одной, последней за день.
    pub daily: u64,
}
impl Default for Keep {
    fn default() -> Keep {
        Keep { last: 20, all_days: 2, daily: 30 }
    }
}

/// Разобрать имя копии: чей файл, когда и что это.
fn parse(name: &str) -> Option<(String, u64, bool)> {
    let (rest, rescue) = match name.strip_suffix(".bak") {
        Some(r) => (r, false),
        None => (name.strip_suffix(".fkrec")?, true),
    };
    let (file, mark) = rest.rsplit_once('.')?;
    // После времени бывает номер: две копии за одну секунду.
    let time = mark.get(..15)?;
    let more = &mark[15..];
    if file.is_empty() || !(more.is_empty() || more.strip_prefix('-').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))) {
        return None;
    }
    Some((file.to_string(), stamp_secs(time)?, rescue))
}
/// Все копии в папке и в папке скриптов внутри неё, новые впереди.
pub fn list(dir: &Path) -> Vec<Spare> {
    let mut v: Vec<Spare> = [dir.to_path_buf(), dir.join("Scripts")].iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().filter_map(|e| {
        let (file, time, rescue) = parse(&e.file_name().to_string_lossy())?;
        let m = e.metadata().ok().filter(|m| m.is_file())?;
        Some(Spare { path: e.path(), file, time, size: m.len(), rescue })
    }).collect();
    v.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.path.cmp(&a.path)));
    v
}
/// Какие копии можно убрать.
pub fn stale<'a>(all: &'a [Spare], keep: &Keep, now: u64) -> Vec<&'a Spare> {
    let mut by: BTreeMap<(String, bool, Option<&Path>), Vec<&Spare>> = BTreeMap::new();
    for s in all {
        by.entry((s.file.to_lowercase(), s.rescue, s.path.parent())).or_default().push(s);
    }
    let mut go = vec![];
    for v in by.values_mut() {
        v.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.path.cmp(&a.path)));
        let mut day = None;
        let n = v.len();
        for (i, s) in v.iter().enumerate() {
            // Время из будущего — часы переводили: такую копию не трогаем.
            let age = now.checked_sub(s.time);
            let fresh_day = day != Some(s.time / DAY);
            day = Some(s.time / DAY);
            let stay = i < keep.last.max(1) || i + 1 == n || age.is_none_or(|a| a < keep.all_days * DAY || fresh_day && a < keep.daily * DAY);
            if !stay {
                go.push(*s);
            }
        }
    }
    go
}
/// Убрать эти копии. Возвращает, сколько файлов и байт освобождено.
pub fn clean(go: &[Spare]) -> (usize, u64, Vec<String>) {
    let (mut n, mut size, mut bad) = (0, 0, vec![]);
    for s in go {
        match std::fs::remove_file(&s.path) {
            Ok(()) => (n, size) = (n + 1, size + s.size),
            Err(e) => bad.push(format!("{}: {e}", s.path.display())),
        }
    }
    (n, size, bad)
}
/// Вернуть файл из копии. То, что лежит на его месте сейчас, само становится копией.
pub fn restore(s: &Spare, to: &Path, dir: &Path, now: u64) -> Result<()> {
    let old = std::fs::read(&s.path).with_context(|| tf!("не читается копия {}", s.path.display()))?;
    if to.exists() {
        let b = (0..).map(|i| dir.join(if i == 0 { format!("{}.{}.bak", s.file, utc_stamp(now)) } else { format!("{}.{}-{i}.bak", s.file, utc_stamp(now)) })).find(|b| !b.exists()).unwrap();
        std::fs::create_dir_all(dir)?;
        std::fs::copy(to, &b).context(t!("не удалось сделать копию нынешнего файла, он не тронут"))?;
    }
    crate::plugin::write_atomic(to, &old)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(file: &str, time: u64) -> Spare {
        Spare { path: PathBuf::from(format!("{file}.{}.bak", utc_stamp(time))), file: file.into(), time, size: 10, rescue: false }
    }
    #[test]
    fn only_our_own_names_are_known() {
        let t = 1_766_590_200;
        let s = utc_stamp(t);
        assert_eq!(parse(&format!("My Mod.v2.esp.{s}.bak")), Some(("My Mod.v2.esp".into(), t, false)));
        assert_eq!(parse(&format!("My.esp.{s}-3.bak")), Some(("My.esp".into(), t, false)));
        assert_eq!(parse(&format!("My.esp.{s}.fkrec")).unwrap().2, true);
        for bad in ["My.esp.bak", "My.esp", &format!("My.esp.{s}x.bak"), &format!(".{s}.bak"), &format!("My.esp.{s}-.bak"), "My.esp.20261399-000000.bak", "Моды.zip"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
    #[test]
    fn the_first_the_latest_and_one_a_day_stay() {
        let now = 20_000 * DAY + 5000;
        let k = Keep { last: 3, all_days: 2, daily: 10 };
        // По шесть копий в день сорок дней подряд.
        let all: Vec<Spare> = (0..40).flat_map(|d| (0..6).map(move |i| at("My.esp", now - d * DAY - i * 600))).chain([at("Other.esp", now - 300 * DAY), at("Late.esp", now + 9000)]).collect();
        let go = stale(&all, &k, now);
        let stay: Vec<&Spare> = all.iter().filter(|s| !go.contains(s)).collect();
        let my = |v: &[&Spare]| v.iter().filter(|s| s.file == "My.esp").count();
        // Двое суток целиком, ещё восемь дней по одной и самая первая.
        assert_eq!(my(&stay), 6 + 6 + 8 + 1, "{:?}", stay.iter().map(|s| (now - s.time.min(now)) / DAY).collect::<Vec<_>>());
        assert!(stay.iter().any(|s| s.file == "Other.esp") && stay.iter().any(|s| s.file == "Late.esp"), "единственная копия остаётся");
        let first = all.iter().filter(|s| s.file == "My.esp").min_by_key(|s| s.time).unwrap();
        assert!(!go.contains(&first), "файл до ForgeKit");
        assert!(stale(&all, &Keep { last: 0, all_days: 0, daily: 0 }, now).iter().filter(|s| s.file == "My.esp").count() == 238, "даже при нулях остаются последняя и первая");
    }
    #[test]
    fn a_file_comes_back_and_the_present_one_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let (dir, to) = (d.path().join("backups"), d.path().join("My.esp"));
        std::fs::create_dir_all(dir.join("Scripts")).unwrap();
        std::fs::write(&to, "новое").unwrap();
        std::fs::write(dir.join("My.esp.20260101-000000.bak"), "старое").unwrap();
        std::fs::write(dir.join("Scripts").join("Q.psc.20260102-000000.bak"), "x").unwrap();
        std::fs::write(dir.join("заметка.txt"), "не трогать").unwrap();
        let v = list(&dir);
        assert_eq!(v.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["Q.psc", "My.esp"]);
        restore(&v[1], &to, &dir, 1_800_000_000).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "старое");
        let v = list(&dir);
        assert_eq!(std::fs::read_to_string(&v[0].path).unwrap(), "новое");
        let (n, size, bad) = clean(&v);
        assert!(n == 3 && size > 10 && bad.is_empty() && dir.join("заметка.txt").exists());
    }
}
