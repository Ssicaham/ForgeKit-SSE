//! Новая раса. Пустая запись в игре не работает: ей нужны скелет, движения, части тела, фонемы, слоты. Всё это
//! берётся у расы-основы, а своё — имя, описание, способности, навыки — остаётся чистым.
use crate::plugin::{u32at, Sub};
use crate::session::{Key, Session};
use anyhow::{ensure, Result};
use rustc_hash::FxHashSet;

/// Что ещё сделать вместе с новой расой.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaceWith {
    /// Добавить её в списки причёсок, глаз и других частей головы, которые подходят основе.
    pub heads: bool,
}

impl Session {
    /// Все записи этого вида, последние версии.
    fn every(&self, sig: &crate::Sig) -> Vec<Key> {
        self.rows.iter().filter(|r| r.alive && r.sig == *sig).map(|r| r.key).collect()
    }
    fn forms_of(&self, k: Key, want: &[&crate::Sig]) -> Vec<(crate::Sig, Key)> {
        let mut v = vec![];
        let p = self.peek(k, &mut |s, d| {
            if want.contains(&&s) && d.len() >= 4 {
                v.push((s, u32at(d, 0)));
            }
            true
        });
        p.map_or(vec![], |(p, _)| v.into_iter().filter_map(|(s, f)| Some((s, self.global(p, f)?))).collect())
    }
    /// Сколько частей брони подходит расе: они перечисляют её как основную или дополнительную.
    fn armour_for(&self, races: &[Key]) -> Vec<usize> {
        let all: Vec<Vec<Key>> = self.every(b"ARMA").into_iter().map(|k| self.forms_of(k, &[b"RNAM", b"MODL"]).into_iter().map(|x| x.1).collect()).collect();
        races.iter().map(|r| all.iter().filter(|a| a.contains(r)).count()).collect()
    }
    /// Чью броню наденет новая раса: сама основа или та, на чью броню ссылается она.
    pub fn armour_race(&self, base: Key) -> Key {
        let up = self.forms_of(base, &[b"RNAM"]).first().map(|x| x.1);
        let Some(up) = up.filter(|u| *u != base) else { return base };
        let n = self.armour_for(&[base, up]);
        if n[1] > n[0] { up } else { base }
    }
    /// Списки рас, по которым подбираются части головы и в которых есть основа.
    pub fn head_lists(&self, base: Key) -> Vec<Key> {
        let lists: FxHashSet<Key> = self.every(b"HDPT").into_iter().flat_map(|k| self.forms_of(k, &[b"RNAM"])).map(|x| x.1).collect();
        let mut v: Vec<Key> = lists.into_iter().filter(|l| self.sig_of(*l) == Some(*b"FLST") && self.forms_of(*l, &[b"LNAM"]).iter().any(|x| x.1 == base)).collect();
        v.sort_unstable();
        v
    }
    /// Новая раса на основе `base`. Возвращает её и сколько списков частей головы дополнено.
    pub fn create_race(&mut self, edid: &str, base: Key, with: RaceWith) -> Result<(Key, usize)> {
        self.check_edid(edid)?;
        ensure!(self.sig_of(base) == Some(*b"RACE"), tf!("{}: это не раса", self.describe(base)));
        let armour = self.armour_race(base);
        let lists = if with.heads { self.head_lists(base) } else { vec![] };
        self.txn(tf!("Создать расу {edid}"), None, |s| {
            let k = s.create_in(*b"RACE", edid, None)?;
            // Списки причёсок бывают из других плагинов, чем сама раса.
            s.master_all(lists.iter().copied().chain([base, armour]))?;
            for l in &lists { s.ensure_active(*l)?; }
            let src = *s.versions(base).last().unwrap();
            let r = s.import(base, src)?;
            let morphs = s.local_or_add(base)?;
            let armour = s.local_or_add(armour)?;
            let localized = s.plugin(s.active.idx).localized();
            let text = |t: &str| [t.as_bytes(), b"\0"].concat();
            let (name, empty) = if localized { (s.new_string(*b"RACE", *b"FULL", edid.into()), vec![0; 4]) } else { (text(edid), text("")) };
            let mut subs = vec![Sub::new(b"EDID", text(edid)), Sub::new(b"FULL", name)];
            let mut head = false;
            for x in r.subs()? {
                match &x.sig {
                    b"EDID" | b"FULL" | b"SPCT" | b"SPLO" | b"RNAM" => {}
                    // Описание обязательно, даже пустое.
                    b"DESC" => subs.push(Sub::new(b"DESC", empty.clone())),
                    b"DATA" => {
                        let mut d = x.data.clone();
                        // Семь пар «навык, прибавка»: навык −1 означает «никакой».
                        d.iter_mut().take(14).enumerate().for_each(|(i, b)| *b = if i % 2 == 0 { 0xFF } else { 0 });
                        subs.push(Sub { sig: x.sig, data: d });
                    }
                    b"NAM8" => {
                        head = true;
                        subs.push(x);
                    }
                    _ => subs.push(x),
                }
            }
            // Морфы лица чужой расы: без них у головы нет выражений и настроек.
            if !head {
                subs.push(Sub::new(b"NAM8", morphs.to_le_bytes().to_vec()));
            }
            subs.push(Sub::new(b"RNAM", armour.to_le_bytes().to_vec()));
            let own = s.active.records[&k].clone();
            let mut new = own.with_subs(&subs);
            new.h.flags = r.h.flags & !crate::plugin::F_DELETED;
            new.h.version = r.h.version;
            s.put(k, Some(new));
            for l in &lists {
                let r = s.ensure_active(*l)?;
                let me = s.local(k).unwrap();
                let mut subs = r.subs()?;
                subs.push(Sub::new(b"LNAM", me.to_le_bytes().to_vec()));
                s.put(*l, Some(r.with_subs(&subs)));
            }
            Ok((k, lists.len()))
        })
    }
}
