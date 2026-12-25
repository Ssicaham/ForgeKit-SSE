//! Поиск по записям: слова, `type:WEAP`, `mod:имя`, `kw:слово`, `is:edited`, `damage>=10`.
use crate::schema::{schema, Ty};
use crate::session::{Key, Session};
use crate::tree::{self, Val};
use crate::Sig;
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
enum Term {
    Text(String),
    Type(Sig),
    Mod(String),
    Kw(String),
    Edited,
    New,
    Conflict,
    Field(String, Cmp, String),
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    terms: Vec<(bool, Term)>,
}

fn tokens(s: &str) -> Vec<String> {
    let (mut v, mut cur, mut q) = (vec![], String::new(), false);
    for c in s.chars() {
        match c {
            '"' => q = !q,
            c if c.is_whitespace() && !q => v.extend((!cur.is_empty()).then(|| std::mem::take(&mut cur))),
            c => cur.push(c),
        }
    }
    v.extend((!cur.is_empty()).then_some(cur));
    v
}

impl Query {
    pub fn parse(s: &str) -> Query {
        let mut terms = vec![];
        for t in tokens(s) {
            let (neg, t) = match t.strip_prefix('-') {
                Some(r) if !r.is_empty() && !r.starts_with(|c: char| c.is_ascii_digit()) => (true, r.to_string()),
                _ => (false, t),
            };
            let term = Self::term(&t);
            terms.push((neg, term));
        }
        // Дешёвые условия раньше разбора полей.
        terms.sort_by_key(|(_, t)| matches!(t, Term::Field(..) | Term::Kw(_)));
        Query { terms }
    }
    fn term(t: &str) -> Term {
        let l = t.to_lowercase();
        if let Some((k, v)) = l.split_once(':') {
            match k {
                "type" | "тип" => {
                    let up = v.to_uppercase();
                    let sig = <Sig>::try_from(format!("{up:_<4}").as_bytes()).ok().or_else(|| {
                        schema().records.iter().find(|r| r.label.to_lowercase().starts_with(v)).map(|r| r.sig)
                    });
                    // Сначала точная сигнатура, затем русское название.
                    let by_name = schema().records.iter().find(|r| !v.is_empty() && r.label.to_lowercase().starts_with(v)).map(|r| r.sig);
                    let known = sig.filter(|s| schema().supported(*s));
                    if let Some(s) = known.or(by_name).or(sig) {
                        return Term::Type(s);
                    }
                }
                "mod" | "мод" => return Term::Mod(v.into()),
                "kw" | "кс" => return Term::Kw(v.into()),
                "is" => match v {
                    "edited" => return Term::Edited,
                    "new" => return Term::New,
                    "conflict" => return Term::Conflict,
                    _ => {}
                },
                _ => {}
            }
        }
        for (op, c) in [(">=", Cmp::Ge), ("<=", Cmp::Le), ("!=", Cmp::Ne), (">", Cmp::Gt), ("<", Cmp::Lt), ("=", Cmp::Eq)] {
            if let Some((k, v)) = l.split_once(op) {
                if !k.is_empty() && !v.is_empty() {
                    return Term::Field(k.into(), c, v.into());
                }
            }
        }
        Term::Text(l)
    }

    /// Номера подходящих строк `Session::rows`.
    pub fn run(&self, s: &Session, scope: &(dyn Fn(Sig) -> bool + Sync)) -> Vec<u32> {
        s.rows
            .par_iter()
            .enumerate()
            .filter(|(_, r)| r.alive && scope(r.sig) && self.terms.iter().all(|(neg, t)| self.hit(s, r, t) != *neg))
            .map(|(i, _)| i as u32)
            .collect()
    }

    fn hit(&self, s: &Session, r: &crate::session::Row, t: &Term) -> bool {
        match t {
            Term::Text(w) => {
                r.lower.contains(w.as_str())
                    || (w.len() >= 3 && w.bytes().all(|b| b.is_ascii_hexdigit()) && s.form_id(r.key).to_lowercase().contains(w.as_str()))
            }
            Term::Type(x) => r.sig == *x,
            Term::Mod(m) => s.versions(r.key).iter().any(|&p| s.plugin(p).name.to_lowercase().contains(m.as_str())),
            Term::Edited => r.active,
            Term::New => r.active && r.versions == 1,
            Term::Conflict => r.versions > 1,
            Term::Kw(w) => {
                let Ok((p, d)) = s.decode_winner(r.key) else { return false };
                let Some(n) = tree::find(&d.nodes, "Keywords") else { return false };
                n.children.iter().any(|c| match c.val() {
                    Some(Val::Form(f)) => s.global(p, *f).and_then(|k| s.row(k)).is_some_and(|k| k.lower.contains(w.as_str())),
                    _ => false,
                })
            }
            Term::Field(name, c, v) => {
                let Ok((p, d)) = s.decode_winner(r.key) else { return false };
                let num: Option<f64> = v.replace(',', ".").parse().ok();
                let mut hit = false;
                tree::leaves(&d.nodes, &mut |path, n| {
                    let (Some(val), tree::Kind::Leaf(ty, _)) = (n.val(), &n.kind) else { return };
                    if hit || !(n.key.to_lowercase() == *name || path.to_lowercase() == *name || n.label.to_lowercase() == *name) {
                        return;
                    }
                    let x = match val {
                        Val::Int(i) => Some(*i as f64),
                        Val::F32(f) => f.to_string().parse().ok(),
                        Val::Div(f) => Some(*f),
                        _ => None,
                    };
                    hit = match (x, num) {
                        (Some(x), Some(n)) => match c {
                            Cmp::Eq => x == n,
                            Cmp::Ne => x != n,
                            Cmp::Lt => x < n,
                            Cmp::Le => x <= n,
                            Cmp::Gt => x > n,
                            Cmp::Ge => x >= n,
                        },
                        _ => {
                            let t = s.fmt_val(p, ty, val).to_lowercase().contains(v.as_str());
                            match c {
                                Cmp::Eq => t,
                                Cmp::Ne => !t,
                                _ => false,
                            }
                        }
                    };
                });
                hit
            }
        }
    }
}

