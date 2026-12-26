//! Тон кожи тела по окраске лица: в CK это «Update NPC Body Tint Colors».
//!
//! Правило найдено на записях игры: у всех 2 281 NPC со слоем тона расхождение не больше единицы.
use crate::actor::{Got, TRAITS};
use crate::face;
use crate::reports::{Line, Report, Scope};
use crate::session::{EOp, EVal, Key, Session};
use crate::tree::Val;
use anyhow::Result;
use rayon::prelude::*;

/// Вид маски «тон кожи» в записи расы.
const SKIN: i64 = 6;

/// Чистый цвет слоя: без округления.
fn exact(color: [u8; 4], percent: i64) -> [f32; 3] {
    std::array::from_fn(|i| 127.0 + (color[i] as f32 - 127.0) * percent as f32 / 100.0)
}
/// Цвет слоя с силой в процентах поверх серого 127.
pub fn blend(color: [u8; 4], percent: i64) -> [u8; 3] {
    std::array::from_fn(|i| ((color[i] as i64 * percent + 127 * (100 - percent)) / 100).clamp(0, 255) as u8)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub key: Key,
    pub have: Option<[u8; 3]>,
    pub want: [u8; 3],
    /// Записано не то: разница в единицу — округление, а не ошибка.
    pub odd: bool,
}
impl Session {
    /// Тон, который следует из окраски лица. `None` — внешность берётся у шаблона или слоя тона нет.
    pub fn tone(&self, npc: Key) -> Option<Tone> {
        let me = Got::new(self, npc)?;
        // Внешность шаблона важнее своей: пересчитывать тут нечего.
        if me.int("Config.TemplateFlags") & TRAITS != 0 && me.form(self, "Template").is_some() { return None }
        let f = face::face(self, npc)?;
        let l = f.layers.iter().find(|l| l.kind == SKIN)?;
        let have = f.skin.map(|s| s.map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8));
        let percent = (l.value * 100.0).round() as i64;
        let pure = exact(l.color, percent);
        let odd = f.skin.is_none_or(|s| (0..3).any(|i| (s[i] * 255.0 - pure[i]).abs() > 1.01));
        Some(Tone { key: npc, have, want: blend(l.color, percent), odd })
    }
    /// У кого из них тело другого тона, чем лицо.
    pub fn odd_tones(&self, npcs: &[Key]) -> Vec<Tone> {
        npcs.par_iter().filter_map(|k| self.tone(*k)).filter(|t| t.odd).collect()
    }
    /// Таблица: у кого тело и лицо разного цвета.
    pub fn tones(&self, scope: Scope) -> Report {
        let mut r = Report::new(&[t!("NPC"), t!("Тон тела"), t!("Тон лица")]);
        let keys: Vec<Key> = self.rows.iter().filter(|x| x.alive && x.sig == *b"NPC_" && self.in_scope(x.key, scope)).map(|x| x.key).collect();
        let text = |c: [u8; 3]| c.map(|x| x.to_string()).join(", ");
        r.lines = self.odd_tones(&keys).into_iter().map(|t| Line { key: Some(t.key), cells: vec![self.describe(t.key), t.have.map_or(String::new(), text), text(t.want)] }).collect();
        r.lines.sort_by(|a, b| a.cells.cmp(&b.cells));
        r
    }
    /// Записать верный тон одной отменой. Возвращает, у скольких он был другим.
    pub fn fix_tones(&mut self, npcs: &[Key]) -> Result<usize> {
        let ops: Vec<(Key, Vec<EOp>)> = self.odd_tones(npcs).into_iter().map(|t| {
            let mut v = if t.have.is_none() { vec![EOp::Add("TextureLighting".into())] } else { vec![] };
            v.extend(["R", "G", "B"].iter().zip(t.want).map(|(n, x)| EOp::Set(format!("TextureLighting.{n}"), EVal::Val(Val::F32(x as f32 / 255.0)))));
            (t.key, v)
        }).collect();
        if !ops.is_empty() { self.edit_many(t!("Обновить тон кожи"), &ops)? }
        Ok(ops.len())
    }
}
