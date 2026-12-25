//! Таблицы строк локализованных плагинов и кодировки.
use crate::plugin::{cut, u32at};
use crate::Sig;
use anyhow::{ensure, Result};
use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicBool, Ordering};

static CP1251: AtomicBool = AtomicBool::new(true);

/// Кодовая страница для не-UTF-8 строк (старые плагины): 1251 или 1252.
pub fn set_legacy_cyrillic(on: bool) {
    CP1251.store(on, Ordering::Relaxed);
}
fn legacy() -> &'static encoding_rs::Encoding {
    if CP1251.load(Ordering::Relaxed) { encoding_rs::WINDOWS_1251 } else { encoding_rs::WINDOWS_1252 }
}

/// UTF-8, а если байты им не являются — однобайтная кодировка.
pub fn decode(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => legacy().decode_without_bom_handling(b).0.into_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Strings,
    Dl,
    Il,
}
pub const TABLES: [(Table, &str); 3] = [(Table::Strings, "strings"), (Table::Dl, "dlstrings"), (Table::Il, "ilstrings")];

/// В какой таблице лежит строка: правила те же, что в xEdit.
pub fn table_of(rec: Sig, sub: Sig) -> Table {
    match (&rec, &sub) {
        (_, b"DESC") if rec != *b"LSCR" => Table::Dl,
        (b"QUST" | b"BOOK", b"CNAM") => Table::Dl,
        (b"INFO", _) if sub != *b"RNAM" => Table::Il,
        _ => Table::Strings,
    }
}

/// Строки одного плагина на одном языке. Хранятся исходные байты, чтобы нетронутое не перекодировать.
#[derive(Default, Clone)]
pub struct Strings {
    map: [FxHashMap<u32, Box<[u8]>>; 3],
}
impl Strings {
    /// В .dlstrings/.ilstrings перед текстом стоит длина.
    pub fn add_table(&mut self, b: &[u8], t: Table) -> Result<()> {
        ensure!(b.len() >= 8, t!("файл строк слишком короткий"));
        let n = u32at(b, 0) as usize;
        let base = n.checked_mul(8).and_then(|x| x.checked_add(8)).unwrap_or(usize::MAX);
        ensure!(base <= b.len(), t!("повреждённый каталог строк"));
        let map = &mut self.map[t as usize];
        map.reserve(n);
        for i in 0..n {
            let id = u32at(b, 8 + i * 8);
            let mut o = base + u32at(b, 12 + i * 8) as usize;
            if t != Table::Strings {
                o += 4;
            }
            ensure!(o <= b.len(), tf!("строка {id:X} вне файла"));
            map.insert(id, cut(&b[o..]).into());
        }
        Ok(())
    }
    pub fn get(&self, id: u32) -> Option<String> {
        self.map.iter().find_map(|m| m.get(&id)).map(|b| decode(b))
    }
    pub fn contains(&self, id: u32) -> bool {
        self.map.iter().any(|m| m.contains_key(&id))
    }
    pub fn max_id(&self) -> u32 {
        self.map.iter().flat_map(|m| m.keys()).copied().max().unwrap_or(0)
    }
    pub fn len(&self) -> usize {
        self.map.iter().map(|m| m.len()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Заменить или добавить строку. Кодировка — та же, что у остальных строк таблицы.
    pub fn set(&mut self, id: u32, t: Table, s: &str) {
        let old = self.map.iter().position(|m| m.contains_key(&id));
        let m = &mut self.map[old.unwrap_or(t as usize)];
        let single = m.values().take(4000).any(|b| std::str::from_utf8(b).is_err());
        let bytes = if single { legacy().encode(s).0.into_owned() } else { s.as_bytes().to_vec() };
        m.insert(id, bytes.into());
    }
    pub fn write(&self, t: Table) -> Vec<u8> {
        let mut v: Vec<_> = self.map[t as usize].iter().collect();
        v.sort_by_key(|x| *x.0);
        let (mut dir, mut data) = (vec![], vec![]);
        for (id, s) in &v {
            dir.extend(id.to_le_bytes());
            dir.extend((data.len() as u32).to_le_bytes());
            if t != Table::Strings {
                data.extend((s.len() as u32 + 1).to_le_bytes());
            }
            data.extend(&s[..]);
            data.push(0);
        }
        [&(v.len() as u32).to_le_bytes()[..], &(data.len() as u32).to_le_bytes(), &dir, &data].concat()
    }
}
