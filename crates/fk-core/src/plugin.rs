//! Контейнер плагина: заголовок TES4, группы, записи, подзаписи. Без потерь: `encode(decode(x)) == x`.
use crate::Sig;
use anyhow::{bail, ensure, Context, Result};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

pub const F_ESM: u32 = 0x1;
pub const F_DELETED: u32 = 0x20;
pub const F_LOCALIZED: u32 = 0x80;
pub const F_LIGHT: u32 = 0x200;
/// Постоянная ссылка (у размещённых объектов и ячейки мира).
pub const F_PERSISTENT: u32 = 0x400;
pub const F_COMPRESSED: u32 = 0x40000;
/// Предел на распаковку одной записи: защита от повреждённых файлов.
const MAX_INFLATED: usize = 256 << 20;

pub enum Bytes {
    Map(memmap2::Mmap),
    Vec(Vec<u8>),
}
impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Map(m) => m,
            Bytes::Vec(v) => v,
        }
    }
}
impl Bytes {
    pub fn map(path: &Path) -> Result<Bytes> {
        let f = std::fs::File::open(path).with_context(|| tf!("не удалось открыть {}", path.display()))?;
        if f.metadata()?.len() == 0 {
            return Ok(Bytes::Vec(vec![]));
        }
        // SAFETY: файл открыт только на чтение; сам редактор отображённые файлы не меняет.
        Ok(Bytes::Map(unsafe { memmap2::Mmap::map(&f)? }))
    }
}

pub fn u16at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
pub fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sub {
    pub sig: Sig,
    pub data: Vec<u8>,
}
impl Sub {
    pub fn new(sig: &Sig, data: impl Into<Vec<u8>>) -> Sub {
        Sub { sig: *sig, data: data.into() }
    }
}

/// Заголовок записи (24 байта) без размера.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecHeader {
    pub sig: Sig,
    pub flags: u32,
    pub form_id: u32,
    pub vcs: u32,
    pub version: u16,
    pub unk: u16,
}
impl RecHeader {
    pub fn read(b: &[u8]) -> RecHeader {
        RecHeader {
            sig: b[0..4].try_into().unwrap(),
            flags: u32at(b, 8),
            form_id: u32at(b, 12),
            vcs: u32at(b, 16),
            version: u16at(b, 20),
            unk: u16at(b, 22),
        }
    }
}

/// Запись. `payload` — байты как в файле (возможно, сжатые), поэтому нетронутые записи не меняются.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rec {
    pub h: RecHeader,
    pub payload: Arc<[u8]>,
}
impl Rec {
    pub fn subs(&self) -> Result<Vec<Sub>> {
        decode_subs(&self.h, &self.payload)
    }
    /// Новое содержимое всегда хранится несжатым.
    pub fn with_subs(&self, subs: &[Sub]) -> Rec {
        let mut h = self.h;
        h.flags &= !F_COMPRESSED;
        Rec { h, payload: encode_subs(subs).into() }
    }
    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.h.sig);
        out.extend((self.payload.len() as u32).to_le_bytes());
        out.extend(self.h.flags.to_le_bytes());
        out.extend(self.h.form_id.to_le_bytes());
        out.extend(self.h.vcs.to_le_bytes());
        out.extend(self.h.version.to_le_bytes());
        out.extend(self.h.unk.to_le_bytes());
        out.extend(&self.payload[..]);
    }
}

pub fn inflate(p: &[u8]) -> Result<Vec<u8>> {
    ensure!(p.len() >= 4, t!("сжатая запись слишком короткая"));
    let n = u32at(p, 0) as usize;
    ensure!(n <= MAX_INFLATED, tf!("неправдоподобный размер сжатой записи: {n}"));
    let mut v = Vec::with_capacity(n);
    flate2::read::ZlibDecoder::new(&p[4..]).take(n as u64 + 1).read_to_end(&mut v).context(t!("ошибка zlib"))?;
    ensure!(v.len() == n, tf!("размер распакованной записи не совпал: {} вместо {n}", v.len()));
    Ok(v)
}

