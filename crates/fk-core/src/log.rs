//! Журнал программы: что открыто, что сохранено, какие данные не распознаны, какие были ошибки.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
/// После этого размера начинается новый файл, прежний остаётся рядом с окончанием `.old`.
const LIMIT: u64 = 2 << 20;

/// Включить журнал. До этого вызова сообщения никуда не пишутся: так работают тесты и библиотечное использование.
pub fn init(dir: &Path) -> PathBuf {
    let p = dir.join("forgekit.log");
    let _ = std::fs::create_dir_all(dir);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
    p
}
pub fn info(t: impl AsRef<str>) {
    write("", t.as_ref());
}
pub fn warn(t: impl AsRef<str>) {
    write(t!("ВНИМАНИЕ "), t.as_ref());
}
pub fn error(t: impl AsRef<str>) {
    write(t!("ОШИБКА "), t.as_ref());
}
/// Неудача записи журнала работе программы не мешает.
fn write(level: &str, t: &str) {
    let f = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = f.as_ref() else { return };
    if std::fs::metadata(p).is_ok_and(|m| m.len() > LIMIT) {
        let _ = std::fs::rename(p, p.with_extension("log.old"));
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {level}{}", crate::env::utc_stamp(secs), t.replace('\n', " | "));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rotates_and_keeps_the_previous_file() {
        let t = tempfile::tempdir().unwrap();
        let p = super::init(t.path());
        std::fs::write(&p, vec![b'x'; super::LIMIT as usize + 1]).unwrap();
        super::warn("первая\nстрока");
        *super::FILE.lock().unwrap() = None;
        super::info("после выключения");
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.ends_with("ВНИМАНИЕ первая | строка\n") && s.lines().count() == 1, "{s}");
        assert_eq!(std::fs::metadata(t.path().join("forgekit.log.old")).unwrap().len(), super::LIMIT + 1);
    }
}
