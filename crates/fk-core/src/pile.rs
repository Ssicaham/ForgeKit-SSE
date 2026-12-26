//! Сборная статика: много неподвижных предметов одной моделью. В CK это «Static Collection».
//!
//! Запись — обычная статика, а не SCOL: таких записей нет ни в игре, ни в модах, и работают ли они в Skyrim, неизвестно.
//! Из чего собрана модель, записано в ней самой: имена её узлов — это основы частей.
use crate::place::Site;
use crate::plugin::{F_DELETED, F_PERSISTENT};
use crate::schema::schema;
use crate::session::{key, key_id, key_plugin, EOp, EVal, Key, Session};
use crate::tree::Val;
use crate::world::{Spot, F_DISABLED};
use anyhow::{ensure, Context, Result};

/// Одна часть: основа и место относительно сборки.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub base: Key,
    pub spot: Spot,
}
impl Session {
    /// Имя записи, которое не зависит от порядка загрузки: «Skyrim.esm|01AB23».
    pub fn stable(&self, k: Key) -> String {
        format!("{}|{:06X}", self.plugin(key_plugin(k)).name, key_id(k))
    }
    pub fn from_stable(&self, s: &str) -> Option<Key> {
        let (p, id) = s.split_once('|')?;
        let i = (0..=self.active.idx).find(|i| self.plugin(*i).name.eq_ignore_ascii_case(p))?;
        Some(key(i, u32::from_str_radix(id, 16).ok()?)).filter(|k| self.exists(*k))
    }
    /// Почему объект нельзя вобрать в сборную статику: вместе с ним пропало бы то, что есть только у него.
    pub fn unpilable(&self, k: Key) -> Option<String> {
        let Some(p) = self.placed(k) else { return Some(t!("это не размещённый объект").into()) };
        let Some(b) = p.base.filter(|b| self.sig_of(*b) == Some(*b"STAT")) else { return Some(t!("это не статика").into()) };
        if p.flags & (F_DISABLED | F_DELETED) != 0 { return Some(t!("объект выключен").into()) }
        if p.flags & F_PERSISTENT != 0 || !self.dependents(&[k]).is_empty() { return Some(t!("на объект ссылаются").into()) }
        let l = self.look(b);
        if l.path.is_empty() { return Some(t!("у основы нет модели").into()) }
        if l.class.marker() { return Some(t!("это метка редактора").into()) }
        let mut swaps = false;
        self.peek(b, &mut |s, _| { swaps |= s == *b"MODS"; !swaps });
        if swaps { return Some(t!("у основы замена текстур").into()) }
        // Всё, кроме основы, места и размера, — свои настройки объекта.
        let mut own = None;
        self.peek(k, &mut |s, _| { if !matches!(&s, b"NAME" | b"DATA" | b"XSCL") { own = Some(s) } own.is_none() });
        own.map(|s| {
            let name = schema().get(*b"REFR").and_then(|r| r.items.iter().find(|i| i.first_sig() == s)).map_or(crate::sig_str(s), |i| i.label().to_string());
            tf!("у объекта свои настройки: {name}")
        })
    }
    /// Заменить объекты одним: новая статика с этой моделью и границами встаёт в `spot`, исходные убираются.
    pub fn pile(&mut self, keys: &[Key], edid: &str, model: &str, bounds: [[f32; 3]; 2], spot: Spot) -> Result<Key> {
        ensure!(keys.len() > 1, t!("для сборки нужны хотя бы два объекта"));
        if let Some((k, why)) = keys.iter().find_map(|k| Some((k, self.unpilable(*k)?))) { anyhow::bail!("{}: {why}", self.describe_nested(*k)) }
        self.check_edid(edid)?;
        let to = self.site_of(keys)?;
        self.txn(tf!("Собрать в одну статику ({})", keys.len()), None, |s| {
            let b = s.create_in(*b"STAT", edid, None)?;
            let mut ops = vec![EOp::Add("Model".into()), EOp::Set("Model".into(), EVal::Val(Val::Str(model.into())))];
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                for (side, v) in [(1, bounds[0][i].floor()), (2, bounds[1][i].ceil())] {
                    ops.push(EOp::Set(format!("Bounds.{axis}{side}"), EVal::Val(Val::Int(v.clamp(-32768.0, 32767.0) as i64))));
                }
            }
            s.apply_ops(b, &ops)?;
            let k = s.place_in(b, to, spot, None)?;
            s.erase_in(keys)?;
            Ok(k)
        })
    }
    /// Почему у объекта нельзя заменить модель своей копией.
    pub fn unshapable(&self, k: Key) -> Option<String> {
        let Some(p) = self.placed(k) else { return Some(t!("это не размещённый объект").into()) };
        let Some(b) = p.base.filter(|b| self.sig_of(*b) == Some(*b"STAT")) else { return Some(t!("это не статика").into()) };
        let l = self.look(b);
        if l.path.is_empty() { return Some(t!("у основы нет модели").into()) }
        l.class.marker().then(|| t!("это метка редактора").into())
    }
    /// Дать объектам свои модели: у каждого основой становится копия прежней с этим файлом. Прежние записи не меняются.
    pub fn reshape(&mut self, list: &[(Key, String)]) -> Result<Vec<Key>> {
        ensure!(!list.is_empty(), t!("нечего менять"));
        if let Some((k, why)) = list.iter().find_map(|x| Some((x.0, self.unshapable(x.0)?))) { anyhow::bail!("{}: {why}", self.describe_nested(k)) }
        let bases: Vec<Key> = list.iter().filter_map(|x| self.placed(x.0)?.base).collect();
        self.txn(tf!("Сгладить стык моделей ({})", list.len()), None, |s| {
            let new = s.duplicate_in(&bases)?;
            for ((k, model), b) in list.iter().zip(&new) {
                s.apply_ops(*b, &[EOp::Set("Model".into(), EVal::Val(Val::Str(model.clone())))])?;
                s.ensure_active(*k)?;
                s.apply_ops(*k, &[EOp::Set("Base".into(), EVal::Form(Some(*b)))])?;
            }
            Ok(new)
        })
    }
    /// Разобрать сборку обратно на части. Сама статика остаётся: ею могут пользоваться в других местах.
    pub fn unpile(&mut self, k: Key, parts: &[(Key, Spot)]) -> Result<Vec<Key>> {
        ensure!(!parts.is_empty(), t!("модель не сборная: частей в ней нет"));
        let to = self.site_of(&[k])?;
        self.txn(tf!("Разобрать сборную статику ({})", parts.len()), None, |s| {
            let v = parts.iter().map(|p| s.place_in(p.0, to, p.1, None)).collect::<Result<Vec<_>>>()?;
            s.erase_in(&[k])?;
            Ok(v)
        })
    }
    /// Куда ставить новое: туда же, где стоят эти объекты.
    fn site_of(&self, keys: &[Key]) -> Result<Site> {
        let mut to = None;
        for k in keys {
            let c = self.placed(*k).context(t!("это не размещённый объект"))?.cell;
            let s = self.world_of(c).map_or(Site::Cell(c), Site::World);
            ensure!(*to.get_or_insert(s) == s, t!("объекты стоят в разных местах"));
        }
        to.context(t!("это не размещённый объект"))
    }
}
