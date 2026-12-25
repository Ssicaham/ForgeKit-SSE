//! Тексты, которые видит игрок: найти, заменить, выгрузить для перевода и загрузить обратно.
use crate::plugin::*;
use crate::schema::{schema, Item, Ty};
use crate::session::*;
use crate::tree::{self, Kind, Val};
use crate::Sig;
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::OnceLock;

/// Один текст: запись, поле и подпись поля.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub key: Key,
    pub path: String,
    pub label: String,
    pub text: String,
}

/// Подзаписи с текстом для игрока, по типам записей.
fn carriers() -> &'static FxHashMap<Sig, FxHashSet<Sig>> {
    static C: OnceLock<FxHashMap<Sig, FxHashSet<Sig>>> = OnceLock::new();
    C.get_or_init(|| {
        fn has(t: &Ty) -> bool {
            match t {
                Ty::LStr => true,
                Ty::Struct(f) => f.iter().any(|f| has(&f.ty)),
                Ty::Array(t) | Ty::CArray(t) | Ty::CArray2(t) | Ty::NArray(_, t) => has(t),
                Ty::VUnion(_, v) => v.iter().any(has),
                Ty::Union(_, v) => v.iter().any(|x| has(&x.1)),
                _ => false,
            }
        }
        fn go(l: &[Item], out: &mut FxHashSet<Sig>) {
            for i in l {
                match i {
                    Item::Sub { sig, field, .. } => { if has(&field.ty) { out.insert(*sig); } }
                    Item::Repeat { items, .. } | Item::Section { items, .. } => go(items, out),
                }
            }
        }
        schema().records.iter().map(|r| { let mut s = FxHashSet::default(); go(&r.items, &mut s); (r.sig, s) }).filter(|x| !x.1.is_empty()).collect()
    })
}

/// Заменить все вхождения. `None` — нечего менять.
pub fn swap(text: &str, find: &str, to: &str, case: bool, whole: bool) -> Option<String> {
    let low = |c: char| if case { c } else { c.to_lowercase().next().unwrap_or(c) };
    let (t, f): (Vec<char>, Vec<char>) = (text.chars().collect(), find.chars().map(low).collect());
    if f.is_empty() || t.len() < f.len() {
        return None;
    }
    let word = |i: usize| t.get(i).is_some_and(|c| c.is_alphanumeric());
    let (mut out, mut i, mut any) = (String::new(), 0, false);
    while i < t.len() {
        let fits = i + f.len() <= t.len() && (0..f.len()).all(|k| low(t[i + k]) == f[k]);
        let alone = !whole || !(i > 0 && word(i - 1) && word(i)) && !(word(i + f.len()) && word(i + f.len() - 1));
        if fits && alone {
            out.push_str(to);
            i += f.len();
            any = true;
        } else {
            out.push(t[i]);
            i += 1;
        }
    }
    any.then_some(out)
}

/// Таблица с табуляцией. Переводы строк внутри ячейки пишутся как `\n`: так файл открывает любая программа.
#[derive(Default)]
pub struct Table(pub String);
impl Table {
    pub fn new(head: &[&str]) -> Table {
        let mut t = Table::default();
        t.row(head);
        t
    }
    pub fn row<T: AsRef<str>>(&mut self, cells: &[T]) {
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                self.0.push('\t');
            }
            let c = c.as_ref().replace('\\', "\\\\").replace("\r\n", "\\n").replace(['\n', '\r'], "\\n").replace('\t', "\\t");
            // Кавычка в начале заставила бы табличную программу склеить строки.
            if c.starts_with('"') { self.0.push_str(&format!("\"{}\"", c.replace('"', "\"\""))) } else { self.0.push_str(&c) }
        }
        self.0.push_str("\r\n");
    }
    pub fn rows(&self) -> usize {
        self.0.lines().count().saturating_sub(1)
    }
    /// Прочитать таблицу, в том числе сохранённую табличной программой: кавычки, UTF-16, старые кодировки.
    pub fn read(b: &[u8]) -> Vec<Vec<String>> {
        let t = match b {
            [0xFF, 0xFE, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect::<Vec<_>>()),
            [0xEF, 0xBB, 0xBF, r @ ..] => String::from_utf8_lossy(r).into_owned(),
            _ => crate::strings::decode(b),
        };
        let (mut out, mut row, mut cell) = (vec![], vec![], String::new());
        let (mut quoted, mut start) = (false, true);
        let mut it = t.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '"' if quoted && it.peek() == Some(&'"') => { cell.push('"'); it.next(); }
                '"' if quoted => quoted = false,
                '"' if start => quoted = true,
                '\t' if !quoted => { row.push(std::mem::take(&mut cell)); start = true; continue }
                '\r' if !quoted => continue,
                '\n' if !quoted => { row.push(std::mem::take(&mut cell)); out.push(std::mem::take(&mut row)); start = true; continue }
                c => cell.push(c),
            }
            start = false;
        }
        if !cell.is_empty() || !row.is_empty() { row.push(cell); out.push(row) }
        for c in out.iter_mut().flatten() {
            if c.contains('\\') {
                let mut o = String::new();
                let mut it = c.chars();
                while let Some(x) = it.next() { if x == '\\' { match it.next() { Some('n') => o.push('\n'), Some('t') => o.push('\t'), Some(y) => { if y != '\\' { o.push('\\') } o.push(y) } None => o.push('\\') } } else { o.push(x) } }
                *c = o;
            }
        }
        out
    }
}