/// Дополнительные столбцы таблицы для типа записи.
/// Подписи переводит тот, кто их показывает: `fk_lang::tr`.
pub fn columns(sig: Sig) -> &'static [(&'static str, &'static str)] {
    match &sig {
        b"WEAP" => &[("Game.Damage", "Урон"), ("Data.Speed", "Скорость"), ("Data.Reach", "Досяг."), ("Critical.Damage", "Крит"), ("Game.Weight", "Вес"), ("Game.Value", "Цена"), ("Data.AnimType", "Тип")],
        b"ARMO" => &[("ArmorRating", "Защита"), ("Data.Weight", "Вес"), ("Data.Value", "Цена"), ("Body.ArmorType", "Класс"), ("Enchantment", "Зачарование")],
        b"AMMO" => &[("Data.Damage", "Урон"), ("Data.Value", "Цена"), ("Data.Weight", "Вес")],
        b"ALCH" => &[("Data.Value", "Цена"), ("Weight", "Вес")],
        b"BOOK" | b"MISC" | b"KEYM" | b"SLGM" | b"INGR" => &[("Data.Value", "Цена"), ("Data.Weight", "Вес")],
        b"SCRL" => &[("Item.Value", "Цена"), ("Item.Weight", "Вес"), ("Data.Cost", "Стоимость")],
        b"SPEL" => &[("Data.Cost", "Стоимость"), ("Data.Type", "Тип"), ("Data.CastType", "Применение"), ("Data.Delivery", "Доставка"), ("Data.HalfCostPerk", "Перк")],
        b"ENCH" => &[("Data.Cost", "Стоимость"), ("Data.Amount", "Заряд"), ("Data.Type", "Тип")],
        b"MGEF" => &[("Data.Archetype", "Архетип"), ("Data.Skill", "Школа"), ("Data.BaseCost", "Стоимость"), ("Data.ActorValue", "Параметр")],
        b"PERK" => &[("Data.Ranks", "Рангов"), ("Next", "Следующий")],
        b"NPC_" => &[("Race", "Раса"), ("Class", "Класс"), ("Config.Level", "Уровень"), ("Config.Flags", "Флаги"), ("DefaultOutfit", "Одежда")],
        b"COBJ" => &[("Result", "Результат"), ("Count", "Кол-во"), ("Workbench", "Верстак")],
        b"LVLI" | b"LVLN" | b"LVSP" => &[("ChanceNone", "Пусто %"), ("Flags", "Флаги")],
        b"GLOB" | b"GMST" => &[("Value", "Значение")],
        b"CONT" => &[("Data.Flags", "Флаги")],
        b"FACT" => &[("Flags", "Флаги")],
        b"PROJ" => &[("Data.Speed", "Скорость"), ("Data.Gravity", "Гравитация"), ("Data.Range", "Дальность")],
        _ => &[],
    }
}

/// Значение для сортировки: числа сравниваются как числа.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Num(f64, String),
    Text(String),
}
impl Cell {
    pub fn text(&self) -> &str {
        match self {
            Cell::Empty => "",
            Cell::Num(_, s) | Cell::Text(s) => s,
        }
    }
    pub fn order(&self, o: &Cell) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        match (self, o) {
            (Cell::Num(a, _), Cell::Num(b, _)) => a.total_cmp(b),
            (Cell::Text(a), Cell::Text(b)) => a.cmp(b),
            (Cell::Empty, Cell::Empty) => Equal,
            // Пустые — всегда в конце возрастающего порядка.
            (Cell::Empty, _) => Greater,
            (_, Cell::Empty) => Less,
            (Cell::Num(..), _) => Less,
            _ => Greater,
        }
    }
}

pub fn cells(s: &Session, k: Key, cols: &[(&str, &str)]) -> Vec<Cell> {
    let Ok((p, d)) = s.decode_winner(k) else { return vec![Cell::Empty; cols.len()] };
    cols.iter()
        .map(|(path, _)| match tree::find(&d.nodes, path).map(|n| &n.kind) {
            Some(tree::Kind::Leaf(ty, v)) => {
                let t = match v {
                    // В таблице хватает EditorID без типа и номера.
                    Val::Form(f) => s.global(p, *f).map(|k| s.row(k).map_or_else(|| s.describe(k), |r| r.edid.to_string())).unwrap_or_default(),
                    _ => s.fmt_val(p, ty, v),
                };
                match (ty, v) {
                    (Ty::Enum(..) | Ty::Flags(..), _) => Cell::Text(t),
                    (_, Val::Int(i)) => Cell::Num(*i as f64, t),
                    (_, Val::F32(f)) => Cell::Num(*f as f64, t),
                    (_, Val::Div(f)) => Cell::Num(*f, t),
                    _ if t.is_empty() => Cell::Empty,
                    _ => Cell::Text(t),
                }
            }
            _ => Cell::Empty,
        })
        .collect()
}
