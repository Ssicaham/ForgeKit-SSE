//! Архивы BSA: чтение (версии 104 и 105) и запись (105, Skyrim SE).
use crate::plugin::{u32at, Bytes};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Bsa {
    data: Bytes,
    version: u32,
    flags: u32,
    /// (путь в нижнем регистре с «\», размер с флагом, смещение)
    files: Vec<(String, u32, u32)>,
}

impl Bsa {
    pub fn open(path: &Path) -> Result<Bsa> {
        let data = Bytes::map(path)?;
        ensure!(data.len() >= 36 && &data[..4] == b"BSA\0", tf!("не BSA: {}", path.display()));
        let version = u32at(&data, 4);
        ensure!(version == 104 || version == 105, tf!("неподдерживаемая версия BSA {version}"));
        let flags = u32at(&data, 12);
        ensure!(flags & 3 == 3, t!("архив без имён файлов"));
        let (nf, nfiles) = (u32at(&data, 16) as usize, u32at(&data, 20) as usize);
        let rec = if version == 105 { 24 } else { 16 };
        let get = |o: usize, n: usize| data.get(o..o + n).context(t!("обрезанный BSA"));
        let mut counts = vec![];
        for i in 0..nf {
            counts.push(u32at(get(36 + i * rec + 8, 4)?, 0) as usize);
        }
        let mut o = 36 + nf * rec;
        let mut files = Vec::with_capacity(nfiles.min(1 << 20));
        for c in counts {
            let l = get(o, 1)?[0] as usize;
            let dir = String::from_utf8_lossy(crate::plugin::cut(get(o + 1, l)?)).to_lowercase();
            o += 1 + l;
            for _ in 0..c {
                let r = get(o, 16)?;
                files.push((dir.clone(), u32at(r, 8), u32at(r, 12)));
                o += 16;
            }
        }
        for f in &mut files {
            let name = crate::plugin::cut(data.get(o..).context(t!("обрезанный BSA"))?);
            o += name.len() + 1;
            f.0 = format!("{}\\{}", f.0, String::from_utf8_lossy(name).to_lowercase());
        }
        Ok(Bsa { data, version, flags, files })
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.0.as_str())
    }
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.files.iter().position(|f| f.0 == name).map(|i| self.read_at(i)).transpose()
    }
    /// Сколько файл займёт распакованным.
    pub fn size_at(&self, i: usize) -> u64 {
        let Some((_, size, off)) = self.files.get(i) else { return 0 };
        let (packed, o, n) = ((self.flags & 4 != 0) != (size & OTHERWISE != 0), *off as usize, (size & 0x3FFF_FFFF) as usize);
        if !packed || self.flags & flag::EMBED != 0 {
            return n as u64;
        }
        self.data.get(o..o + 4).map_or(0, |b| u32at(b, 0) as u64)
    }
    /// Файл по номеру в `names()`.
    pub fn read_at(&self, i: usize) -> Result<Vec<u8>> {
        let (_, size, off) = self.files.get(i).context(t!("нет файла с таким номером"))?;
        let packed = (self.flags & 4 != 0) != (size & 0x4000_0000 != 0);
        let (o, n) = (*off as usize, (size & 0x3FFF_FFFF) as usize);
        let mut b = self.data.get(o..o + n).context(t!("файл вне архива"))?;
        if self.flags & 0x100 != 0 {
            let l = *b.first().context(t!("пустой файл"))? as usize;
            b = b.get(1 + l..).context(t!("повреждённое имя"))?;
        }
        if !packed {
            return Ok(b.to_vec());
        }
        ensure!(b.len() >= 4, t!("обрезанный сжатый файл"));
        let want = u32at(b, 0) as usize;
        let mut v = vec![];
        let lim = want as u64 + 1;
        if self.version == 105 {
            lz4_flex::frame::FrameDecoder::new(&b[4..]).take(lim).read_to_end(&mut v)?;
        } else {
            flate2::read::ZlibDecoder::new(&b[4..]).take(lim).read_to_end(&mut v)?;
        }
        if v.len() != want {
            bail!(t!("размер распакованного файла не совпал"));
        }
        Ok(v)
    }
}