pub fn decode_subs(h: &RecHeader, payload: &[u8]) -> Result<Vec<Sub>> {
    if h.flags & F_COMPRESSED != 0 {
        split_subs(&inflate(payload)?)
    } else {
        split_subs(payload)
    }
}

/// Быстрый обход подзаписей без копирования.
pub fn walk_subs<'a>(b: &'a [u8], mut f: impl FnMut(Sig, &'a [u8]) -> bool) -> Result<()> {
    let (mut o, mut big) = (0, None);
    while o < b.len() {
        ensure!(o + 6 <= b.len(), t!("обрезанный заголовок подзаписи"));
        let sig: Sig = b[o..o + 4].try_into().unwrap();
        let n = u16at(b, o + 4) as usize;
        o += 6;
        if sig == *b"XXXX" {
            ensure!(n == 4 && o + 4 <= b.len(), t!("повреждённая подзапись XXXX"));
            big = Some(u32at(b, o) as usize);
            o += 4;
            continue;
        }
        let n = big.take().unwrap_or(n);
        ensure!(n <= b.len() - o, tf!("подзапись {} выходит за границу записи", crate::sig_str(sig)));
        if !f(sig, &b[o..o + n]) {
            return Ok(());
        }
        o += n;
    }
    ensure!(big.is_none(), t!("XXXX без последующей подзаписи"));
    Ok(())
}

pub fn split_subs(b: &[u8]) -> Result<Vec<Sub>> {
    let mut v = vec![];
    walk_subs(b, |sig, d| {
        v.push(Sub { sig, data: d.to_vec() });
        true
    })?;
    Ok(v)
}

