//! «Что выпадет»: вероятности посчитаны вручную и сверены с тысячами бросков.
use fk_core::loot::Loot;
use fk_core::session::*;
use fk_core::tree::Val;

fn int(p: &str, v: i64) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Int(v))) }
fn form(p: &str, k: Key) -> EOp { EOp::Set(p.into(), EVal::Form(Some(k))) }
fn new() -> (tempfile::TempDir, Session) {
    let t = tempfile::tempdir().unwrap();
    let s = Session::load(t.path(), &[], ActiveSpec::New { name: "Loot.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    (t, s)
}
/// Список: шанс пустоты, флаги, записи (уровень, предмет, число).
fn list(s: &mut Session, name: &str, none: i64, flags: i64, entries: &[(i64, Key, i64)]) -> Key {
    let k = s.create(*b"LVLI", name).unwrap();
    s.edit(k, &[int("ChanceNone", none), int("Flags", flags)]).unwrap();
    for (i, (l, x, n)) in entries.iter().enumerate() {
        let e = format!("Entries[{i}].Entry");
        s.edit(k, &[EOp::Add("Entries".into()), int(&format!("{e}.Level"), *l), form(&format!("{e}.Item"), *x), int(&format!("{e}.Count"), *n)]).unwrap();
    }
    k
}
fn odds(l: &Loot, k: Key) -> (f64, f64) {
    l.shares.iter().find(|x| x.key == k).map_or((0.0, 0.0), |x| (x.chance, x.mean))
}
/// Доля бросков, где предмет выпал, и сколько его в среднем.
fn thrown(s: &Session, k: Key, level: i64, item: Key) -> (f64, f64) {
    let n = 4000;
    let mut r = (0.0, 0.0);
    for i in 0..n {
        let (l, _) = s.loot(k, level, (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let c: u64 = l.iter().flat_map(|l| &l.sample).filter(|x| x.0 == item).map(|x| x.1).sum();
        r = (r.0 + (c > 0) as u8 as f64, r.1 + c as f64);
    }
    (r.0 / n as f64, r.1 / n as f64)
}
fn close(a: (f64, f64), b: (f64, f64), by: f64) {
    assert!((a.0 - b.0).abs() < by && (a.1 - b.1).abs() < by * (1.0 + b.1), "{a:?} вместо {b:?}");
}

#[test]
fn level_and_flags_choose_the_entries() {
    let (_t, mut s) = new();
    let [iron, steel, glass] = ["Iron", "Steel", "Glass"].map(|n| s.create(*b"WEAP", n).unwrap());
    let rows = [(1, iron, 1), (10, steel, 1), (30, glass, 1)];
    let top = list(&mut s, "Top", 0, 0, &rows);
    let any = list(&mut s, "Any", 20, 1, &rows);
    let all = list(&mut s, "All", 50, 4, &rows);
    // Только самый высокий подходящий уровень.
    let l = &s.loot(top, 12, 1).0[0];
    assert_eq!((odds(l, iron), odds(l, steel), odds(l, glass), l.nothing), ((0.0, 0.0), (1.0, 1.0), (0.0, 0.0), 0.0));
    // Любой не выше уровня: 80% делятся пополам.
    let l = &s.loot(any, 12, 1).0[0];
    close(odds(l, iron), (0.4, 0.4), 1e-9);
    close(odds(l, steel), (0.4, 0.4), 1e-9);
    close((l.nothing, 0.0), (0.2, 0.0), 1e-9);
    // Всё сразу, каким бы ни был уровень.
    let l = &s.loot(all, 1, 1).0[0];
    close(odds(l, glass), (0.5, 0.5), 1e-9);
    // Ниже первого уровня пусто.
    assert_eq!(s.loot(any, 0, 1).0[0].nothing, 1.0);
    // Шанс из глобальной переменной важнее числа.
    let g = s.create(*b"GLOB", "None75").unwrap();
    s.edit(g, &[EOp::Set("Value".into(), EVal::Val(Val::F32(75.0)))]).unwrap();
    s.edit(any, &[form("Global", g)]).unwrap();
    close((s.loot(any, 12, 1).0[0].nothing, 0.0), (0.75, 0.0), 1e-9);
}

#[test]
fn nested_lists_and_counts_agree_with_real_throws() {
    let (_t, mut s) = new();
    let [gold, gem, ring] = ["Gold", "Gem", "Ring"].map(|n| s.create(*b"MISC", n).unwrap());
    let same = list(&mut s, "Same", 50, 1, &[(1, gem, 1), (1, ring, 2)]);
    let each = list(&mut s, "Each", 50, 1 | 2, &[(1, gem, 1), (1, ring, 2)]);
    let chest = s.create(*b"CONT", "Chest").unwrap();
    for (i, (k, n)) in [(gold, 7), (same, 3), (each, 3)].into_iter().enumerate() {
        s.edit(chest, &[EOp::Add("Items".into()), form(&format!("Items[{i}].Item.Item"), k), int(&format!("Items[{i}].Item.Count"), n)]).unwrap();
    }
    let l = s.loot(chest, 5, 1).0.remove(0);
    close(odds(&l, gold), (1.0, 7.0), 1e-9);
    // Один бросок на три штуки: четверть. Три отдельных: 1 − 0,75³. Вместе не выпало — произведение.
    close(odds(&l, gem), (1.0 - 0.75 * 0.75f64.powi(3), 0.25 * 3.0 * 2.0), 1e-9);
    close(odds(&l, ring), (1.0 - 0.75 * 0.75f64.powi(3), 0.25 * 2.0 * 3.0 * 2.0), 1e-9);
    assert_eq!(l.nothing, 0.0);
    for k in [gold, gem, ring] { close(thrown(&s, chest, 5, k), odds(&l, k), 0.04); }
}

#[test]
fn a_list_inside_itself_is_named() {
    let (_t, mut s) = new();
    let gold = s.create(*b"MISC", "Gold").unwrap();
    let a = list(&mut s, "A", 0, 1, &[(1, gold, 1)]);
    let b = list(&mut s, "B", 0, 1, &[(1, a, 1)]);
    s.edit(a, &[EOp::Add("Entries".into()), form("Entries[1].Entry.Item", b), int("Entries[1].Entry.Count", 1), int("Entries[1].Entry.Level", 1)]).unwrap();
    let (l, notes) = s.loot(a, 1, 1);
    assert!(notes.len() == 1 && notes[0].contains("содержит сам себя"), "{notes:?}");
    close(odds(&l[0], gold), (0.5, 0.5), 1e-9);
}

#[test]
fn npc_answers_in_parts_and_borrows_from_the_template() {
    let (_t, mut s) = new();
    let [sword, boots, bone] = [s.create(*b"WEAP", "Sword").unwrap(), s.create(*b"ARMO", "Boots").unwrap(), s.create(*b"MISC", "Bone").unwrap()];
    let death = list(&mut s, "Death", 0, 4, &[(1, bone, 2)]);
    let outfit = s.create(*b"OTFT", "Outfit").unwrap();
    s.edit(outfit, &[EOp::Add("Items".into()), form("Items[0]", boots)]).unwrap();
    let base = s.create(*b"NPC_", "Base").unwrap();
    s.edit(base, &[EOp::Add("Items".into()), form("Items[0].Item.Item", sword), int("Items[0].Item.Count", 1), form("DefaultOutfit", outfit), form("DeathItem", death)]).unwrap();
    let titles = |l: &[Loot]| l.iter().map(|l| (l.title, l.shares[0].key)).collect::<Vec<_>>();
    assert_eq!(titles(&s.loot(base, 1, 1).0), [("Вещи", sword), ("Одежда", boots), ("Добыча при смерти", bone)]);
    // Потомок берёт у шаблона только вещи и одежду.
    let heir = s.create(*b"NPC_", "Heir").unwrap();
    s.edit(heir, &[form("Template", base), int("Config.TemplateFlags", 1 << 8)]).unwrap();
    assert_eq!(titles(&s.loot(heir, 1, 1).0), [("Вещи", sword), ("Одежда", boots)]);
    assert!(s.loot(sword, 1, 1).0.is_empty());
}

#[test]
fn auto_numbers_are_written_at_once_and_undone() {
    let (_t, mut s) = new();
    let f = |p: &str, v: f32| EOp::Set(p.into(), EVal::Val(Val::F32(v)));
    let fire = s.create(*b"MGEF", "Fire").unwrap();
    s.edit(fire, &[f("Data.BaseCost", 1.2)]).unwrap();
    let effect = |s: &mut Session, k: Key, i: usize, mag: f32, dur: i64| s.edit(k, &[EOp::Add("Effects".into()), form(&format!("Effects[{i}].Effect"), fire), f(&format!("Effects[{i}].Data.Magnitude"), mag), int(&format!("Effects[{i}].Data.Duration"), dur)]).unwrap();
    // Две цены округляются вниз по отдельности: 23,6 и 11,5.
    let bolt = s.create(*b"SPEL", "Bolt").unwrap();
    effect(&mut s, bolt, 0, 15.0, 0);
    effect(&mut s, bolt, 1, 8.0, 0);
    s.edit(bolt, &[int("Data.CastType", 1), int("Data.Flags", 0), int("Data.Cost", 5)]).unwrap();
    let a = s.auto(bolt);
    assert_eq!((a.len(), a[0].have, a[0].want), (1, 5, 23 + 11));
    // У непрерывного заклинания длительность не участвует.
    let stream = s.create(*b"SPEL", "Stream").unwrap();
    effect(&mut s, stream, 0, 15.0, 1);
    s.edit(stream, &[int("Data.CastType", 2), int("Data.Flags", 0)]).unwrap();
    assert_eq!(s.auto(stream)[0].want, 23);
    // Ручная стоимость не трогается.
    let hand = s.create(*b"SPEL", "Hand").unwrap();
    s.edit(hand, &[int("Data.Flags", 1), int("Data.Cost", 7)]).unwrap();
    assert!(s.auto(hand).is_empty());
    // NPC шестого уровня: 50 очков поровну между здоровьем, магией и силами, +5 здоровья за уровень и смещения.
    let class = s.create(*b"CLAS", "Fighter").unwrap();
    s.edit(class, &[int("Data.HealthWeight", 1), int("Data.MagickaWeight", 1), int("Data.StaminaWeight", 1), int("Data.OneHanded", 1), int("Data.Block", 3)]).unwrap();
    let race = s.create(*b"RACE", "Folk").unwrap();
    s.edit(race, &[f("DATA.StartingHealth", 50.0), f("DATA.StartingMagicka", 60.0), f("DATA.StartingStamina", 70.0)]).unwrap();
    let npc = s.create(*b"NPC_", "Guard").unwrap();
    s.edit(npc, &[form("Class", class), form("Race", race), int("Config.Flags", 16), int("Config.Level", 6), int("Config.HealthOffset", -10)]).unwrap();
    let want = |s: &Session, p: &str| s.auto(npc).iter().find(|x| x.path == p).unwrap().want;
    assert_eq!(["Stats.Health", "Stats.Magicka", "Stats.Stamina"].map(|p| want(&s, p)), [50 + 16 + 25 - 10, 60 + 17, 70 + 17]);
    assert_eq!((want(&s, "Stats.Skills.OneHanded") - 15, want(&s, "Stats.Skills.Block") - 15, want(&s, "Stats.Skills.Sneak")), (10, 30, 15));
    let before = s.revision;
    assert_eq!(s.write_auto(&[bolt, stream, hand, npc]).unwrap(), 3);
    assert!([bolt, stream, npc].iter().all(|k| s.auto(*k).iter().all(|x| x.have == x.want)));
    assert_eq!(s.write_auto(&[bolt, stream, hand, npc]).unwrap(), 0);
    s.undo();
    assert_eq!((s.auto(bolt)[0].have, s.auto(npc)[0].have == want(&s, "Stats.Health")), (5, false));
    assert!(s.revision > before);
}

#[test]
fn a_zone_counts_what_can_be_taken_from_its_cells() {
    use fk_core::place::Site;
    use fk_core::world::Spot;
    let (_t, mut s) = new();
    let gold = s.create(*b"MISC", "Gold").unwrap();
    let gem = s.create(*b"MISC", "Gem").unwrap();
    s.edit(gem, &[int("Data.Value", 100), EOp::Set("Data.Weight".into(), EVal::Val(Val::F32(0.5)))]).unwrap();
    s.edit(gold, &[int("Data.Value", 1)]).unwrap();
    let l = list(&mut s, "Gems", 50, 1, &[(1, gem, 1), (30, gem, 4)]);
    let chest = s.create(*b"CONT", "Chest").unwrap();
    for (i, (k, n)) in [(gold, 7), (l, 1)].into_iter().enumerate() { s.edit(chest, &[EOp::Add("Items".into()), form(&format!("Items[{i}].Item.Item"), k), int(&format!("Items[{i}].Item.Count"), n)]).unwrap(); }
    let zone = s.create(*b"ECZN", "Zone").unwrap();
    s.edit(zone, &[int("DATA.MinLevel", 5), int("DATA.MaxLevel", 20)]).unwrap();
    let (room, other) = (s.create_cell("Room").unwrap(), s.create_cell("Other").unwrap());
    s.edit(room, &[EOp::Add("EncounterZone".into()), form("EncounterZone", zone)]).unwrap();
    for (c, k) in [(room, chest), (room, chest), (room, gem), (other, chest)] { s.place(k, Site::Cell(c), Spot::default()).unwrap(); }
    let h = s.zone_loot(zone, 50);
    // Уровень не выше предела зоны, поэтому четыре камня с тридцатого уровня не выпадают.
    assert_eq!((h.cells, h.level), (1, 20));
    assert_eq!(h.from.iter().map(|x| (x.0, x.1, x.2)).collect::<Vec<_>>(), [("Сундуки и ящики", 2, 2.0 * (7.0 + 50.0)), ("Жители", 0, 0.0), ("Лежит на виду", 1, 100.0)]);
    assert_eq!((h.items[0], h.items[1]), ((gem, 2.0, 200.0), (gold, 14.0, 14.0)));
    assert_eq!((h.value, h.weight), (214.0, 1.0));
    assert_eq!(s.zone_loot(zone, 1).level, 5);
}

/// Состояние вещи в сундуке попадает в отчёт в процентах, обычные вещи — нет.
#[test]
fn conditions_of_items_are_listed() {
    use fk_core::reports::Scope;
    let (_t, mut s) = new();
    let (sword, bow, chest) = (s.create(*b"WEAP", "Sword").unwrap(), s.create(*b"WEAP", "Bow").unwrap(), s.create(*b"CONT", "Chest").unwrap());
    for (i, k) in [sword, bow].into_iter().enumerate() { s.edit(chest, &[EOp::Add("Items".into()), form(&format!("Items[{i}].Item.Item"), k), int(&format!("Items[{i}].Item.Count"), 1)]).unwrap() }
    assert!(s.conditions(Scope::Mine).lines.is_empty());
    s.edit(chest, &[EOp::Add("Items[1].Extra".into()), EOp::Set("Items[1].Extra.Condition".into(), EVal::Val(Val::F32(1.25)))]).unwrap();
    let r = s.conditions(Scope::Mine);
    assert_eq!(r.lines.len(), 1, "{r:?}");
    assert!(r.lines[0].key == Some(chest) && r.lines[0].cells[1].contains("Bow") && r.lines[0].cells[2..] == ["125", ""], "{r:?}");
}
/// Тело получает цвет слоя «тон кожи» с его силой; остальные слои на него не влияют.
#[test]
fn body_tone_follows_the_face() {
    use fk_core::reports::Scope;
    use fk_core::tone::blend;
    assert_eq!((blend([227, 127, 27, 0], 50), blend([0, 255, 10, 0], 100), blend([0, 255, 10, 0], 0)), ([177, 127, 77], [0, 255, 10], [127; 3]));
    let (_t, mut s) = new();
    let race = s.create(*b"RACE", "Folk").unwrap();
    let head = "HeadData.MaleHeadData";
    s.edit(race, &[int("DATA.Flags", 2), EOp::Add("HeadData".into()), EOp::Add(head.into())]).unwrap();
    for (i, (index, kind)) in [(3, 1), (7, 6)].into_iter().enumerate() {
        s.edit(race, &[EOp::Add(format!("{head}.TintMasks")), int(&format!("{head}.TintMasks[{i}].Index"), index), int(&format!("{head}.TintMasks[{i}].MaskType"), kind)]).unwrap();
    }
    let mut npc = |n: &str, layers: &[(i64, [u8; 4], f64)]| {
        let k = s.create(*b"NPC_", n).unwrap();
        s.edit(k, &[form("Race", race)]).unwrap();
        for (i, (index, c, v)) in layers.iter().enumerate() {
            s.edit(k, &[EOp::Add("Tints".into()), int(&format!("Tints[{i}].Index"), *index), EOp::Set(format!("Tints[{i}].Color"), EVal::Val(Val::Bytes(c.to_vec()))), EOp::Set(format!("Tints[{i}].Value"), EVal::Val(Val::Div(*v)))]).unwrap();
        }
        k
    };
    let (a, plain) = (npc("Alva", &[(3, [9, 9, 9, 0], 1.0), (7, [227, 127, 27, 0], 0.5)]), npc("Plain", &[(3, [9, 9, 9, 0], 1.0)]));
    assert_eq!(s.tone(a).map(|t| (t.have, t.want)), Some((None, [177, 127, 77])));
    assert!(s.tone(plain).is_none(), "слоя тона нет — трогать нечего");
    assert_eq!(s.tones(Scope::Mine).lines.iter().map(|l| l.key).collect::<Vec<_>>(), [Some(a)]);
    let was = s.revision;
    assert_eq!(s.fix_tones(&[a, plain]).unwrap(), 1);
    assert_eq!(s.tone(a).unwrap().have, Some([177, 127, 77]));
    assert_eq!((s.fix_tones(&[a, plain]).unwrap(), s.tones(Scope::Mine).lines.len()), (0, 0));
    s.undo();
    assert!(s.tone(a).unwrap().have.is_none() && s.revision > was, "отмена одна");
}
