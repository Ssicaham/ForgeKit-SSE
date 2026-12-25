//! Демо-мир без файлов игры: `cargo run --example demo -- <пустая папка>`. Создаёт DemoWorld.esm.
use fk_core::session::*;
use fk_core::tree::Val;
fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("укажите папку"));
    std::fs::create_dir_all(&d)?;
    let mut s = Session::load(&d, &[], ActiveSpec::New { name: "DemoWorld.esm".into(), light: false, version: 1.7 }, "russian")?;
    let st = |p: &str, v: Val| EOp::Set(p.into(), EVal::Val(v));
    let name = |n: &str| st("Name", Val::Str(n.into()));
    let mats = [("Iron", "Железный", 1.0, "WeapMaterialIron"), ("Steel", "Стальной", 1.35, "WeapMaterialSteel"), ("Silver", "Серебряный", 1.4, "WeapMaterialSilver"), ("Elven", "Эльфийский", 1.9, "WeapMaterialElven"), ("Glass", "Стеклянный", 2.4, "WeapMaterialGlass"), ("Ebony", "Эбонитовый", 2.8, "WeapMaterialEbony"), ("Daedric", "Даэдрический", 3.4, "WeapMaterialDaedric")];
    for m in mats { s.create(*b"KYWD", m.3)?; }
    let kinds = [("Sword", "меч", 7.0, 9.0, 1.0, 1, 6, "WeapTypeSword"), ("Dagger", "кинжал", 4.0, 2.0, 1.3, 2, 6, "WeapTypeDagger"), ("WarAxe", "топор", 8.0, 11.0, 0.9, 3, 6, "WeapTypeWarAxe"), ("Greatsword", "двуручный меч", 15.0, 16.0, 0.7, 5, 7, "WeapTypeGreatsword"), ("Bow", "лук", 6.0, 5.0, 0.8, 7, 8, "WeapTypeBow")];
    for k in kinds { s.create(*b"KYWD", k.7)?; }
    for (me, mr, mul, mk) in mats {
        for (ke, kr, dmg, wt, sp, an, sk, kk) in kinds {
            let w = s.create(*b"WEAP", &format!("{me}{ke}"))?;
            s.edit(w, &[name(&format!("{mr} {kr}")), st("Game.Damage", Val::Int((dmg * mul) as i64)), st("Game.Weight", Val::F32((wt * (0.8 + mul * 0.2)) as f32)), st("Game.Value", Val::Int((25.0 * mul * mul * dmg / 7.0) as i64)),
                st("Data.Speed", Val::F32(sp)), st("Data.AnimType", Val::Int(an)), st("Data.Skill", Val::Int(sk)), st("Critical.Damage", Val::Int((dmg * mul / 2.0) as i64)), st("Data.Stagger", Val::F32(0.75))])?;
            for k in [mk, kk] { let k = s.resolve(k)?; s.bulk_list(&[w], "Keywords", k, true)?; }
        }
    }
    let eff = s.create(*b"MGEF", "FireDamageFFAimed")?;
    s.edit(eff, &[name("Урон огнём"), st("Data.Flags", Val::Int(5)), st("Data.ActorValue", Val::Int(24)), st("Data.Skill", Val::Int(20)), st("Data.Resist", Val::Int(41)), st("Data.Delivery", Val::Int(2)), st("Description", Val::Str("<mag> ед. урона огнём".into()))])?;
    for (i, (e, r)) in [("Firebolt", "Огненная стрела"), ("Fireball", "Огненный шар"), ("Incinerate", "Испепеление")].iter().enumerate() {
        let k = s.create(*b"SPEL", e)?;
        s.edit(k, &[name(r), st("Data.Cost", Val::Int(41 + 90 * i as i64)), st("Data.Delivery", Val::Int(2)), EOp::Add("Effects".into()), EOp::Set("Effects[0].Effect".into(), EVal::Form(Some(eff))), st("Effects[0].Data.Magnitude", Val::F32(25.0 + 17.5 * i as f32))])?;
    }
    let race = s.create(*b"FACT", "TownGuardFaction")?;
    s.edit(race, &[name("Стража города")])?;
    let perk = s.create(*b"PERK", "Armsman00")?;
    s.edit(perk, &[name("Мастер меча"), st("Description", Val::Str("Одноручное оружие наносит на 20% больше урона.".into())), EOp::Add("Effects".into()), st("Effects[0].Header.Type", Val::Int(2)), st("Effects[0].Effect.EntryPoint", Val::Int(35)), st("Effects[0].Param", Val::F32(1.2))])?;
    for (i, (e, r)) in [("GuardWest", "Стражник западных ворот"), ("GuardEast", "Стражник восточных ворот"), ("SmithHelga", "Хельга"), ("MageOrin", "Орин")].iter().enumerate() {
        let k = s.create(*b"NPC_", e)?;
        s.edit(k, &[name(r), st("Config.Level", Val::Int(10 + 5 * i as i64)), EOp::Add("Items".into()), EOp::Set("Items[0].Item.Item".into(), EVal::Form(Some(s.resolve(if i < 2 { "SteelSword" } else { "IronDagger" })?)))])?;
        s.bulk_list(&[k], "Factions", race, true)?;
        s.bulk_list(&[k], "Perks", perk, true)?;
        let f = s.resolve(["Firebolt", "Fireball"][i % 2])?;
        s.bulk_list(&[k], "Spells", f, true)?;
    }
    let l = s.create(*b"LVLI", "LItemWeaponSword")?;
    for (i, m) in ["Iron", "Steel", "Elven", "Glass"].iter().enumerate() {
        let w = s.resolve(&format!("{m}Sword"))?;
        s.edit(l, &[EOp::Add("Entries".into()), EOp::Set(format!("Entries[{i}].Entry.Item"), EVal::Form(Some(w))), st(&format!("Entries[{i}].Entry.Level"), Val::Int(1 + 6 * i as i64))])?;
    }
    let c = s.create(*b"COBJ", "RecipeSteelSword")?;
    s.edit(c, &[EOp::Set("Result".into(), EVal::Form(Some(s.resolve("SteelSword")?))), EOp::Add("Conditions".into()), st("Conditions[0].Condition.Function", Val::Int(448)), EOp::Set("Conditions[0].Condition.Param1".into(), EVal::Form(Some(perk))), st("Conditions[0].Condition.Value", Val::F32(1.0))])?;
    let q = s.create(*b"QUST", "TownGuardQuest")?;
    s.edit(q, &[name("Ночной дозор"), st("General.Flags", Val::Int(0x11)), EOp::Add("ReferenceAlias".into()), st("ReferenceAlias[0].AliasName", Val::Str("Captain".into())), EOp::Set("ReferenceAlias[0].Actor".into(), EVal::Form(Some(s.resolve("GuardWest")?))), EOp::Add("ReferenceAlias".into()), st("ReferenceAlias[1].AliasName", Val::Str("Smith".into()))])?;
    for (i, (n, t, o)) in [(10, "Капитан попросил проверить западные ворота.", "Проверить западные ворота"), (20, "У ворот найден след костра.", "Рассказать капитану о костре"), (100, "Дозор усилен. Капитан благодарен.", "")].iter().enumerate() {
        s.edit(q, &[EOp::Add("Stages".into()), st(&format!("Stages[{i}].StageIndex.StageIndex"), Val::Int(*n)), EOp::Add(format!("Stages[{i}].LogEntries")), EOp::Add(format!("Stages[{i}].LogEntries[0].LogEntry")), st(&format!("Stages[{i}].LogEntries[0].LogEntry"), Val::Str(t.to_string()))])?;
        if !o.is_empty() {
            s.edit(q, &[EOp::Add("Objectives".into()), st(&format!("Objectives[{i}].ObjectiveIndex"), Val::Int(*n)), st(&format!("Objectives[{i}].DisplayText"), Val::Str(o.to_string()))])?;
        }
    }
    let (b, t) = s.new_branch(q, "TownGuardBranch")?;
    s.edit(t, &[name("Что случилось у ворот?")])?;
    let mut topics = vec![t];
    for (e, n) in [("TownGuardAskFire", "Какие огни?"), ("TownGuardAccept", "Я проверю."), ("TownGuardRefuse", "Это не моё дело."), ("TownGuardReward", "А награда?")] {
        let t = s.new_topic(q, e, Some(b))?;
        s.edit(t, &[name(n)])?;
        topics.push(t);
    }
    let say = |s: &mut Session, i: Key, t: &str| s.edit(i, &[st("Responses[0].ResponseText", Val::Str(t.into()))]);
    let first = s.children(topics[0])[0];
    say(&mut s, first, "Тише. Ночью у ворот видели огни.")?;
    let second = s.create_info(topics[0])?;
    say(&mut s, second, "Возвращайся, когда проверишь стену.")?;
    let one: Vec<Key> = topics.iter().map(|t| s.children(*t)[0]).collect();
    for (i, t) in [(1, "Будто костёр за стеной. Стража туда не ходит."), (2, "Вот и славно. Ключ от калитки у Хельги."), (3, "Как знаешь."), (4, "Сотня септимов, если вернёшься живым.")] {
        say(&mut s, one[i], t)?;
    }
    for (a, z) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 4), (4, 2)] {
        s.link_topic(one[a], topics[z], true)?;
    }
    let sc = s.new_scene(q, "TownGuardScene")?;
    for i in 0..2 {
        s.edit(sc, &[EOp::Add("Phases".into()), EOp::Add("Actors".into()), st(&format!("Actors[{i}].ActorID"), Val::Int(i))])?;
    }
    for (i, n) in ["Капитан зовёт", "Разговор", "Расходятся"].iter().enumerate() {
        s.edit(sc, &[st(&format!("Phases[{i}].Name"), Val::Str(n.to_string()))])?;
    }
    for (ty, actor, a, z) in [(0, 0, 0, 0), (0, 1, 1, 1), (2, 0, 1, 2), (1, 1, 1, 2)] {
        let i = s.add_action(sc, ty, actor, a)?;
        s.edit(sc, &[st(&format!("Actions[{i}].EndPhase"), Val::Int(z))])?;
        if ty == 0 {
            s.edit(sc, &[EOp::Set(format!("Actions[{i}].Topic"), EVal::Form(Some(topics[actor as usize])))])?;
        }
    }
    s.new_package(q, "TownGuardPatrol")?;
    let ev = s.create(*b"SMEN", "ChangeLocationEvent")?;
    let br = s.new_story_node(*b"SMBN", "TownBranch", ev)?;
    let node = s.new_story_node(*b"SMQN", "TownNightNode", br)?;
    s.edit(node, &[EOp::Add("Quests".into()), EOp::Set("Quests[0].Quest".into(), EVal::Form(Some(q)))])?;
    let bad: Vec<_> = s.validate();
    println!("записей {}, замечаний {bad:?}", s.active.records.len());
    s.save(&d.join("bak"), false)?;
    Ok(())
}