const HEAD: [&str; 6] = ["PLUGIN", "FORM ID", "EDITOR ID", "FIELD", "ORIGINAL", "TEXT"];

/// Итог загрузки переводов.
#[derive(Default, Debug, PartialEq)]
pub struct Loaded {
    pub changed: usize,
    pub same: usize,
    /// Строки, которые не подошли, и почему.
    pub odd: Vec<String>,
}

impl Session {
    /// Записи, которые есть у игрока на виду: своего плагина или всей сборки.
    fn holders(&self, mine: bool) -> Vec<Key> {
        let c = carriers();
        let mut v: Vec<Key> = self.active.records.iter().filter(|(_, r)| c.contains_key(&r.h.sig) && r.h.flags & F_DELETED == 0).map(|x| *x.0).collect();
        if !mine {
            v.extend(self.base.entries.iter().filter(|e| c.contains_key(&e.sig)).map(|e| e.key));
        }
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Все непустые тексты в порядке записей.
    pub fn texts(&self, mine: bool) -> Vec<Text> {
        let c = carriers();
        self.holders(mine).into_par_iter().flat_map_iter(|k| {
            let mut v = vec![];
            let Some(set) = self.sig_of(k).and_then(|s| c.get(&s)) else { return v };
            // Полный разбор нужен немногим: у большинства размещённых объектов имени нет.
            let mut any = false;
            let gone = self.peek(k, &mut |s, _| { any |= set.contains(&s); !any }).is_none_or(|(_, h)| h.flags & F_DELETED != 0);
            if !any || gone { return v }
            let Ok((_, d)) = self.decode_winner(k) else { return v };
            tree::leaves(&d.nodes, &mut |p, n| if let Kind::Leaf(Ty::LStr, x) = &n.kind {
                let t = match x { Val::Str(t) => t, Val::LStr(_, Some(t)) => t, _ => return };
                if !t.is_empty() { v.push(Text { key: k, path: p.into(), label: n.label.to_string(), text: t.clone() }) }
            });
            v
        }).collect()
    }
    /// Записать новые тексты одним шагом отмены.
    pub fn retext(&mut self, list: &[(Key, String, String)]) -> Result<usize> {
        self.txn(tf!("Тексты ({})", list.len()), None, |s| {
            for (k, p, t) in list {
                s.apply_ops(*k, &[EOp::Set(p.clone(), EVal::Val(Val::Str(t.clone())))]).with_context(|| format!("{}: {p}", s.describe(*k)))?;
            }
            Ok(list.len())
        })
    }
    /// Таблица для переводчика: правится последний столбец.
    pub fn texts_out(&self, mine: bool) -> Table {
        let mut t = Table::new(&HEAD);
        for x in self.texts(mine) {
            let e = self.row(x.key).map_or(String::new(), |r| r.edid.to_string());
            t.row(&[&self.plugin(key_plugin(x.key)).name, &format!("{:06X}", key_id(x.key)), &e, &x.path, &x.text, &x.text]);
        }
        t
    }
    /// Какие тексты поменяла таблица. Строка, у которой прежний текст уже другой, не применяется.
    pub fn texts_in(&self, b: &[u8]) -> Result<(Vec<(Key, String, String)>, Loaded)> {
        let rows = Table::read(b);
        let head = rows.first().context(t!("файл пуст"))?;
        let col = |n: &str| head.iter().position(|h| h.trim().eq_ignore_ascii_case(n)).with_context(|| tf!("в первой строке нет столбца {n}: это таблица из «Тексты → Выгрузить»?"));
        let (cp, ci, cf, co, ct) = (col("PLUGIN")?, col("FORM ID")?, col("FIELD")?, col("ORIGINAL")?, col("TEXT")?);
        let plugins: FxHashMap<String, u16> = self.base.plugins.iter().enumerate().map(|(i, p)| (p.name.to_lowercase(), i as u16)).chain([(self.active_name().to_lowercase(), self.active.idx)]).collect();
        let (mut out, mut l) = (vec![], Loaded::default());
        let mut seen: FxHashMap<Key, Option<tree::Decoded>> = FxHashMap::default();
        for (n, r) in rows.iter().enumerate().skip(1) {
            let get = |c: usize| r.get(c).map_or("", |x| x.as_str());
            if r.iter().all(|c| c.trim().is_empty()) { continue }
            let mut odd = |t: String| l.odd.push(tf!("строка {}: {t}", n + 1));
            let Some(&p) = plugins.get(&get(cp).trim().to_lowercase()) else { odd(tf!("нет плагина {}", get(cp))); continue };
            let Ok(id) = u32::from_str_radix(get(ci).trim(), 16) else { odd(tf!("неверный номер {}", get(ci))); continue };
            let k = key(p, id);
            if get(ct) == get(co) { l.same += 1; continue }
            let d = seen.entry(k).or_insert_with(|| self.decode_winner(k).ok().map(|x| x.1));
            let now = match d.as_ref().and_then(|d| tree::find(&d.nodes, get(cf))).map(|n| &n.kind) {
                Some(Kind::Leaf(Ty::LStr, Val::Str(t))) => t.clone(),
                Some(Kind::Leaf(Ty::LStr, Val::LStr(_, t))) => t.clone().unwrap_or_default(),
                _ => { odd(tf!("нет текста {} у {}", get(cf), self.describe(k))); continue }
            };
            let flat = |t: &str| t.replace("\r\n", "\n");
            if flat(&now) == flat(get(ct)) { l.same += 1; continue }
            if flat(&now) != flat(get(co)) { odd(tf!("текст {} уже изменён после выгрузки", self.describe(k))); continue }
            // Игра хранит переводы строк парой знаков там, где они так и были.
            let t = if now.contains("\r\n") { flat(get(ct)).replace('\n', "\r\n") } else { get(ct).to_string() };
            out.push((k, get(cf).to_string(), t));
        }
        l.changed = out.len();
        ensure!(l.changed + l.same + l.odd.len() > 0, t!("в таблице нет строк"));
        Ok((out, l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_respects_case_and_words() {
        assert_eq!(swap("Меч и мечник. МЕЧ!", "меч", "топор", false, true).unwrap(), "топор и мечник. топор!");
        assert_eq!(swap("Меч и мечник", "меч", "топор", true, false).unwrap(), "Меч и топорник");
        assert_eq!(swap("abc", "x", "y", false, false), None);
        assert_eq!(swap("(sword)", "sword", "axe", false, true).unwrap(), "(axe)");
        assert_eq!(swap("a.b", ".", "", false, true).unwrap(), "ab");
    }
    #[test]
    fn table_survives_any_text() {
        let odd = ["\"кавычки\" и\tтабуляция", "две\r\nстроки", "путь\\new", "", "конец\\", "\"", " пробелы "];
        let mut t = Table::new(&["A", "B"]);
        odd.iter().for_each(|x| t.row(&["k", x]));
        let r = Table::read(t.0.as_bytes());
        assert_eq!(r.len(), odd.len() + 1);
        for (r, x) in r[1..].iter().zip(odd) {
            assert_eq!(r[1], x.replace("\r\n", "\n"));
        }
        // Табличная программа сохраняет в UTF-16 и берёт в кавычки.
        let u: Vec<u8> = [0xFFu8, 0xFE].into_iter().chain("A\tB\r\nk\t\"сказал \"\"да\"\"\"\r\n".encode_utf16().flat_map(|c| c.to_le_bytes())).collect();
        assert_eq!(Table::read(&u)[1][1], "сказал \"да\"");
    }
}
