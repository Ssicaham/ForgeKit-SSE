//! Окружение игры: папка Data, порядок загрузки, файлы строк.
use crate::bsa::Bsa;
use crate::plugin::{Bytes, Header, F_ESM};
use crate::strings::Strings;
use std::path::{Path, PathBuf};

pub const LANGS: &[&str] = &["russian", "english", "polish", "german", "french", "italian", "spanish", "czech", "japanese", "chinese"];
const OFFICIAL: &[&str] = &["Skyrim.esm", "Update.esm", "Dawnguard.esm", "HearthFires.esm", "Dragonborn.esm"];

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub enabled: bool,
    pub esm: bool,
    pub light: bool,
    pub masters: Vec<String>,
    /// Почему файл нельзя загрузить.
    pub error: Option<String>,
}

/// Плагины папки Data в порядке загрузки. `plugins_txt` — содержимое plugins.txt, если найден.
pub fn discover(data: &Path, plugins_txt: Option<&str>) -> std::io::Result<Vec<Found>> {
    let mut names: Vec<(String, std::time::SystemTime)> = vec![];
    for e in std::fs::read_dir(data)? {
        let e = e?;
        let n = e.file_name().to_string_lossy().into_owned();
        let l = n.to_lowercase();
        if [".esp", ".esm", ".esl"].iter().any(|x| l.ends_with(x)) && e.path().is_file() {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            names.push((n, t));
        }
    }
    // Файл Skyrim.ccc в корне игры перечисляет контент Creation Club: он грузится всегда.
    let ccc = data.parent().and_then(|p| std::fs::read_to_string(p.join("Skyrim.ccc")).ok()).unwrap_or_default();
    let fixed: Vec<String> = OFFICIAL.iter().map(|s| s.to_string()).chain(ccc.lines().map(|l| l.trim().to_string())).map(|s| s.to_lowercase()).collect();
    let listed: Vec<(String, bool)> = plugins_txt
        .unwrap_or("")
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| (l.trim_start_matches('*').to_lowercase(), l.starts_with('*')))
        .collect();
    let mut v: Vec<(usize, usize, std::time::SystemTime, Found)> = names
        .into_iter()
        .map(|(name, t)| {
            let l = name.to_lowercase();
            let head = Bytes::map(&data.join(&name)).and_then(|b| Header::read(&b));
            let (esm, light, masters, error) = match head {
                Ok((h, _)) => (
                    h.h.flags & F_ESM != 0 || l.ends_with(".esm") || l.ends_with(".esl"),
                    crate::session::is_light(&name, h.h.flags),
                    h.masters,
                    None,
                ),
                Err(e) => (false, false, vec![], Some(format!("{e:#}"))),
            };
            let fix = fixed.iter().position(|x| *x == l);
            let lst = listed.iter().position(|x| x.0 == l);
            let class = if fix.is_some() { 0 } else if esm { 1 } else { 2 };
            let enabled = fix.is_some() || lst.is_some_and(|i| listed[i].1);
            (class, fix.or(lst).unwrap_or(usize::MAX), t, Found { name, enabled, esm, light, masters, error })
        })
        .collect();
    v.sort_by(|a, b| (a.0, a.1, a.2, &a.3.name).cmp(&(b.0, b.1, b.2, &b.3.name)));
    Ok(v.into_iter().map(|x| x.3).collect())
}

/// Дополнить выбор мастерами (рекурсивно), сохранив порядок загрузки. Ошибка — имя недостающего мастера.
pub fn with_masters(all: &[Found], pick: &[String]) -> Result<Vec<String>, String> {
    let mut on = vec![false; all.len()];
    let mut stack: Vec<(String, String)> = pick.iter().map(|p| (p.clone(), String::new())).collect();
    while let Some((n, by)) = stack.pop() {
        let l = n.to_lowercase();
        let Some(i) = all.iter().position(|f| f.name.to_lowercase() == l) else {
            return Err(if by.is_empty() { tf!("не найден файл {n}") } else { tf!("{by}: не найден мастер-файл {n}") });
        };
        if let Some(e) = &all[i].error {
            return Err(format!("{}: {e}", all[i].name));
        }
        if !std::mem::replace(&mut on[i], true) {
            stack.extend(all[i].masters.iter().map(|m| (m.clone(), all[i].name.clone())));
        }
    }
    Ok(all.iter().zip(on).filter(|x| x.1).map(|x| x.0.name.clone()).collect())
}

/// Где искать plugins.txt (Steam и GOG).
pub fn plugins_txt() -> Option<String> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    ["Skyrim Special Edition", "Skyrim Special Edition GOG"]
        .iter()
        .find_map(|d| std::fs::read(base.join(d).join("plugins.txt")).ok())
        .map(|b| crate::strings::decode(&b))
}

/// Возможные папки Data: реестр, затем обычные места установки.
pub fn guess_data() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    for k in [r"HKLM\SOFTWARE\WOW6432Node\Bethesda Softworks\Skyrim Special Edition", r"HKLM\SOFTWARE\Bethesda Softworks\Skyrim Special Edition"] {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: без мелькания консоли.
        let out = std::process::Command::new("reg").args(["query", k, "/v", "installed path"]).creation_flags(0x0800_0000).output();
        if let Ok(o) = out {
            let t = String::from_utf8_lossy(&o.stdout).into_owned();
            if let Some(p) = t.split("REG_SZ").nth(1) {
                c.push(PathBuf::from(p.trim()));
            }
        }
    }
    for d in ["C", "D", "E", "F", "G"] {
        for p in [
            r"Program Files (x86)\Steam\steamapps\common",
            r"Steam\steamapps\common",
            r"SteamLibrary\steamapps\common",
            r"Games\Steam\steamapps\common",
            r"GOG Games",
        ] {
            c.push(PathBuf::from(format!(r"{d}:\{p}\Skyrim Special Edition")));
        }
    }
    c.into_iter().map(|p| p.join("Data")).find(|p| p.join("Skyrim.esm").is_file())
}

