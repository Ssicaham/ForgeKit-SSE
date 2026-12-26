//! Авторасчёт: цена магии по эффектам, характеристики и навыки NPC по классу, расе и уровню.
//!
//! Формулы сверены с числами, которые CK записал в файлы игры (`fk-audit calc`).
use crate::session::{EOp, EVal, Key, Session};
use crate::tree::{find, Node, Val};

/// Множители из настроек игры: `iAVDhmsLevelUp`, `fNPCHealthLevelBonus`, `iAVDSkillsLevelUp`.
const POINTS: i64 = 10;
const HEALTH: i64 = 5;
const LESSONS: i64 = 8;
const SKILL_START: i64 = 15;
pub const SKILLS: [&str; 18] = ["OneHanded", "TwoHanded", "Marksman", "Block", "Smithing", "HeavyArmor", "LightArmor", "Pickpocket", "Lockpicking", "Sneak", "Alchemy", "Speechcraft", "Alteration", "Conjuration", "Destruction", "Illusion", "Restoration", "Enchanting"];

/// Цена эффекта. Величина меньше единицы считается за единицу, нулевая длительность — за десять секунд.
pub fn effect(base: f64, magnitude: f64, duration: f64) -> f64 {
    let d = if duration == 0.0 { 10.0 } else { duration };
    base * (magnitude.max(1.0) * d / 10.0).powf(1.1)
}
/// Раздать очки по весам, как CK: по одному, кругами. За круг каждый получает столько, сколько весит, начиная с самого
/// тяжёлого, а при равных весах — с последнего. Полные пропускаются.
///
/// Если за целые круги кто-то вышел за `room`, порядок другой. Он выведен по числам в файлах игры, а не из описания CK:
/// все получают ещё один полный круг, из лишнего вычитается по очку за каждый навык без веса, а остальное раздаётся
/// поровну, пока хватает на всех.
pub fn share(points: i64, weights: &[i64], room: &[i64]) -> Vec<i64> {
    let sum: i64 = weights.iter().sum();
    let mut out = vec![0; weights.len()];
    if sum <= 0 || points <= 0 { return out }
    let mut order: Vec<usize> = (0..weights.len()).filter(|i| weights[*i] > 0).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(weights[*i]), std::cmp::Reverse(*i)));
    let rounds = points / sum;
    let over: i64 = order.iter().map(|i| (weights[*i] * rounds - room[*i]).max(0)).sum();
    let give = rounds + (over > 0) as i64;
    order.iter().for_each(|i| out[*i] = (weights[*i] * give).min(room[*i]));
    if over > 0 {
        let mut left = over - (weights.len() - order.len()) as i64;
        loop {
            order.retain(|i| out[*i] < room[*i]);
            if order.is_empty() || left < order.len() as i64 { return out }
            order.iter().for_each(|i| out[*i] += 1);
            left -= order.len() as i64;
        }
    }
    let (mut left, top) = (points % sum, weights[order[0]]);
    for pass in 1.. {
        order.retain(|i| out[*i] < room[*i]);
        if left == 0 || order.is_empty() { break }
        for i in order.iter().filter(|i| pass > top || weights[**i] >= pass) {
            if left > 0 && out[*i] < room[*i] { out[*i] += 1; left -= 1 }
        }
    }
    out
}

/// Число, которое CK посчитал бы сам: путь к полю, что записано, что должно быть.
#[derive(Clone, Debug, PartialEq)]
pub struct Sum {
    pub path: String,
    /// Подпись поля, как в форме.
    pub title: String,
    pub have: i64,
    pub want: i64,
}

struct Rec {
    plugin: u16,
    nodes: Vec<Node>,
}
impl Rec {
    fn new(s: &Session, k: Key) -> Option<Rec> {
        s.decode_winner(k).ok().map(|(plugin, d)| Rec { plugin, nodes: d.nodes.clone() })
    }
    fn num(&self, p: &str) -> f64 {
        num(&self.nodes, p)
    }
    fn int(&self, p: &str) -> i64 {
        self.num(p) as i64
    }
    fn title(&self, p: &str) -> String {
        find(&self.nodes, p).map_or(String::new(), |n| n.label.to_string())
    }
    fn form(&self, s: &Session, p: &str) -> Option<Rec> {
        if let Some(Val::Form(f)) = find(&self.nodes, p)?.val() { Rec::new(s, s.global(self.plugin, *f)?) } else { None }
    }
}
fn num(n: &[Node], p: &str) -> f64 {
    match find(n, p).and_then(|n| n.val()) { Some(Val::Int(i)) => *i as f64, Some(Val::F32(f)) => *f as f64, _ => 0.0 }
}