pub fn encode_subs(subs: &[Sub]) -> Vec<u8> {
    let mut o = Vec::with_capacity(subs.iter().map(|s| s.data.len() + 6).sum());
    for s in subs {
        let n = s.data.len();
        if n > 0xFFFF {
            o.extend(b"XXXX\x04\x00");
            o.extend((n as u32).to_le_bytes());
        }
        o.extend(s.sig);
        o.extend((if n > 0xFFFF { 0 } else { n as u16 }).to_le_bytes());
        o.extend(&s.data);
    }
    o
}

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub h: RecHeader,
    pub version: f32,
    pub num_records: u32,
    pub next_id: u32,
    pub masters: Vec<String>,
    /// Все подзаписи TES4 в исходном порядке; HEDR/MAST/DATA пересобираются при записи.
    pub subs: Vec<Sub>,
}
impl Header {
    pub fn new(light: bool, version: f32) -> Header {
        Header {
            h: RecHeader { sig: *b"TES4", flags: if light { F_LIGHT } else { 0 }, form_id: 0, vcs: 0, version: 44, unk: 0 },
            version,
            num_records: 0,
            next_id: 0x800,
            masters: vec![],
            subs: vec![Sub::new(b"HEDR", vec![0; 12]), Sub::new(b"CNAM", *b"DEFAULT\0")],
        }
    }
    pub fn read(b: &[u8]) -> Result<(Header, usize)> {
        ensure!(b.len() >= 24 && &b[..4] == b"TES4", t!("это не плагин Skyrim (нет заголовка TES4)"));
        let end = 24 + u32at(b, 4) as usize;
        ensure!(end <= b.len(), t!("обрезанный заголовок плагина"));
        let h = RecHeader::read(b);
        let subs = decode_subs(&h, &b[24..end])?;
        let hedr = subs.iter().find(|s| s.sig == *b"HEDR").context(t!("нет HEDR"))?;
        ensure!(hedr.data.len() == 12, t!("HEDR неверного размера"));
        let version = f32::from_bits(u32at(&hedr.data, 0));
        if !(1.69..1.72).contains(&version) && version != 0.94 {
            bail!(tf!("версия плагина {version} — это не Skyrim (ожидается 0.94, 1.70 или 1.71)"));
        }
        let masters = subs.iter().filter(|s| s.sig == *b"MAST").map(|s| crate::strings::decode(cut(&s.data))).collect();
        let (n, id) = (u32at(&hedr.data, 4), u32at(&hedr.data, 8));
        Ok((Header { h, version, num_records: n, next_id: id, masters, subs }, end))
    }
    pub fn write(&self, out: &mut Vec<u8>) {
        let mut subs: Vec<Sub> = vec![];
        let old: Vec<String> =
            self.subs.iter().filter(|s| s.sig == *b"MAST").map(|s| crate::strings::decode(cut(&s.data))).collect();
        let masters = |v: &mut Vec<Sub>| {
            for m in &self.masters {
                v.push(Sub::new(b"MAST", [m.as_bytes(), b"\0"].concat()));
                v.push(Sub::new(b"DATA", vec![0; 8]));
            }
        };
        let mut done = false;
        // Без изменений мастеров их подзаписи остаются байт-в-байт.
        let same = old == self.masters;
        for s in &self.subs {
            match &s.sig {
                b"HEDR" => {
                    let mut d = self.version.to_le_bytes().to_vec();
                    d.extend(self.num_records.to_le_bytes());
                    d.extend(self.next_id.to_le_bytes());
                    subs.push(Sub::new(b"HEDR", d));
                }
                b"MAST" | b"DATA" if !same => {}
                sig => {
                    if !done && !same && !matches!(sig, b"CNAM" | b"SNAM") {
                        masters(&mut subs);
                        done = true;
                    }
                    subs.push(s.clone());
                }
            }
        }
        if !done && !same {
            masters(&mut subs);
        }
        Rec { h: self.h, payload: encode_subs(&subs).into() }.write(out);
    }
    pub fn text(&self, sig: &Sig) -> String {
        self.subs.iter().find(|s| s.sig == *sig).map(|s| crate::strings::decode(cut(&s.data))).unwrap_or_default()
    }
    pub fn set_text(&mut self, sig: &Sig, v: &str) {
        let data = [v.as_bytes(), b"\0"].concat();
        match self.subs.iter().position(|s| s.sig == *sig) {
            Some(i) if v.is_empty() && sig != b"CNAM" => {
                self.subs.remove(i);
            }
            Some(i) => self.subs[i].data = data,
            None if !v.is_empty() => {
                let at = if sig == b"CNAM" { 1 } else { 2.min(self.subs.len()) };
                self.subs.insert(at, Sub::new(sig, data));
            }
            None => {}
        }
    }
}

/// Срез до первого нулевого байта.
pub fn cut(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// Заголовок группы без размера.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupHeader {
    pub label: [u8; 4],
    pub kind: i32,
    pub stamp: u32,
    pub unk: u32,
}
impl GroupHeader {
    pub fn top(sig: Sig) -> Self {
        GroupHeader { label: sig, kind: 0, stamp: 0, unk: 0 }
    }
    /// Метка группы — FormID родителя (мир, ячейка, тема диалога).
    pub fn label_is_form(&self) -> bool {
        matches!(self.kind, 1 | 6 | 7 | 8 | 9 | 10)
    }
}

pub enum Ev<'a> {
    Group(GroupHeader),
    End,
    Rec { h: RecHeader, off: usize, payload: &'a [u8] },
}