/// Папка настроек и резервных копий.
pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ForgeKit")
}

/// Язык интерфейса: выбранный раньше, а при первом запуске — по языку Windows.
pub fn language() -> fk_lang::Lang {
    match std::fs::read_to_string(config_dir().join("language.txt")).unwrap_or_default().trim() {
        "ru" => fk_lang::Lang::Russian,
        "en" => fk_lang::Lang::English,
        _ => fk_lang::by_system(&system_locale()),
    }
}
pub fn save_language(l: fk_lang::Lang) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir())?;
    std::fs::write(config_dir().join("language.txt"), if l == fk_lang::Lang::English { "en" } else { "ru" })
}
#[cfg(windows)]
fn system_locale() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // Младшие десять бит — сам язык, без страны.
    match unsafe { GetUserDefaultUILanguage() } & 0x3FF { 0x19 => "ru", 0x22 => "uk", 0x23 => "be", 0x3F => "kk", _ => "en" }.into()
}
#[cfg(not(windows))]
fn system_locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|x| !x.is_empty())).unwrap_or_default()
}

/// Архивы, где могут лежать таблицы строк.
pub fn string_archives(data: &Path) -> Vec<(String, Bsa)> {
    let Ok(rd) = std::fs::read_dir(data) else { return vec![] };
    let mut v: Vec<(String, Bsa)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            let skip = ["textures", "meshes", "voices", "sounds", "animations", "shaders"].iter().any(|x| n.contains(x));
            if !n.ends_with(".bsa") || skip {
                return None;
            }
            let b = Bsa::open(&e.path()).ok()?;
            let has = b.names().any(|f| f.starts_with("strings\\"));
            has.then_some((n, b))
        })
        .collect();
    // Патч важнее основного архива.
    v.sort_by_key(|(n, _)| (!n.contains("patch"), n.clone()));
    v
}

/// Таблицы строк плагина на одном языке: сначала отдельные файлы, затем архивы.
pub fn read_strings(data: &Path, plugin: &str, lang: &str, bsas: &[(String, Bsa)]) -> Strings {
    let stem = plugin.rsplit_once('.').map_or(plugin, |x| x.0).to_lowercase();
    let loose: Vec<(String, PathBuf)> = strings_dir(data)
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path())).collect())
        .unwrap_or_default();
    let mut s = Strings::default();
    for (t, ext) in crate::strings::TABLES {
        let f = format!("{stem}_{lang}.{ext}");
        let bytes = loose
            .iter()
            .find(|x| x.0 == f)
            .and_then(|x| std::fs::read(&x.1).ok())
            .or_else(|| bsas.iter().find_map(|(_, b)| b.read(&format!("strings\\{f}")).ok().flatten()));
        if let Some(b) = bytes {
            let _ = s.add_table(&b, t);
        }
    }
    s
}

/// Подпапка Data; если она уже есть, то с её настоящим написанием (важно вне Windows).
pub fn subdir(data: &Path, name: &str) -> PathBuf {
    std::fs::read_dir(data).into_iter().flatten().flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map_or_else(|| data.join(name), |e| e.path())
}

/// Папки исходников Papyrus по убыванию важности: у SE она одна, у модов часто встречается старая.
pub fn source_dirs(data: &Path) -> Vec<PathBuf> {
    vec![subdir(&subdir(data, "Source"), "Scripts"), subdir(&subdir(data, "Scripts"), "Source")]
}

pub fn strings_dir(data: &Path) -> Option<PathBuf> {
    ["Strings", "strings"].iter().map(|d| data.join(d)).find(|d| d.is_dir())
}

/// Строки на нужном языке, а если их нет — английские. Возвращает и язык, который нашёлся.
pub fn load_strings(data: &Path, plugin: &str, lang: &str, bsas: &[(String, Bsa)]) -> (String, Strings) {
    for l in [lang, "english"] {
        let s = read_strings(data, plugin, l, bsas);
        if !s.is_empty() {
            return (l.to_string(), s);
        }
    }
    (lang.to_string(), Strings::default())
}

/// ГГГГММДД-ЧЧММСС (UTC) из секунд Unix.
/// Обратно из записи `ГГГГММДД-ЧЧММСС`; `None` — это не время.
pub fn stamp_secs(t: &str) -> Option<u64> {
    let b = t.as_bytes();
    if b.len() != 15 || b[8] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, e: usize| t[a..e].parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(4, 6)?, n(6, 8)?);
    let (h, mi, s) = (n(9, 11)?, n(11, 13)?, n(13, 15)?);
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = u64::try_from(days * 86_400 + h * 3600 + mi * 60 + s).ok()?;
    // Тридцатое февраля и двадцать пятый час обратно уже не сойдутся.
    (utc_stamp(secs) == t).then_some(secs)
}
pub fn utc_stamp(secs: u64) -> String {
    let (days, t) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", t / 3600, t / 60 % 60, t % 60)
}