/// Флаги архива.
pub mod flag {
    pub const DIRS: u32 = 1;
    pub const NAMES: u32 = 2;
    pub const PACKED: u32 = 4;
    /// Стоит у всех архивов игры, в которых есть модели.
    pub const KEEP: u32 = 0x80;
    pub const EMBED: u32 = 0x100;
}
/// Бит размера файла: сжат не так, как весь архив.
const OTHERWISE: u32 = 0x4000_0000;
/// Больше этого архив игра не читает: место файла — число со знаком.
pub const LIMIT: u64 = 0x7FFF_FFFF;

/// Свёртка имени, по которой игра ищет файл. `ext` — вместе с точкой; у папки пусто.
pub fn hash(stem: &str, ext: &str) -> u64 {
    let s = stem.as_bytes();
    let roll = |b: &[u8]| b.iter().fold(0u32, |h, c| h.wrapping_mul(0x1003F).wrapping_add(*c as u32));
    let n = s.len();
    if n == 0 {
        return 0;
    }
    let mut low = s[n - 1] as u32 | if n >= 3 { (s[n - 2] as u32) << 8 } else { 0 } | (n as u32 & 0xFF) << 16 | (s[0] as u32) << 24;
    low |= match ext {
        ".kf" => 0x80,
        ".nif" => 0x8000,
        ".dds" => 0x8080,
        ".wav" => 0x8000_0000,
        _ => 0,
    };
    let high = if n > 3 { roll(&s[1..n - 2]) } else { 0 }.wrapping_add(roll(ext.as_bytes()));
    (high as u64) << 32 | low as u64
}
/// Имя файла → свёртка.
fn hash_name(name: &str) -> u64 {
    let dot = name.rfind('.').unwrap_or(name.len());
    hash(&name[..dot], &name[dot..])
}
/// К какому виду содержимого относится файл: биты заголовка.
pub fn kind(path: &str) -> u32 {
    let ext = path.rsplit_once('.').map_or("", |x| x.1);
    match () {
        _ if path.starts_with("sound\\voice\\") => 0x10,
        _ if path.starts_with("trees\\") => 0x40,
        _ if path.starts_with("shaders") => 0x20,
        _ if ext == "nif" || ext == "tri" || ext == "btr" || ext == "bto" || ext == "btt" => 1,
        _ if ext == "dds" => 2,
        _ if ext == "swf" || path.starts_with("interface\\") => 4,
        _ if matches!(ext, "wav" | "xwm" | "fuz" | "lip") => 8,
        _ => 0x100,
    }
}
/// То, что ни в одном архиве игры не сжато: звук, тексты, скрипты, меню.
fn plain(path: &str) -> bool {
    matches!(path.rsplit_once('.').map_or("", |x| x.1), "wav" | "xwm" | "fuz" | "lip" | "mp3" | "ogg" | "bik" | "strings" | "dlstrings" | "ilstrings" | "seq" | "pex" | "psc" | "swf" | "gfx" | "txt")
}
/// Откуда взять содержимое.
#[derive(Clone)]
pub enum From {
    File(PathBuf),
    Bytes(Vec<u8>),
    /// Файл другого архива.
    Archive(Arc<Bsa>, usize),
}
impl std::fmt::Debug for From {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            From::File(p) => write!(f, "{}", p.display()),
            From::Bytes(b) => write!(f, "{}", tf!("байт {}", b.len())),
            From::Archive(_, i) => write!(f, "{}", tf!("из архива, {i}")),
        }
    }
}
impl From {
    pub fn read(&self) -> Result<Vec<u8>> {
        match self {
            From::File(p) => std::fs::read(p).with_context(|| tf!("не читается {}", p.display())),
            From::Bytes(b) => Ok(b.clone()),
            From::Archive(a, i) => a.read_at(*i),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub files: usize,
    pub bytes: u64,
    /// Сколько занимали файлы до упаковки.
    pub plain: u64,
}
/// Можно ли положить такой путь в архив: игра понимает только латиницу и путь с папкой.
pub fn fits(path: &str) -> bool {
    path.is_ascii() && path.contains('\\') && !path.starts_with('\\') && !path.ends_with('\\') && path.split('\\').all(|x| !x.is_empty() && x != ".." && x.len() < 255) && path.len() < 260
}

/// Записать архив. Пути — внутри `Data`, с «\\». `tick` получает число готовых файлов и может остановить работу.
/// Архив собирается рядом, проверяется целиком и только потом встаёт на место.
pub fn write(to: &Path, files: &[(String, From)], pack: bool, tick: &(dyn Fn(usize) -> bool + Sync)) -> Result<Written> {
    ensure!(!files.is_empty(), t!("упаковывать нечего"));
    // Папка → имя файла → источник; порядок в архиве задают свёртки.
    let mut dirs: BTreeMap<(u64, String), BTreeMap<(u64, String), &From>> = BTreeMap::new();
    for (p, f) in files {
        let l = p.to_lowercase().replace('/', "\\");
        ensure!(fits(&l), tf!("путь «{p}» игра в архиве не найдёт: нужны латинские буквы и папка"));
        let (d, n) = l.rsplit_once('\\').unwrap();
        let old = dirs.entry((hash(d, ""), d.into())).or_default().insert((hash_name(n), n.into()), f);
        ensure!(old.is_none(), tf!("файл {l} указан дважды"));
    }
    for (d, v) in &dirs {
        let mut last = None;
        for (h, n) in v.keys() {
            ensure!(last != Some(*h), tf!("в папке {} у двух файлов одинаковая свёртка имени, один из них — {n}. Переименуйте его", d.1));
            last = Some(*h);
        }
    }
    let names: usize = dirs.values().flat_map(|v| v.keys()).map(|k| k.1.len() + 1).sum();
    let tops: usize = dirs.keys().map(|k| k.1.len() + 1).sum();
    let count: usize = dirs.values().map(|v| v.len()).sum();
    let head = 36 + dirs.len() * 24 + tops + dirs.len() + count * 16 + names;
    let tmp = to.with_extension("fktmp");
    let work = || -> Result<Written> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp).with_context(|| tf!("не удалось создать {}", tmp.display()))?);
        out.write_all(&vec![0; head])?;
        let all: Vec<(&str, &str, &From)> = dirs.iter().flat_map(|(d, v)| v.iter().map(move |(n, f)| (d.1.as_str(), n.1.as_str(), *f))).collect();
        let mut place: Vec<(u32, u32)> = Vec::with_capacity(all.len());
        let (mut at, mut plain_size) = (head as u64, 0u64);
        // Сжимаем пачками: памяти нужно не больше, чем на одну пачку.
        for group in all.chunks(64) {
            let ready: Vec<Result<(Vec<u8>, bool, u64)>> = group.par_iter().map(|(d, n, f)| {
                let b = f.read()?;
                let size = b.len() as u64;
                ensure!(size < OTHERWISE as u64, tf!("файл {d}\\{n} больше гигабайта"));
                if pack && !b.is_empty() && !plain(n) {
                    let mut e = lz4_flex::frame::FrameEncoder::with_frame_info(lz4_flex::frame::FrameInfo::new().block_size(match b.len() {
                        // Самый малый кусок, в который файл помещается целиком: так сжаты архивы игры.
                        0..=0x1_0000 => lz4_flex::frame::BlockSize::Max64KB,
                        0x1_0001..=0x4_0000 => lz4_flex::frame::BlockSize::Max256KB,
                        0x4_0001..=0x10_0000 => lz4_flex::frame::BlockSize::Max1MB,
                        _ => lz4_flex::frame::BlockSize::Max4MB,
                    }).block_mode(lz4_flex::frame::BlockMode::Independent), vec![]);
                    e.write_all(&b)?;
                    let c = e.finish()?;
                    // Выгоды нет — файл лежит как есть.
                    if c.len() + 4 < b.len() {
                        return Ok(([&(b.len() as u32).to_le_bytes()[..], &c].concat(), true, size));
                    }
                }
                Ok((b, false, size))
            }).collect();
            for r in ready {
                let (b, packed, size) = r?;
                ensure!(at + b.len() as u64 <= LIMIT, t!("архив вышел бы больше двух гигабайт, такой игра не прочитает. Разделите файлы на два плагина"));
                place.push((b.len() as u32 | if packed != pack { OTHERWISE } else { 0 }, at as u32));
                out.write_all(&b)?;
                at += b.len() as u64;
                plain_size += size;
            }
            ensure!(tick(place.len()), t!("упаковка отменена"));
        }
        let kinds = all.iter().fold(0, |k, (d, n, _)| k | kind(&format!("{d}\\{n}")));
        let flags = flag::DIRS | flag::NAMES | if pack { flag::PACKED } else { 0 } | if kinds & 1 != 0 { flag::KEEP } else { 0 };
        let mut h = b"BSA\0".to_vec();
        for x in [105, 36, flags, dirs.len() as u32, count as u32, tops as u32, names as u32, kinds] {
            h.extend(x.to_le_bytes());
        }
        // Место списка файлов папки игра считает вместе с длиной всех имён.
        let mut o = 36 + dirs.len() * 24;
        for (d, v) in &dirs {
            h.extend(d.0.to_le_bytes());
            h.extend((v.len() as u32).to_le_bytes());
            h.extend([0; 4]);
            h.extend(((o + names) as u64).to_le_bytes());
            o += 2 + d.1.len() + v.len() * 16;
        }
        let mut p = place.iter();
        for (d, v) in &dirs {
            h.push(d.1.len() as u8 + 1);
            h.extend(d.1.as_bytes());
            h.push(0);
            for n in v.keys() {
                let (size, off) = p.next().unwrap();
                h.extend(n.0.to_le_bytes());
                h.extend(size.to_le_bytes());
                h.extend(off.to_le_bytes());
            }
        }
        for n in dirs.values().flat_map(|v| v.keys()) {
            h.extend(n.1.as_bytes());
            h.push(0);
        }
        ensure!(h.len() == head, t!("заголовок архива посчитан неверно"));
        out.seek(SeekFrom::Start(0))?;
        out.write_all(&h)?;
        out.flush()?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        // Читаем обратно каждый файл: ошибка на диске или в сжатии не должна уйти в мод.
        let b = Bsa::open(&tmp)?;
        ensure!(b.files.len() == all.len(), tf!("проверка архива не прошла: файлов {} вместо {}", b.files.len(), all.len()));
        (0..all.len()).into_par_iter().try_for_each(|i| -> Result<()> {
            let (d, n, f) = all[i];
            ensure!(b.files[i].0 == format!("{d}\\{n}") && b.read_at(i)? == f.read()?, tf!("проверка архива не прошла: {d}\\{n}"));
            Ok(())
        })?;
        Ok(Written { files: count, bytes: at, plain: plain_size })
    };
    let r = work().and_then(|w| crate::plugin::swap(&tmp, to).with_context(|| tf!("не удалось записать {}", to.display())).map(|_| w));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashes_follow_the_known_rule() {
        // Последняя буква, предпоследняя, длина, первая; дальше — свёртка середины и расширения.
        assert_eq!(hash("meshes", ""), hash("meshes", ""));
        let h = hash("meshes", "");
        assert_eq!((h as u8, (h >> 8) as u8, (h >> 16) as u8, (h >> 24) as u8), (b's', b'e', 6, b'm'));
        assert_eq!((h >> 32) as u32, b"esh".iter().fold(0u32, |x, c| x.wrapping_mul(0x1003F) + *c as u32));
        assert_eq!((hash("ab", "") >> 8) as u8, 0, "у коротких имён предпоследней буквы нет");
        assert_eq!(hash("a", ".nif") as u32 & 0xFFFF, 0x8000 | b'a' as u32);
        assert_eq!(hash("a", ".dds") as u32 & 0xFFFF, 0x8080 | b'a' as u32);
    }
    #[test]
    fn an_archive_is_written_checked_and_read_back() {
        let t = tempfile::tempdir().unwrap();
        let to = t.path().join("My Mod.bsa");
        // Настоящий шум: у простого умножения на число байты повторяются, и LZ4 их сжимает.
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let noise: Vec<u8> = (0..5000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 32) as u8 }).collect();
        let files: Vec<(String, From)> = vec![
            ("Meshes\\My\\Sword.nif".into(), From::Bytes(vec![7; 300_000])),
            ("meshes/my/shield.nif".into(), From::Bytes(noise.clone())),
            ("Textures\\My\\Sword.dds".into(), From::Bytes(b"dds dds dds dds dds dds dds dds dds".repeat(9))),
            ("Sound\\FX\\a.wav".into(), From::Bytes(vec![0; 9000])),
            ("Scripts\\empty.pex".into(), From::Bytes(vec![])),
        ];
        let w = write(&to, &files, true, &|_| true).unwrap();
        assert_eq!((w.files, w.plain), (5, 300_000 + 5000 + 315 + 9000));
        assert!(w.bytes < 20_000 && std::fs::metadata(&to).unwrap().len() == w.bytes, "{w:?}");
        let b = Bsa::open(&to).unwrap();
        assert_eq!(b.names().count(), 5);
        assert_eq!(b.read("meshes\\my\\shield.nif").unwrap().unwrap(), noise);
        assert_eq!(b.read("sound\\fx\\a.wav").unwrap().unwrap(), vec![0; 9000]);
        let size = |n: &str| b.files.iter().find(|f| f.0 == n).unwrap().1;
        assert!(size("sound\\fx\\a.wav") & OTHERWISE != 0 && size("meshes\\my\\shield.nif") & OTHERWISE != 0 && size("meshes\\my\\sword.nif") & OTHERWISE == 0, "звук и то, что не сжимается, лежат как есть");
        // Папки и файлы в них — по возрастанию свёртки: иначе игра их не найдёт.
        let d = std::fs::read(&to).unwrap();
        let q = |o: usize| u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
        assert!((0..3).all(|i| q(36 + i * 24) < q(60 + i * 24)));
        // Место списка файлов первой папки указывает на её имя.
        let first = q(36 + 16) as usize - u32at(&d, 28) as usize;
        assert_eq!(first, 36 + 4 * 24);
        assert!(!t.path().join("My Mod.fktmp").exists());
    }
    #[test]
    fn a_bad_list_leaves_the_old_archive_alone() {
        let t = tempfile::tempdir().unwrap();
        let to = t.path().join("a.bsa");
        std::fs::write(&to, "прежний").unwrap();
        let one = |p: &str| (p.to_string(), From::Bytes(vec![1; 10]));
        for bad in [vec![one("меч.nif")], vec![one("meshes\\меч.nif")], vec![one("root.nif")], vec![one("a\\b.nif"), one("A/B.nif")], vec![("a\\b.nif".into(), From::File(t.path().join("нет")))], vec![]] {
            assert!(write(&to, &bad, true, &|_| true).is_err(), "{bad:?}");
        }
        assert!(write(&to, &[one("a\\b.nif")], true, &|_| false).is_err(), "отмена");
        assert_eq!((std::fs::read_to_string(&to).unwrap(), std::fs::read_dir(t.path()).unwrap().count()), ("прежний".into(), 1));
    }
}