impl Session {
    /// Цена всех эффектов записи: каждая округлена вниз.
    pub fn magic_cost(&self, k: Key) -> i64 {
        let Some(r) = Rec::new(self, k) else { return 0 };
        let stream = matches!(&self.sig_of(k).unwrap_or_default(), b"SPEL" | b"SCRL" | b"ENCH") && r.int("Data.CastType") == 2;
        find(&r.nodes, "Effects").into_iter().flat_map(|n| &n.children).filter_map(|c| {
            let Some(Val::Form(f)) = find(&c.children, "Effect")?.val() else { return None };
            let m = Rec::new(self, self.global(r.plugin, *f)?)?;
            // Непрерывное применение: цена за секунду, длительность не участвует.
            let time = if stream { 0.0 } else { num(&c.children, "Data.Duration") };
            Some(effect(m.num("Data.BaseCost"), num(&c.children, "Data.Magnitude"), time).floor() as i64)
        }).sum()
    }
    /// Что в записи считается само и чему оно должно равняться. Пусто — авторасчёт выключен или его здесь не бывает.
    pub fn auto(&self, k: Key) -> Vec<Sum> {
        let magic = |cost: &str, flags: &str| {
            let Some(r) = Rec::new(self, k).filter(|r| r.int(flags) & 1 == 0) else { return vec![] };
            vec![Sum { path: cost.into(), title: r.title(cost), have: r.int(cost), want: self.magic_cost(k) }]
        };
        match &self.sig_of(k).unwrap_or_default() {
            b"SPEL" | b"SCRL" => magic("Data.Cost", "Data.Flags"),
            b"ENCH" => magic("Data.Cost", "Data.Flags"),
            b"ALCH" => magic("Data.Value", "Data.Flags"),
            b"INGR" => magic("Effect.IngredientValue", "Effect.Flags"),
            b"NPC_" => self.auto_npc(k).unwrap_or_default(),
            _ => vec![],
        }
    }
    fn auto_npc(&self, k: Key) -> Option<Vec<Sum>> {
        let r = Rec::new(self, k)?;
        // Бит 4 — авторасчёт; характеристики из шаблона считает сам шаблон.
        if r.int("Config.Flags") & 16 == 0 || r.int("Config.TemplateFlags") & 2 != 0 { return None }
        let (class, race) = (r.form(self, "Class")?, r.form(self, "Race")?);
        // Уровень от игрока: CK считает по наименьшему.
        let level = r.int(if r.int("Config.Flags") & 128 != 0 { "Config.MinLevel" } else { "Config.Level" }).max(1);
        let hms = ["Health", "Magicka", "Stamina"];
        let up = share((level - 1) * POINTS, &hms.map(|n| class.int(&format!("Data.{n}Weight"))), &[i64::MAX; 3]);
        let mut v: Vec<Sum> = hms.iter().enumerate().map(|(i, n)| {
            let want = race.int(&format!("DATA.Starting{n}")) + r.int(&format!("Config.{n}Offset")) + up[i] + if i == 0 { (level - 1) * HEALTH } else { 0 };
            Sum { title: r.title(&format!("Stats.{n}")), path: format!("Stats.{n}"), have: r.int(&format!("Stats.{n}")), want: want.clamp(0, u16::MAX as i64) }
        }).collect();
        let boosts: Vec<(i64, i64)> = find(&race.nodes, "DATA.SkillBoosts").map_or(vec![], |n| n.children.iter().map(|c| (num(&c.children, "Skill") as i64, num(&c.children, "Boost") as i64)).collect());
        // Навыки идут подряд с шестого номера.
        let base: [i64; 18] = std::array::from_fn(|i| SKILL_START + boosts.iter().filter(|b| b.0 == i as i64 + 6).map(|b| b.1).sum::<i64>());
        let up = share((level - 1) * LESSONS, &SKILLS.map(|n| class.int(&format!("Data.{n}"))), &base.map(|b| 100 - b));
        v.extend(SKILLS.iter().enumerate().map(|(i, n)| Sum { title: r.title(&format!("Stats.Skills.{n}")), path: format!("Stats.Skills.{n}"), have: r.int(&format!("Stats.Skills.{n}")), want: (base[i] + up[i]).clamp(0, 100) }));
        Some(v)
    }
    /// Записать посчитанное в эти записи одной отменой. Что совпадает, не трогается. Возвращает, сколько записей изменилось.
    pub fn write_auto(&mut self, keys: &[Key]) -> anyhow::Result<usize> {
        let ops: Vec<(Key, Vec<EOp>)> = keys.iter().map(|k| (*k, self.auto(*k).into_iter().filter(|x| x.have != x.want).map(|x| EOp::Set(x.path, EVal::Val(Val::Int(x.want)))).collect::<Vec<_>>())).filter(|x| !x.1.is_empty()).collect();
        if ops.is_empty() { return Ok(0) }
        self.txn(tf!("Пересчитать ({})", ops.len()), None, |s| ops.iter().try_for_each(|(k, o)| s.apply_ops(*k, o)).map(|_| ops.len()))
    }
    /// Цена и вес предмета по его записи; зачарование цену не меняет.
    pub fn worth(&self, k: Key) -> (f64, f64) {
        let (value, weight) = match &self.sig_of(k).unwrap_or_default() {
            b"WEAP" => ("Game.Value", "Game.Weight"),
            b"ALCH" => ("Data.Value", "Weight"),
            b"SCRL" => ("Item.Value", "Item.Weight"),
            b"ARMO" | b"AMMO" | b"BOOK" | b"MISC" | b"KEYM" | b"SLGM" | b"INGR" | b"LIGH" | b"APPA" => ("Data.Value", "Data.Weight"),
            _ => return (0.0, 0.0),
        };
        Rec::new(self, k).map_or((0.0, 0.0), |r| (r.num(value), r.num(weight)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Записанные CK навыки трёх NPC игры: сколько очков получил каждый навык из ненулевых.
    #[test]
    fn points_are_dealt_like_the_ck_does() {
        let deal = |p: i64, w: &[i64]| share(p, w, &vec![i64::MAX; w.len()]);
        assert_eq!(deal(72, &[1, 3, 2, 2, 0, 0, 3]), [7, 19, 13, 13, 0, 0, 20]);
        assert_eq!(deal(24, &[2, 0, 2, 3, 2, 3, 1]), [4, 0, 4, 5, 4, 5, 2]);
        assert_eq!(deal(40, &[3, 1, 2, 2, 3]), [11, 4, 7, 7, 11]);
        // Доли одинаковы, а остаток ложится по-разному: важны сами веса.
        assert_eq!((deal(70, &[1, 0, 2]), deal(70, &[2, 0, 4])), (vec![23, 0, 47], vec![24, 0, 46]));
        assert_eq!((deal(100, &[1, 1, 1]), deal(110, &[1, 1, 1]), deal(240, &[4, 2, 3])), (vec![33, 33, 34], vec![36, 37, 37], vec![106, 54, 80]));
        assert_eq!((deal(100, &[0, 0]), deal(0, &[1, 2])), (vec![0, 0], vec![0, 0]));
        assert_eq!(share(50, &[2, 1], &[3, 4]), [3, 4], "места нет ни у кого");
    }
    /// Навыки, дошедшие до ста, как их записал CK: уровень, веса и основы восемнадцати навыков, что должно быть.
    #[test]
    fn full_skills_pass_the_rest_on() {
        let check = |level: i64, v: &[(usize, i64, i64, i64)]| {
            let (mut w, mut room) = ([0; 18], [85; 18]);
            v.iter().for_each(|x| (w[x.0], room[x.0]) = (x.1, 100 - x.2));
            let got = share((level - 1) * LESSONS, &w, &room);
            for x in v { assert_eq!(x.2 + got[x.0], x.3, "уровень {level}, навык {}: {v:?}", x.0) }
        };
        check(34, &[(3, 2, 15, 47), (5, 9, 15, 100), (9, 3, 15, 61), (12, 1, 15, 33), (14, 3, 15, 61), (16, 2, 15, 47)]);
        check(36, &[(9, 1, 20, 46), (12, 2, 20, 71), (13, 2, 15, 66), (14, 3, 25, 100), (16, 3, 15, 92)]);
        check(40, &[(9, 1, 15, 60), (12, 1, 20, 65), (13, 3, 20, 100), (14, 3, 20, 100), (16, 1, 20, 65)]);
        check(45, &[(0, 3, 15, 100), (1, 3, 15, 100), (3, 2, 15, 84), (5, 2, 15, 84), (9, 1, 15, 51)]);
        check(50, &[(9, 1, 15, 87), (12, 1, 20, 92), (13, 3, 20, 100), (14, 3, 20, 100), (16, 1, 20, 92)]);
        check(54, &[(3, 2, 15, 77), (5, 9, 15, 100), (9, 3, 15, 99), (12, 1, 15, 55), (14, 3, 15, 99), (16, 2, 15, 77)]);
        check(65, &[(0, 2, 20, 100), (6, 2, 20, 100), (9, 3, 15, 100), (12, 1, 15, 98), (13, 2, 15, 100), (14, 1, 15, 98)]);
    }
    #[test]
    fn effects_cost_as_written_in_the_game() {
        // Огненная стрела свитка: 1,2 × (15 × 10 / 10)^1,1.
        assert!((effect(1.2, 15.0, 0.0) - 23.6).abs() < 0.01);
        assert_eq!(effect(0.5, 0.3, 10.0), 0.5);
    }
}