/// Последовательный обход тела плагина с проверкой всех границ.
pub fn walk<'a>(b: &'a [u8], start: usize, mut f: impl FnMut(Ev<'a>) -> Result<()>) -> Result<()> {
    let mut o = start;
    let mut ends: Vec<usize> = vec![];
    loop {
        while ends.last() == Some(&o) {
            ends.pop();
            f(Ev::End)?;
        }
        let lim = *ends.last().unwrap_or(&b.len());
        if o == b.len() && ends.is_empty() {
            return Ok(());
        }
        ensure!(o + 24 <= lim, tf!("обрезанные данные по смещению {o:#X}"));
        let n = u32at(b, o + 4) as usize;
        if &b[o..o + 4] == b"GRUP" {
            ensure!(n >= 24 && n <= lim - o, tf!("группа выходит за границы по смещению {o:#X}"));
            ends.push(o + n);
            f(Ev::Group(GroupHeader {
                label: b[o + 8..o + 12].try_into().unwrap(),
                kind: u32at(b, o + 12) as i32,
                stamp: u32at(b, o + 16),
                unk: u32at(b, o + 20),
            }))?;
            o += 24;
        } else {
            ensure!(n <= lim - o - 24, tf!("запись выходит за границы по смещению {o:#X}"));
            f(Ev::Rec { h: RecHeader::read(&b[o..]), off: o, payload: &b[o + 24..o + 24 + n] })?;
            o += 24 + n;
        }
    }
}

/// Порядок групп верхнего уровня, в котором их пишет Creation Kit.
pub const GROUP_ORDER: &str = "GMST KYWD LCRT AACT TXST MICN GLOB CLAS FACT HDPT HAIR EYES RACE SOUN ASPC MGEF SCPT LTEX ENCH SPEL SCRL ACTI TACT ARMO BOOK CONT DOOR INGR LIGH MISC APPA STAT SCOL MSTT PWAT GRAS TREE CLDC FLOR FURN WEAP AMMO NPC_ PLYR LVLN KEYM ALCH IDLM NOTE COBJ PROJ HAZD SLGM LVLI WTHR CLMT SPGD RFCT REGN NAVI CELL REFR ACHR PMIS PARW PGRE PBEA PFLA PCON PBAR PHZD WRLD LAND NAVM TLOD DIAL INFO QUST IDLE PACK CSTY LSCR LVSP ANIO WATR EFSH TOFT EXPL DEBR IMGS IMAD FLST PERK BPTD ADDN AVIF CAMS CPTH VTYP MATT IPCT IPDS ARMA ECZN LCTN MESG RGDL DOBJ LGTM MUSC FSTP FSTS SMBN SMQN SMEN DLBR MUST DLVW WOOP SHOU EQUP RELA SCEN ASTP OTFT ARTO MATO MOVT SNDR DUAL SNCT SOPM COLL CLFM REVB LENS LSPR VOLI TALK";

pub fn group_rank(sig: Sig) -> usize {
    GROUP_ORDER.as_bytes().chunks(5).position(|c| c[..4] == sig).unwrap_or(usize::MAX)
}

/// Записать файл атомарно: временный файл рядом, fsync, переименование.
/// Сколько раз замену файла пришлось повторять: видно, мешает ли записи другая программа.
pub static RETRIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Поставить файл на место прежнего. Windows отказывает, пока прежний кто-то держит: антивирус проверяет только что
/// записанное, индексатор читает. Это проходит за доли секунды, поэтому пробуем ещё, но не дольше двух секунд.
pub(crate) fn swap(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut wait = 5;
    loop {
        match std::fs::rename(from, to) {
            // 5 — нет доступа, 32 и 33 — файл занят, 1224 — файл отображён в память.
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1224)) && wait < 1000 => {
                RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(wait));
                wait *= 2;
            }
            r => return r,
        }
    }
}
/// То же для большого файла, который может быть открыт этой же программой (архив, из которого рисуются модели).
/// Отображённый в память файл Windows заменить не даёт, а переименовать даёт: прежний отходит в сторону и удаляется,
/// как только его отпустят.
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let old = to.with_extension("fkold");
    let _ = std::fs::remove_file(&old);
    let Err(e) = swap(from, to) else { return Ok(()) };
    if std::fs::rename(to, &old).is_err() {
        return Err(e);
    }
    if let Err(e) = std::fs::rename(from, to) {
        std::fs::rename(&old, to)?;
        return Err(e);
    }
    let _ = std::fs::remove_file(&old);
    Ok(())
}
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("fktmp");
    let r = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        swap(&tmp, path)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.with_context(|| tf!("не удалось записать {}", path.display()))
}
