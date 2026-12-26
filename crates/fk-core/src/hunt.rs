//! Поиск размещённых объектов во всём мире или во всей игре.
use crate::plugin::F_DELETED;
use crate::session::{Key, Session, WORLD_SIGS};
use crate::sig_str;
use crate::strings::decode;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Found {
    pub cell: Key,
    pub key: Key,
    pub base: Option<Key>,
}
impl Session {
    /// Объекты, у которых все слова нашлись в имени или типе базового объекта, в своём имени или в FormID.
    /// `world` — искать только в этом мире.
    pub fn hunt(&self, what: &str, world: Option<Key>) -> Vec<Found> {
        let words: Vec<String> = what.to_lowercase().split_whitespace().take(32).map(String::from).collect();
        if words.is_empty() { return vec![] }
        let full = u32::MAX >> (32 - words.len());
        let marks = |t: &str| words.iter().enumerate().fold(0u32, |m, (i, w)| m | (t.contains(w.as_str()) as u32) << i);
        // Базовых объектов в десятки раз меньше, чем размещённых: слова ищутся в них один раз.
        let bases: FxHashMap<Key, u32> = self.rows.par_iter().filter(|r| r.alive).filter_map(|r| {
            let m = marks(&format!("{}\n{}", r.edid, sig_str(r.sig)).to_lowercase());
            (m != 0).then_some((r.key, m))
        }).collect();
        let mut keys: Vec<Key> = self.base.entries.par_iter().filter(|e| WORLD_SIGS.contains(&&e.sig) && e.sig != *b"WRLD").map(|e| e.key).collect();
        keys.extend(self.active.records.iter().filter(|(_, r)| WORLD_SIGS.contains(&&r.h.sig) && r.h.sig != *b"WRLD").map(|x| *x.0));
        keys.par_sort_unstable();
        keys.dedup();
        let mut v: Vec<Found> = keys.into_par_iter().filter_map(|k| {
            let (mut base, mut name) = (None, None);
            let (p, h) = self.peek(k, &mut |s, d| {
                if s == *b"EDID" { name = Some(decode(d.strip_suffix(&[0]).unwrap_or(d))) }
                if s == *b"NAME" && d.len() >= 4 { base = Some(u32::from_le_bytes([d[0], d[1], d[2], d[3]])) }
                base.is_none()
            })?;
            if h.flags & F_DELETED != 0 { return None }
            let base = base.and_then(|b| self.global(p, b));
            let m = base.and_then(|b| bases.get(&b)).copied().unwrap_or(0);
            if m != full && m | marks(&format!("{}\n{}", name.unwrap_or_default(), self.form_id(k)).to_lowercase()) != full { return None }
            let cell = self.parent(k)?.0;
            (world.is_none() || self.world_of(cell) == world).then_some(Found { cell, key: k, base })
        }).collect();
        v.par_sort_unstable();
        v
    }
}
