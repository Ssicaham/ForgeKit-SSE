//! Сквозные тесты: настоящие файлы во временной папке Data.
use fk_core::edit::Bulk;
use fk_core::plugin::*;
use fk_core::query::Query;
use fk_core::schema::schema;
use fk_core::session::*;
use fk_core::tree::{find, Val};
use fk_core::{env, Sig};
use std::path::{Path, PathBuf};

fn group(sig: &Sig, recs: &[Rec]) -> Vec<u8> {
    let mut b = vec![];
    recs.iter().for_each(|r| r.write(&mut b));
    let mut o = b"GRUP".to_vec();
    o.extend((b.len() as u32 + 24).to_le_bytes());
    o.extend(sig);
    o.extend([0; 12]);
    o.extend(b);
    o
}
fn rec(sig: &Sig, id: u32, subs: &[Sub]) -> Rec {
    Rec { h: RecHeader { sig: *sig, flags: 0, form_id: id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }
}
fn plugin(flags: u32, masters: &[&str], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut h = Header::new(false, 1.7);
    h.h.flags = flags;
    h.masters = masters.iter().map(|s| s.to_string()).collect();
    let mut o = vec![];
    h.write(&mut o);
    groups.iter().for_each(|g| o.extend(g));
    o
}
fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}
fn u(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Skyrim.esm (локализован, строки в BSA) + Lib.esm с ключевым словом и сжатой бронёй.
fn world() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    let sword = rec(b"WEAP", 0x12EB7, &[
        Sub::new(b"EDID", z("IronSword")), Sub::new(b"OBND", vec![0; 12]), Sub::new(b"FULL", u(7)),
        Sub::new(b"KSIZ", u(1)), Sub::new(b"KWDA", u(0x1E711)), Sub::new(b"DESC", u(0)),
        Sub::new(b"DATA", [u(25), 9f32.to_le_bytes().to_vec(), vec![7, 0]].concat()),
        Sub::new(b"DNAM", vec![0; 100]), Sub::new(b"CRDT", vec![0; 24]), Sub::new(b"VNAM", u(1)),
    ]);
    let kw = rec(b"KYWD", 0x1E711, &[Sub::new(b"EDID", z("WeapTypeSword")), Sub::new(b"CNAM", u(0))]);
    std::fs::write(d.join("Skyrim.esm"), plugin(F_ESM | F_LOCALIZED, &[], &[group(b"KYWD", &[kw]), group(b"WEAP", &[sword])])).unwrap();
    std::fs::write(d.join("Skyrim - Interface.bsa"), bsa("skyrim_russian.strings", &strings(&[(7, "Железный меч")]))).unwrap();

    let lkw = rec(b"KYWD", 0x0100_0801, &[Sub::new(b"EDID", z("LibKeyword")), Sub::new(b"CNAM", u(0))]);
    let mut armor = rec(b"ARMO", 0x0100_0802, &[
        Sub::new(b"EDID", z("LibArmor")), Sub::new(b"FULL", z("Броня")), Sub::new(b"BOD2", vec![0; 8]),
        Sub::new(b"KSIZ", u(2)), Sub::new(b"KWDA", [u(0x0100_0801), u(0x1E711)].concat()),
        Sub::new(b"DATA", vec![0; 8]), Sub::new(b"DNAM", u(2500)),
    ]);
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    std::io::Write::write_all(&mut z, &armor.payload).unwrap();
    armor.payload = [u(armor.payload.len() as u32), z.finish().unwrap()].concat().into();
    armor.h.flags |= F_COMPRESSED;
    std::fs::write(d.join("Lib.esm"), plugin(F_ESM, &["Skyrim.esm"], &[group(b"KYWD", &[lkw]), group(b"ARMO", &[armor])])).unwrap();
    (t, d)
}
fn strings(v: &[(u32, &str)]) -> Vec<u8> {
    let (mut dir, mut data) = (vec![], vec![]);
    for (id, s) in v {
        dir.extend(u(*id));
        dir.extend(u(data.len() as u32));
        data.extend(z(s));
    }
    [u(v.len() as u32), u(data.len() as u32), dir, data].concat()
}
/// Минимальный BSA v105 с одним сжатым LZ4 файлом.
fn bsa(name: &str, content: &[u8]) -> Vec<u8> {
    let mut e = lz4_flex::frame::FrameEncoder::new(vec![]);
    std::io::Write::write_all(&mut e, content).unwrap();
    let packed = [u(content.len() as u32), e.finish().unwrap()].concat();
    let mut o = b"BSA\0".to_vec();
    for v in [105, 36, 7, 1, 1, 8, name.len() as u32 + 1, 0] {
        o.extend(u(v));
    }
    o.extend([0; 8]);
    o.extend(u(1));
    o.extend([0; 12]);
    o.push(8);
    o.extend(z("strings"));
    let at = o.len() + 16 + name.len() + 1;
    o.extend([0; 8]);
    o.extend(u(packed.len() as u32));
    o.extend(u(at as u32));
    o.extend(z(name));
    o.extend(packed);
    o
}
fn order(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
fn open_new(d: &Path, light: bool) -> Session {
    Session::load(d, &order(&["Skyrim.esm", "Lib.esm"]), ActiveSpec::New { name: "My.esp".into(), light, version: 1.7 }, "russian").unwrap()
}
fn reopen(d: &Path) -> Session {
    Session::load(d, &order(&["Skyrim.esm", "Lib.esm", "My.esp"]), ActiveSpec::Existing("My.esp".into()), "russian").unwrap()
}
fn get(s: &Session, k: Key, p: &str) -> String {
    let (pl, d) = s.decode_winner(k).unwrap();
    let n = find(&d.nodes, p).unwrap_or_else(|| panic!("нет {p}"));
    match &n.kind {
        fk_core::tree::Kind::Leaf(t, v) => s.fmt_val(pl, t, v),
        k => format!("{k:?}"),
    }
}
fn set(p: &str, v: Val) -> EOp {
    EOp::Set(p.into(), EVal::Val(v))
}

#[test]
fn override_localized_then_master_inserted_before() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let sword = s.resolve("IronSword").unwrap();
    assert_eq!(&*s.row(sword).unwrap().name, "Железный меч");

    // Сначала мастером становится Lib.esm, потом перед ним — Skyrim.esm: индексы сдвигаются дважды.
    let libkw = s.resolve("LibKeyword").unwrap();
    let mine = s.create(*b"WEAP", "MySword").unwrap();
    s.bulk_list(&[mine], "Keywords", libkw, true).unwrap();
    assert_eq!(s.active.header.masters, ["Lib.esm"]);
    s.edit(sword, &[set("Game.Damage", Val::Int(50))]).unwrap();
    assert_eq!(s.active.header.masters, ["Skyrim.esm", "Lib.esm"]);
    s.edit(sword, &[EOp::Set("Template".into(), EVal::Form(Some(mine)))]).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    assert!(!s.dirty());

    let s = reopen(&d);
    let mine = s.resolve("MySword").unwrap();
    assert_eq!(get(&s, mine, "Keywords[0]"), "LibKeyword [KYWD:01000801]");
    assert_eq!(get(&s, sword, "Game.Damage"), "50");
    assert_eq!(get(&s, sword, "Name"), "Железный меч");
    assert_eq!(get(&s, sword, "Keywords[0]"), "WeapTypeSword [KYWD:0001E711]");
    assert_eq!(get(&s, sword, "Template"), "MySword [WEAP:02000800]");
    assert_eq!(s.rec(mine, s.active.idx).unwrap().h.form_id, 0x0200_0800);
    let bad: Vec<_> = s.validate().into_iter().filter(|i| i.sev == Severity::Error).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn undo_redo_restores_bytes_and_masters() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let mut states = vec![s.build().unwrap()];
    let sword = s.resolve("IronSword").unwrap();
    let armor = s.resolve("LibArmor").unwrap();
    s.edit(armor, &[set("ArmorRating", Val::Div(30.5))]).unwrap();
    states.push(s.build().unwrap());
    let c = s.duplicate(&[sword, sword]).unwrap();
    assert_eq!(&*s.row(c[1]).unwrap().edid, "IronSwordCopy02");
    states.push(s.build().unwrap());
    s.bulk(&[sword, c[0], armor], "Game.Damage", &Bulk::Mul(1.5)).unwrap();
    states.push(s.build().unwrap());
    s.remove(&[c[0]]).unwrap();
    states.push(s.build().unwrap());
    for i in (0..4).rev() {
        s.undo().unwrap();
        assert_eq!(s.build().unwrap(), states[i], "отмена до {i}");
    }
    assert!(s.undo().is_none() && !s.dirty());
    assert_eq!(&*s.row(sword).unwrap().name, "Железный меч");
    for st in &states[1..] {
        s.redo().unwrap();
        assert_eq!(&s.build().unwrap(), st);
    }
}

#[test]
fn merged_typing_is_one_step_and_save_point_is_kept() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"MISC", "Thing").unwrap();
    for t in ["К", "Ку", "Куб"] {
        s.edit(k, &[set("Name", Val::Str(t.into()))]).unwrap();
    }
    assert_eq!(s.history().count(), 2);
    s.save(&d.join("bak"), false).unwrap();
    s.edit(k, &[set("Name", Val::Str("Кубик".into()))]).unwrap();
    assert!(s.dirty());
    s.undo().unwrap();
    assert!(!s.dirty());
    assert_eq!(get(&s, k, "Name"), "Куб");
    s.undo().unwrap();
    s.create(*b"MISC", "Other").unwrap();
    assert!(s.dirty(), "после новой ветки правок точка сохранения недостижима");
}

#[test]
fn failed_edit_changes_nothing() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let sword = s.resolve("IronSword").unwrap();
    let before = s.build().unwrap();
    assert!(s.edit(sword, &[set("Game.Damage", Val::Int(1)), set("Game.Damage", Val::Int(70000))]).is_err());
    assert!(s.bulk(&[sword], "Name", &Bulk::Add(1.0)).is_err());
    assert!(s.create(*b"WEAP", "ironsword").is_err());
    assert_eq!(s.build().unwrap(), before);
    assert!(!s.dirty() && !s.row(sword).unwrap().active);
}

#[test]
fn every_type_can_be_created_and_reloaded() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let sigs: Vec<Sig> = schema().records.iter().map(|r| r.sig).filter(|s| *s != *b"????" && no_create(*s).is_none()).collect();
    for sig in &sigs {
        let n = if sig == b"GMST" { "fTestValue".to_string() } else { format!("T_{}", fk_core::sig_str(*sig)) };
        s.create(*sig, &n).unwrap_or_else(|e| panic!("{n}: {e:#}"));
    }
    s.save(&d.join("bak"), false).unwrap();
    let s = reopen(&d);
    assert_eq!(s.active.records.len(), sigs.len());
    let v: Vec<_> = s.validate();
    assert!(v.is_empty(), "{v:?}");
    assert!(sigs.len() > 100);
    for (k, r) in s.active.records.iter() {
        assert!(!s.decode(*k, s.active.idx).unwrap().2.opaque, "{}", fk_core::sig_str(r.h.sig));
    }
    // Порядок групп — как у Creation Kit.
    let b = s.build().unwrap();
    let (_, at) = Header::read(&b).unwrap();
    let mut ranks = vec![];
    walk(&b, at, |e| {
        if let Ev::Group(g @ GroupHeader { kind: 0, .. }) = e {
            ranks.push(group_rank(g.label));
        }
        Ok(())
    })
    .unwrap();
    assert!(ranks.is_sorted() && ranks.iter().all(|r| *r != usize::MAX));
}

#[test]
fn lists_keep_counters() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let sword = s.resolve("IronSword").unwrap();
    let k = s.create(*b"LVLI", "MyList").unwrap();
    let subs = |s: &Session, k: Key| s.active.records[&k].subs().unwrap();
    let sub = |s: &Session, k: Key, x: &Sig| subs(s, k).into_iter().find(|y| y.sig == *x).map(|y| y.data);
    for i in 0..3 {
        s.edit(k, &[EOp::Add("Entries".into()), EOp::Set(format!("Entries[{i}].Entry.Item"), EVal::Form(Some(sword)))]).unwrap();
    }
    assert_eq!(sub(&s, k, b"LLCT"), Some(vec![3]));
    s.edit(k, &[EOp::Add("Entries[1].Extra".into())]).unwrap();
    s.edit(k, &[EOp::Remove("Entries[0]".into())]).unwrap();
    assert_eq!(sub(&s, k, b"LLCT"), Some(vec![2]));
    let order: Vec<String> = subs(&s, k).iter().map(|x| fk_core::sig_str(x.sig)).collect();
    assert_eq!(order, ["EDID", "OBND", "LVLD", "LVLF", "LLCT", "LVLO", "COED", "LVLO"]);
    s.edit(k, &[EOp::Remove("Entries[1]".into()), EOp::Remove("Entries[0]".into())]).unwrap();
    assert_eq!(sub(&s, k, b"LLCT"), None);

    // Предел в 255 записей не должен молча переполнять байт.
    let ops: Vec<EOp> = (0..255).map(|_| EOp::Add("Entries".into())).collect();
    s.edit(k, &ops).unwrap();
    assert!(s.edit(k, &[EOp::Add("Entries".into())]).is_err());

    let kw = s.resolve("WeapTypeSword").unwrap();
    s.bulk_list(&[sword], "Keywords", kw, false).unwrap();
    assert!(sub(&s, sword, b"KSIZ").is_none() && sub(&s, sword, b"KWDA").is_none());
    s.bulk_list(&[sword], "Keywords", kw, true).unwrap();
    assert_eq!(sub(&s, sword, b"KSIZ"), Some(u(1)));

    let m = s.create(*b"MGEF", "MyEffect").unwrap();
    s.edit(m, &[EOp::Add("CounterEffects".into())]).unwrap();
    assert_eq!(get(&s, m, "Data.CounterCount"), "1");
    let n = s.create(*b"NPC_", "MyNpc").unwrap();
    let p = s.create(*b"PERK", "MyPerk").unwrap();
    s.bulk_list(&[n], "Perks", p, true).unwrap();
    assert_eq!(sub(&s, n, b"PRKZ"), Some(u(1)));
    assert_eq!(get(&s, n, "Perks[0].Rank"), "1");
}

#[test]
fn perk_effect_layout_follows_type_and_function() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"PERK", "MyPerk").unwrap();
    s.edit(k, &[EOp::Add("Effects".into()), EOp::Add("Effects".into())]).unwrap();
    let e = |s: &mut Session, p: &str, v: Val| s.edit(k, &[set(p, v)]).unwrap_or_else(|x| panic!("{p}: {x:#}"));
    e(&mut s, "Effects[0].Header.Type", Val::Int(2));
    e(&mut s, "Effects[0].Effect.EntryPoint", Val::Int(35));
    e(&mut s, "Effects[0].Param", Val::F32(1.25));
    assert_eq!(get(&s, k, "Effects[0].Param"), "1.25");
    // Смена функции в пределах того же типа параметра значение сохраняет.
    e(&mut s, "Effects[0].Effect.Function", Val::Int(2));
    assert_eq!(get(&s, k, "Effects[0].Param"), "1.25");
    e(&mut s, "Effects[0].Effect.Function", Val::Int(5));
    e(&mut s, "Effects[0].Param.ActorValue", Val::F32(6.0));
    e(&mut s, "Effects[0].Effect.Function", Val::Int(9));
    e(&mut s, "Effects[0].Button", Val::Str("Нажать".into()));
    e(&mut s, "Effects[1].Header.Type", Val::Int(0));
    e(&mut s, "Effects[1].Effect.Stage", Val::Int(10));
    let order: Vec<String> = s.active.records[&k].subs().unwrap().iter().map(|x| fk_core::sig_str(x.sig)).collect();
    assert_eq!(order[4..], ["PRKE", "DATA", "EPFT", "EPF2", "EPF3", "EPFD", "PRKF", "PRKE", "DATA", "PRKF"]);
    assert!(!s.decode_winner(k).unwrap().1.opaque);
}

#[test]
fn conditions_choose_parameter_types() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"COBJ", "MyRecipe").unwrap();
    let kw = s.resolve("LibKeyword").unwrap();
    s.edit(k, &[EOp::Add("Conditions".into())]).unwrap();
    // 448 HasPerk, 560 HasKeyword, 14 GetActorValue
    s.edit(k, &[set("Conditions[0].Condition.Function", Val::Int(560)), EOp::Set("Conditions[0].Condition.Param1".into(), EVal::Form(Some(kw)))]).unwrap();
    s.edit(k, &[set("Conditions[0].Condition.Value", Val::F32(1.0))]).unwrap();
    // Ссылка внутри условия тоже перенумеровывается при добавлении мастера.
    s.edit(k, &[EOp::Set("Workbench".into(), EVal::Form(Some(s.resolve("WeapTypeSword").unwrap())))]).unwrap();
    assert_eq!(get(&s, k, "Conditions[0].Condition.Param1"), "LibKeyword [KYWD:01000801]");
    s.edit(k, &[set("Conditions[0].Condition.Function", Val::Int(14)), set("Conditions[0].Condition.Param1", Val::Int(24))]).unwrap();
    assert_eq!(get(&s, k, "Conditions[0].Condition.Param1"), "Health");
}

#[test]
fn light_plugin_limits() {
    let (_t, d) = world();
    let mut s = open_new(&d, true);
    s.active.header.next_id = 0xFFE;
    let ids: Vec<u32> = (0..4).map(|i| key_id(s.create(*b"KYWD", &format!("K{i}")).unwrap())).collect();
    assert_eq!(ids, [0xFFE, 0xFFF, 0x800, 0x801]);
    assert!(s.form_id(key(s.active.idx, 0x801)).starts_with("FE000801"));
    let mut s = open_new(&d, false);
    s.active.header.next_id = 0x1000;
    s.create(*b"KYWD", "Big").unwrap();
    assert!(s.set_meta("a", "", true).is_err());
}

#[test]
fn save_backs_up_and_detects_foreign_changes() {
    let (_t, d) = world();
    let bak = d.join("bak");
    let mut s = open_new(&d, false);
    s.create(*b"MISC", "One").unwrap();
    assert!(s.save(&bak, false).unwrap().is_none());
    let first = std::fs::read(d.join("My.esp")).unwrap();
    s.create(*b"MISC", "Two").unwrap();
    let b = s.save(&bak, false).unwrap().unwrap();
    assert_eq!(std::fs::read(b).unwrap(), first);
    std::fs::write(d.join("My.esp"), b"other program").unwrap();
    s.create(*b"MISC", "Three").unwrap();
    assert!(s.save(&bak, false).unwrap_err().to_string().starts_with("CHANGED"));
    s.save(&bak, true).unwrap();
    assert_eq!(reopen(&d).active.records.len(), 3);
    assert!(!d.join("My.fktmp").exists());
}

#[test]
fn official_and_broken_files_are_refused() {
    let (_t, d) = world();
    let load = |a: &str| Session::load(&d, &order(&["Skyrim.esm", "Lib.esm"]), ActiveSpec::Existing(a.into()), "russian").err().map(|e| e.to_string());
    assert!(load("Skyrim.esm").unwrap().contains("официальный"));
    for n in ["ccbgssse001-fish.esm", "Update.esm"] {
        assert!(is_official(n));
    }
    assert!(check_new_name("../x.esp").is_err() && check_new_name("Мод.esp").is_err() && check_new_name("Ok Mod.esp").is_ok());
    // Любое усечение файла — ошибка, а не паника.
    let good = std::fs::read(d.join("Lib.esm")).unwrap();
    for n in 0..good.len() {
        std::fs::write(d.join("Bad.esp"), &good[..n]).unwrap();
        let r = Session::load(&d, &order(&["Skyrim.esm", "Bad.esp"]), ActiveSpec::Existing("Bad.esp".into()), "russian");
        assert!(r.is_err() || r.unwrap().active.records.len() < 2);
    }
}

#[test]
fn query_language() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let run = |s: &Session, q: &str| -> Vec<String> {
        let mut v: Vec<String> = Query::parse(q).run(s, &|_| true).iter().map(|&i| s.rows[i as usize].edid.to_string()).collect();
        v.sort();
        v
    };
    assert_eq!(run(&s, "железный"), ["IronSword"]);
    assert_eq!(run(&s, "type:weap damage>=7 weight<10"), ["IronSword"]);
    assert_eq!(run(&s, "урон>7"), Vec::<String>::new());
    assert_eq!(run(&s, "kw:libkey"), ["LibArmor"]);
    assert_eq!(run(&s, "тип:броня"), ["LibArmor"]);
    assert_eq!(run(&s, "type:kywd -weap"), ["LibKeyword"]);
    assert_eq!(run(&s, "00012eb7"), ["IronSword"]);
    s.edit(s.resolve("IronSword").unwrap(), &[set("Game.Damage", Val::Int(9))]).unwrap();
    assert_eq!(run(&s, "is:edited is:conflict"), ["IronSword"]);
    assert_eq!(run(&s, "is:new"), Vec::<String>::new());
    let k = s.resolve("WeapTypeSword").unwrap();
    let r = Refs::build(&s.base);
    assert_eq!(r.of(k).len(), 2);
    assert_eq!(s.active_refs(k), [s.resolve("IronSword").unwrap()]);
}

#[test]
fn discovery_order_and_masters() {
    let (_t, d) = world();
    std::fs::write(d.join("B.esp"), plugin(0, &["Lib.esm"], &[])).unwrap();
    std::fs::write(d.join("A.esp"), plugin(0, &["Gone.esm"], &[])).unwrap();
    let f = env::discover(&d, Some("*Lib.esm\r\n*B.esp\r\nA.esp\r\n")).unwrap();
    assert_eq!(f.iter().map(|x| (x.name.as_str(), x.enabled)).collect::<Vec<_>>(), [("Skyrim.esm", true), ("Lib.esm", true), ("B.esp", true), ("A.esp", false)]);
    assert_eq!(env::with_masters(&f, &["B.esp".into()]).unwrap(), ["Skyrim.esm", "Lib.esm", "B.esp"]);
    assert!(env::with_masters(&f, &["A.esp".into()]).unwrap_err().contains("Gone.esm"));
    assert_eq!(env::utc_stamp(1_709_210_096), "20240229-123456");
}

/// Настоящие плагины: FORGEKIT_CORPUS — папка, где они лежат. Мастера заменяются заглушками.
#[test]
fn corpus_noop_save_and_master_shift() {
    let Some(root) = std::env::var_os("FORGEKIT_CORPUS") else { return };
    fn files(d: &Path, v: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                files(&p, v);
            } else if p.extension().is_some_and(|x| x == "esp" || x == "esm") {
                v.push(p);
            }
        }
    }
    let mut v = vec![];
    files(Path::new(&root), &mut v);
    let mut trees = 0;
    let (mut same, mut shifted, mut refused, mut frags, mut badfrag) = (0, 0, 0, 0, vec![]);
    for p in v {
        let b = std::fs::read(&p).unwrap();
        let Ok((h, _)) = Header::read(&b) else { continue };
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("AAA.esm"), plugin(F_ESM, &[], &[group(b"KYWD", &[rec(b"KYWD", 0x800, &[Sub::new(b"EDID", z("FkExtra")), Sub::new(b"CNAM", u(0))])])])).unwrap();
        let mut ord = vec!["AAA.esm".to_string()];
        for m in &h.masters {
            std::fs::write(d.join(m), plugin(F_ESM, &[], &[])).unwrap();
            ord.push(m.clone());
        }
        ord.push("Test.esp".into());
        std::fs::write(d.join("Test.esp"), &b).unwrap();
        let mut s = Session::load(d, &ord, ActiveSpec::Existing("Test.esp".into()), "english").unwrap();
        for k in s.rows.iter().filter(|r| r.sig == *b"PACK").map(|r| r.key).collect::<Vec<_>>() {
            assert!(s.pack_round_trip(k).unwrap(), "{}: пакет {} собран иначе", p.display(), s.describe(k));
            trees += !s.steps(k).unwrap().is_empty() as usize;
        }
        let out = s.build().unwrap();
        assert!(out[24..] == b[24..] || out.len() == b.len() && diff_only_count(&out, &b), "{}: файл изменился без правок", p.display());
        same += 1;
        // Мастер, встающий в начало списка, сдвигает номера во всём файле.
        let texts = |s: &Session| -> Vec<(Key, String)> {
            let mut v: Vec<_> = s.active.records.iter().map(|(k, _)| {
                let (_, _, d) = s.decode(*k, s.active.idx).unwrap();
                let mut t = String::new();
                fk_core::tree::leaves(&d.nodes, &mut |p, n| {
                    if let fk_core::tree::Kind::Leaf(ty, v) = &n.kind { t += &format!("{p}={}\n", s.fmt_val(s.active.idx, ty, v)) }
                });
                (*k, t)
            }).collect();
            v.sort();
            v
        };
        // Фрагменты скриптов: чтение и обратная запись не меняют ни байта.
        for (k, r) in s.active.records.iter() {
            if !matches!(&r.h.sig, b"QUST" | b"INFO" | b"SCEN" | b"PACK" | b"PERK") || !r.subs().unwrap().iter().any(|x| x.sig == *b"VMAD") {
                continue;
            }
            let mut subs = r.subs().unwrap();
            match fk_core::fragments::read(r.h.sig, &subs) {
                Ok(f) => {
                    fk_core::fragments::write(r.h.sig, &mut subs, &f).unwrap();
                    frags += 1;
                    assert!(subs == r.subs().unwrap(), "{} {}: фрагменты изменились", p.display(), s.form_id(*k));
                }
                Err(_) => badfrag.push(format!("{} {}", p.display(), s.form_id(*k))),
            }
        }
        let before = texts(&s);
        let extra = s.resolve("FkExtra").unwrap();
        match s.create(*b"MISC", "FkProbe").and_then(|k| s.bulk_list(&[k], "Keywords", extra, true)) {
            Ok(_) => {
                shifted += 1;
                s.save(&d.join("bak"), false).unwrap();
                let s2 = Session::load(d, &ord, ActiveSpec::Existing("Test.esp".into()), "english").unwrap();
                let mut after = texts(&s2);
                after.retain(|x| !x.1.contains("FkProbe"));
                assert!(before == after, "{}: содержимое изменилось после сдвига мастеров", p.display());
            }
            Err(e) => {
                assert!(e.to_string().contains("перенумеровать"), "{e:#}");
                println!("отказ {}: {e:#}", p.display());
                refused += 1;
            }
        }
    }
    println!("без изменений: {same}, со сдвигом мастеров: {shifted}, отказов: {refused}, деревьев процедур: {trees}, фрагментов: {frags}, нераспознанных: {badfrag:?}");
}
fn diff_only_count(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).enumerate().all(|(i, (x, y))| x == y || (34..38).contains(&i))
}

fn group_of(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    let mut o = b"GRUP".to_vec();
    o.extend((body.len() as u32 + 24).to_le_bytes());
    o.extend(label);
    o.extend(kind.to_le_bytes());
    o.extend([0; 8]);
    o.extend(body);
    o
}
fn bytes_of(r: &Rec) -> Vec<u8> {
    let mut b = vec![];
    r.write(&mut b);
    b
}

/// Мастер с темой, репликой, миром, внешней ячейкой и объектами.
fn nested_world() -> (tempfile::TempDir, PathBuf) {
    let (t, d) = world();
    let topic = rec(b"DIAL", 0x0100_0900, &[Sub::new(b"EDID", z("LibTopic")), Sub::new(b"PNAM", vec![0; 4]), Sub::new(b"DATA", vec![0; 4]), Sub::new(b"SNAM", *b"CUST"), Sub::new(b"TIFC", u(1))]);
    let info = rec(b"INFO", 0x0100_0901, &[Sub::new(b"ENAM", vec![0; 4]), Sub::new(b"CNAM", vec![0])]);
    let dial = group_of(*b"DIAL", 0, &[bytes_of(&topic), group_of(u(0x0100_0900).try_into().unwrap(), 7, &bytes_of(&info))].concat());
    let world = rec(b"WRLD", 0x0100_0910, &[Sub::new(b"EDID", z("LibWorld")), Sub::new(b"DATA", vec![0]), Sub::new(b"OFST", vec![7; 8])]);
    let cell = rec(b"CELL", 0x0100_0911, &[Sub::new(b"DATA", vec![0, 0]), Sub::new(b"XCLC", [(-1i32).to_le_bytes(), 33i32.to_le_bytes(), [0; 4]].concat())]);
    let mut pers = rec(b"REFR", 0x0100_0912, &[Sub::new(b"NAME", u(0x12EB7)), Sub::new(b"DATA", vec![0; 24])]);
    pers.h.flags = F_PERSISTENT;
    let temp = rec(b"REFR", 0x0100_0913, &[Sub::new(b"NAME", u(0x12EB7)), Sub::new(b"DATA", vec![0; 24])]);
    let cl: [u8; 4] = u(0x0100_0911).try_into().unwrap();
    let inner = group_of(cl, 6, &[group_of(cl, 8, &bytes_of(&pers)), group_of(cl, 9, &bytes_of(&temp))].concat());
    let sub = group_of([4, 0, 0xFF, 0xFF], 5, &[bytes_of(&cell), inner].concat());
    let wl: [u8; 4] = u(0x0100_0910).try_into().unwrap();
    let wrld = group_of(*b"WRLD", 0, &[bytes_of(&world), group_of(wl, 1, &group_of([1, 0, 0xFF, 0xFF], 4, &sub))].concat());
    std::fs::write(d.join("Lib.esm"), plugin(F_ESM, &["Skyrim.esm"], &[dial, wrld])).unwrap();
    (t, d)
}
/// Структура групп и записей в виде «вид:метка» и «СИГН:id».
fn shape(b: &[u8]) -> Vec<String> {
    let (_, at) = Header::read(b).unwrap();
    let mut v = vec![];
    walk(b, at, |e| {
        v.push(match e {
            Ev::Group(g) => format!("[{}:{:08X}", g.kind, if g.kind == 0 { 0 } else { u32::from_le_bytes(g.label) }),
            Ev::End => "]".into(),
            Ev::Rec { h, .. } => format!("{}:{:06X}", fk_core::sig_str(h.sig), h.form_id & 0xFF_FFFF),
        });
        Ok(())
    })
    .unwrap();
    v
}

#[test]
fn nested_overrides_bring_their_owners() {
    let (_t, d) = nested_world();
    let mut s = open_new(&d, false);
    let lib = 1u16;
    assert_eq!(s.children(key(lib, 0x910)), [key(lib, 0x911)]);
    // Правка объекта переносит ячейку и мир и строит те же блоки, что в исходном файле.
    s.edit(key(lib, 0x913), &[EOp::Add("Scale".into()), set("Scale", Val::F32(2.0))]).unwrap();
    s.edit(key(lib, 0x912), &[EOp::Add("Scale".into())]).unwrap();
    let info = s.create_info(key(lib, 0x900)).unwrap();
    s.edit(key(lib, 0x901), &[set("FavorLevel", Val::Int(1))]).unwrap();
    s.create(*b"CELL", "MyRoom").unwrap();
    let b = s.build().unwrap();
    let own = key_id(info);
    let want = [
        "[0:00000000", "[2:00000009", "[3:00000004", "CELL:000801", "]", "]", "]",
        "[0:00000000", "WRLD:000910", "[1:01000910", "[4:FFFF0001", "[5:FFFF0004", "CELL:000911", "[6:01000911", "[8:01000911", "REFR:000912", "]", "[9:01000911", "REFR:000913", "]", "]", "]", "]", "]", "]",
        "[0:00000000", "DIAL:000900", "[7:01000900", "INFO:000901", &format!("INFO:{own:06X}"), "]", "]",
    ];
    assert_eq!(shape(&b), want);
    // Таблица смещений мира в копию не попадает.
    assert!(!s.active.records[&key(lib, 0x910)].subs().unwrap().iter().any(|x| x.sig == *b"OFST"));
    s.save(&d.join("bak"), false).unwrap();
    let mut s = reopen(&d);
    assert_eq!(s.build().unwrap(), b);
    // Удаление темы забирает реплики, отмена возвращает файл байт-в-байт.
    assert_eq!(s.remove(&[key(lib, 0x900), key(lib, 0x910)]).unwrap(), 7);
    assert_eq!(s.active.records.len(), 1);
    s.undo().unwrap();
    assert_eq!(s.build().unwrap(), b);
    // Ещё одна реплика в уже существующую группу.
    s.create_info(key(lib, 0x900)).unwrap();
    assert_eq!(shape(&s.build().unwrap()).iter().filter(|x| x.starts_with("[7:")).count(), 1);
}

#[test]
fn esm_lists_overridden_references() {
    let (_t, d) = nested_world();
    let mut s = Session::load(&d, &order(&["Skyrim.esm", "Lib.esm"]), ActiveSpec::New { name: "My.esm".into(), light: false, version: 1.7 }, "russian").unwrap();
    s.make_override(&[key(1, 0x913), key(1, 0x912)]).unwrap();
    let (h, _) = Header::read(&s.build().unwrap()).unwrap();
    let onam = h.subs.iter().find(|x| x.sig == *b"ONAM").unwrap();
    assert_eq!(onam.data, u(s.active.records[&key(1, 0x913)].h.form_id));
}

/// Плагин с файлами строк на двух языках.
fn localized() -> (tempfile::TempDir, PathBuf) {
    let (t, d) = world();
    let w = rec(b"WEAP", 0x0100_0800, &[
        Sub::new(b"EDID", z("LocSword")), Sub::new(b"OBND", vec![0; 12]), Sub::new(b"FULL", u(1)), Sub::new(b"DESC", u(2)),
        Sub::new(b"DATA", vec![0; 10]), Sub::new(b"DNAM", vec![0; 100]), Sub::new(b"CRDT", vec![0; 24]), Sub::new(b"VNAM", u(1)),
    ]);
    std::fs::write(d.join("My.esp"), plugin(F_LOCALIZED, &["Skyrim.esm"], &[group(b"WEAP", &[w])])).unwrap();
    std::fs::create_dir(d.join("Strings")).unwrap();
    let dl = |s: &str| [u(1), u(s.len() as u32 + 5), u(2), u(0), u(s.len() as u32 + 1), z(s)].concat();
    for (l, a, b) in [("russian", "Меч", "Острый"), ("english", "Sword", "Sharp")] {
        std::fs::write(d.join(format!("Strings/My_{l}.STRINGS")), strings(&[(1, a)])).unwrap();
        std::fs::write(d.join(format!("Strings/My_{l}.DLSTRINGS")), dl(b)).unwrap();
    }
    (t, d)
}

#[test]
fn localized_plugin_edits_text_not_ids() {
    let (_t, d) = localized();
    let mut s = reopen(&d);
    let k = s.resolve("LocSword").unwrap();
    assert_eq!((get(&s, k, "Name"), get(&s, k, "Description")), ("Меч".into(), "Острый".into()));
    let before = s.build().unwrap();
    for t in ["Кл", "Клинок"] {
        s.edit(k, &[set("Name", Val::Str(t.into()))]).unwrap();
    }
    assert_eq!(s.history().count(), 1);
    assert_eq!(&*s.row(k).unwrap().name, "Клинок");
    assert_eq!(s.build().unwrap(), before, "номер строки не должен меняться");
    s.undo().unwrap();
    assert_eq!((&*s.row(k).unwrap().name, s.dirty()), ("Меч", false));
    s.redo().unwrap();

    // Перенос из локализованного мастера, копия и новая запись получают собственные номера.
    let iron = s.resolve("IronSword").unwrap();
    s.edit(iron, &[set("Game.Damage", Val::Int(9))]).unwrap();
    let c = s.duplicate(&[k]).unwrap()[0];
    s.bulk(&[c], "Name", &Bulk::Suffix(" копия".into())).unwrap();
    let n = s.create(*b"MISC", "Thing").unwrap();
    s.edit(n, &[set("Name", Val::Str("Вещь".into()))]).unwrap();
    s.save(&d.join("bak"), false).unwrap();

    for (lang, sword, desc, thing) in [("russian", "Клинок", "Острый", "Вещь"), ("english", "Sword", "Sharp", "Вещь")] {
        let s = Session::load(&d, &order(&["Skyrim.esm", "Lib.esm", "My.esp"]), ActiveSpec::Existing("My.esp".into()), lang).unwrap();
        assert_eq!((get(&s, k, "Name"), get(&s, k, "Description"), get(&s, n, "Name")), (sword.into(), desc.into(), thing.into()));
        assert_eq!(get(&s, iron, "Name"), "Железный меч");
        assert_eq!(get(&s, c, "Name"), "Клинок копия");
    }
    // Повторное открытие без правок ничего не меняет.
    assert_eq!(reopen(&d).build().unwrap(), std::fs::read(d.join("My.esp")).unwrap());
}

#[test]
fn failed_save_restores_string_files() {
    let (_t, d) = localized();
    let mut s = reopen(&d);
    let k = s.resolve("LocSword").unwrap();
    s.edit(k, &[set("Name", Val::Str("Клинок".into())), set("Game.Damage", Val::Int(3))]).unwrap();
    let file = d.join("Strings/My_russian.STRINGS");
    let old = std::fs::read(&file).unwrap();
    // Временный файл плагина создать нельзя: его имя занято папкой.
    std::fs::create_dir(d.join("My.fktmp")).unwrap();
    assert!(s.save(&d.join("bak"), false).is_err());
    let now = std::fs::read_dir(d.join("Strings")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().to_lowercase() == "my_russian.strings").map(|e| std::fs::read(e.path()).unwrap()).collect::<Vec<_>>();
    assert!(now.contains(&old) && s.dirty());
    std::fs::remove_dir(d.join("My.fktmp")).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    assert_eq!(get(&reopen(&d), k, "Name"), "Клинок");
}

#[test]
fn missing_string_files_refuse_editing() {
    let (_t, d) = localized();
    std::fs::remove_dir_all(d.join("Strings")).unwrap();
    let e = Session::load(&d, &order(&["Skyrim.esm", "Lib.esm", "My.esp"]), ActiveSpec::Existing("My.esp".into()), "russian").err().unwrap();
    assert!(e.to_string().contains("файлах строк"), "{e}");
}

#[test]
fn scripts_can_be_built_from_nothing() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"MISC", "Thing").unwrap();
    let kw = s.resolve("LibKeyword").unwrap();
    let sc = |n: &str| EOp::AddScript("Scripts".into(), n.into());
    let pr = |i: usize, n: &str, t: u8| EOp::AddProp(format!("Scripts.Script[{i}]"), n.into(), t);
    s.edit(k, &[sc("FkFirst"), sc("FkSecond")]).unwrap();
    s.edit(k, &[pr(0, "Key", 1), pr(0, "Text", 2), pr(0, "Count", 3), pr(0, "Mult", 4), pr(0, "On", 5), pr(1, "Keys", 11), pr(1, "Names", 12)]).unwrap();
    let p = |i: usize, j: usize| format!("Scripts.Script[{i}].Property[{j}]");
    s.edit(k, &[
        EOp::Set(format!("{}.Form", p(0, 0)), EVal::Form(Some(kw))), set(&p(0, 1), Val::Str("Привет".into())), set(&p(0, 2), Val::Int(-7)),
        set(&p(0, 3), Val::F32(1.5)), set(&p(0, 4), Val::Int(1)), EOp::Add(p(1, 0)), EOp::Add(p(1, 0)),
        EOp::Set(format!("{}.Element[1].Form", p(1, 0)), EVal::Form(Some(kw))), EOp::Add(p(1, 1)), set(&format!("{}.Element[0]", p(1, 1)), Val::Str("a".into())),
    ])
    .unwrap();
    assert!(s.edit(k, &[sc("fkfirst")]).is_err() && s.edit(k, &[pr(0, "key", 3)]).is_err() && s.edit(k, &[sc("Bad Name")]).is_err());
    // Skyrim.esm встаёт первым мастером: ссылки внутри скриптов тоже сдвигаются.
    let iron = s.resolve("IronSword").unwrap();
    s.make_override(&[iron]).unwrap();
    s.edit(k, &[EOp::Remove(p(0, 1)), EOp::Remove(format!("{}.Element[0]", p(1, 0)))]).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    let mut s = reopen(&d);
    assert!(!s.decode_winner(k).unwrap().1.opaque);
    assert_eq!(get(&s, k, &format!("{}.Form", p(0, 0))), "LibKeyword [KYWD:01000801]");
    assert_eq!(get(&s, k, &format!("{}.Form", p(0, 0))), get(&s, k, &format!("{}.Element[0].Form", p(1, 0))));
    assert_eq!((get(&s, k, &p(0, 1)), get(&s, k, &p(0, 2)), get(&s, k, &format!("{}.Element[0]", p(1, 1)))), ("-7".into(), "1.5".into(), "a".into()));
    s.edit(k, &[EOp::Remove("Scripts.Script[1]".into()), EOp::Remove("Scripts.Script[0]".into())]).unwrap();
    assert!(!s.active.records[&k].subs().unwrap().iter().any(|x| x.sig == *b"VMAD"));
}

#[test]
fn quests_races_and_sections() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    assert!(s.create(*b"RACE", "Empty").is_ok());
    let q = s.create(*b"QUST", "MyQuest").unwrap();
    let kw = s.resolve("LibKeyword").unwrap();
    // Счётчики внутри вложенных групп (ключевые слова алиаса).
    s.edit(q, &[EOp::Add("Stages".into()), EOp::Add("Stages[0].LogEntries".into()), EOp::Add("Stages[0].LogEntries[0].Conditions".into()), EOp::Add("ReferenceAlias".into()), EOp::Add("ReferenceAlias[0].Keywords".into())]).unwrap();
    s.edit(q, &[EOp::Set("ReferenceAlias[0].Keywords[0]".into(), EVal::Form(Some(kw)))]).unwrap();
    let sigs = |s: &Session, k: Key| s.active.records[&k].subs().unwrap().iter().map(|x| fk_core::sig_str(x.sig)).collect::<Vec<_>>();
    let v = sigs(&s, q);
    let at = |x: &str| v.iter().position(|y| y == x).unwrap_or_else(|| panic!("нет {x}: {v:?}"));
    assert!(at("NEXT") < at("INDX") && at("INDX") < at("QSDT") && at("QSDT") < at("CTDA") && at("CTDA") < at("ALST") && at("KSIZ") + 1 == at("KWDA") && at("KWDA") < at("ALED"));
    // Номера алиасов не повторяются, даже если удалить последний.
    s.edit(q, &[EOp::Add("LocationAlias".into()), EOp::Remove("LocationAlias[0]".into()), EOp::Add("ReferenceAlias".into())]).unwrap();
    assert_eq!((get(&s, q, "ReferenceAlias[1].AliasID"), get(&s, q, "NextAliasID")), ("2".into(), "3".into()));
    let t = s.create(*b"DIAL", "MyTopic").unwrap();
    s.create_info(t).unwrap();
    s.create_info(t).unwrap();
    assert_eq!((get(&s, t, "InfoCount"), get(&s, t, "SubtypeName")), ("2".into(), "Custom".into()));
    let sc = s.create(*b"SCEN", "MyScene").unwrap();
    s.edit(sc, &[EOp::Add("Phases".into()), EOp::Add("Phases[0].CompletionConditions".into()), EOp::Add("Phases".into()), EOp::Add("Actions".into()), EOp::Add("Actions[0].Timer".into())]).unwrap();
    s.edit(sc, &[set("Actions[0].Timer.DurationSeconds", Val::F32(3.0)), set("Phases[1].Name", Val::Str("Вторая".into()))]).unwrap();
    assert_eq!(get(&s, sc, "Phases[1].Name"), "Вторая");
    assert_eq!(get(&s, sc, "Actions[0].Timer.DurationSeconds"), "3");
    s.edit(sc, &[EOp::Remove("Actions[0].Timer".into()), EOp::Remove("Phases[0]".into())]).unwrap();
    assert_eq!(get(&s, sc, "Phases[0].Name"), "Вторая");
    assert!(!s.decode_winner(sc).unwrap().1.opaque);
}

#[test]
fn damaged_script_files_do_not_panic() {
    let mut b = 0xFA57_C0DEu32.to_be_bytes().to_vec();
    b.extend([0; 12]);
    let w = |s: &str| [&(s.len() as u16).to_be_bytes()[..], s.as_bytes()].concat();
    b.extend([w("a"), w("b"), w("c")].concat());
    b.extend([0, 5]);
    b.extend([w("Fk"), w("Quest"), w(""), w("Value"), w("Int")].concat());
    b.extend([0, 0, 0, 0, 1]);
    b.extend([0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1]);
    b.extend([0, 3, 0, 4, 0, 2, 0, 0, 0, 0, 7, 0, 0, 0, 0]);
    let s = fk_core::pex::parse(&b).unwrap();
    assert_eq!((s.name.as_str(), s.parent.as_str(), s.props[0].code()), ("Fk", "Quest", 3));
    for n in 0..b.len() {
        assert!(fk_core::pex::parse(&b[..n]).is_err());
        let mut x = b.clone();
        x[n] = x[n].wrapping_add(0x5F);
        let _ = fk_core::pex::parse(&x);
    }
}

#[test]
fn object_ids_change_with_every_reference() {
    let (_t, d) = nested_world();
    let mut s = open_new(&d, false);
    s.active.header.next_id = 0x5000;
    let q = s.create(*b"QUST", "MyQuest").unwrap();
    let t = s.create(*b"DIAL", "MyTopic").unwrap();
    let i = s.create_info(t).unwrap();
    s.edit(t, &[EOp::Set("Quest".into(), EVal::Form(Some(q)))]).unwrap();
    let m = s.create(*b"MISC", "Thing").unwrap();
    s.edit(m, &[EOp::AddScript("Scripts".into(), "Fk".into()), EOp::AddProp("Scripts.Script[0]".into(), "Q".into(), 1), EOp::Set("Scripts.Script[0].Property[0].Form".into(), EVal::Form(Some(q)))]).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    let mut s = reopen(&d);
    let before = s.build().unwrap();
    // Чужие, занятые и недопустимые номера отклоняются без следа.
    let iron = s.resolve("IronSword").unwrap();
    assert!(s.renumber(&[(iron, 0x900)]).is_err() && s.renumber(&[(q, key_id(t))]).is_err() && s.renumber(&[(q, 0x7FF)]).is_err() && s.renumber(&[(q, 0x100_0000)]).is_err());
    assert_eq!(s.build().unwrap(), before);
    s.renumber(&[(q, 0xABC), (t, 0xABD)]).unwrap();
    let me = s.active.idx;
    let (q2, t2) = (key(me, 0xABC), key(me, 0xABD));
    assert_eq!((s.resolve("MyQuest").unwrap(), s.children(t2), s.exists(q)), (q2, vec![i], false));
    assert!(get(&s, t2, "Quest").contains("ABC]") && get(&s, m, "Scripts.Script[0].Property[0].Form").contains("ABC]"));
    // Старый номер в этом сеансе не выдаётся; повторная смена и новая реплика работают.
    assert!(s.renumber(&[(m, key_id(q))]).is_err());
    s.renumber(&[(t2, 0xABE)]).unwrap();
    s.create_info(key(me, 0xABE)).unwrap();
    let after = s.build().unwrap();
    assert_eq!(shape(&after).iter().filter(|x| x.starts_with("[7:")).count(), 1);
    assert!(s.validate().iter().all(|i| i.sev != Severity::Error));
    for _ in 0..3 {
        s.undo().unwrap();
    }
    assert_eq!(s.build().unwrap(), before);
    for _ in 0..3 {
        s.redo().unwrap();
    }
    assert_eq!(s.build().unwrap(), after);
    // Сжатие под ESL.
    assert!(s.set_meta("a", "", true).is_err());
    assert_eq!(s.compact().unwrap(), 3);
    s.set_meta("a", "", true).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    let s = reopen(&d);
    let t = s.resolve("MyTopic").unwrap();
    assert_eq!(s.children(t).len(), 2);
    assert!(get(&s, t, "Quest").starts_with("MyQuest"));
    assert!(s.active.records.keys().all(|k| key_id(*k) <= 0xFFF));
}

#[test]
fn quest_dialog_scene_workflow() {
    use fk_core::fragments::Slot;
    use fk_core::quest::Link;
    let (_t, d) = nested_world();
    let mut s = open_new(&d, false);
    let q = s.create(*b"QUST", "MyQuest").unwrap();
    let (b, t) = s.new_branch(q, "MyBranch").unwrap();
    let t2 = s.new_topic(q, "MyAnswer", Some(b)).unwrap();
    let sc = s.new_scene(q, "MyScene").unwrap();
    let parts = s.quest_parts(q, None);
    assert_eq!((parts.branches.clone(), parts.topics.clone(), parts.scenes.clone()), (vec![b], vec![t, t2], vec![sc]));
    // Индекс ссылок и полный перебор дают одно и то же.
    assert_eq!(s.quest_parts(q, Some(&Refs::build(&s.base))), parts);

    let first = s.children(t)[0];
    let (i2, i3) = (s.create_info(t).unwrap(), s.create_info(t).unwrap());
    assert_eq!(s.ordered_infos(t), [first, i2, i3]);
    s.move_info(t, i3, 0).unwrap();
    assert_eq!(s.ordered_infos(t), [i3, first, i2]);
    s.move_info(t, i3, 2).unwrap();
    assert_eq!(s.ordered_infos(t), [first, i2, i3]);
    s.remove(&[i2]).unwrap();
    assert_eq!((s.ordered_infos(t), get(&s, t, "InfoCount")), (vec![first, i3], "2".into()));
    s.undo().unwrap();
    assert_eq!(s.ordered_infos(t), [first, i2, i3]);

    s.link_topic(first, t2, true).unwrap();
    let g = s.dialog_graph(&s.quest_parts(q, None));
    let n = g.iter().find(|n| n.key == t).unwrap();
    assert!(n.start && n.branch == Some(b) && n.infos[0].links == [(t2, Link::Choice)]);
    assert!(!g.iter().find(|n| n.key == t2).unwrap().start);
    s.link_topic(first, t2, false).unwrap();
    assert!(s.dialog_graph(&parts)[0].infos[0].links.is_empty());

    // Безымянную тему, как у сцен игры, называет её первая реплика, а без реплик — номер.
    assert_eq!(s.topic_title(t2), "MyAnswer");
    s.edit(t2, &[EOp::Remove("EditorID".into())]).unwrap();
    assert!(s.topic_title(t2).starts_with("[DIAL:"), "{}", s.topic_title(t2));
    let said = s.create_info(t2).unwrap();
    s.edit(said, &[EOp::Add("Responses".into()), EOp::Set("Responses[0].ResponseText".into(), EVal::Val(Val::Str("Good day".into())))]).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(s.topic_title(t2), "“Good day”");
    for _ in 0..3 { s.undo().unwrap(); }
    assert_eq!(s.topic_title(t2), "MyAnswer");

    // Фрагменты: стадия квеста, реплика, фаза сцены.
    s.edit(q, &[EOp::Add("ReferenceAlias".into()), EOp::Set("ReferenceAlias[0].AliasName".into(), EVal::Val(Val::Str("Player".into())))]).unwrap();
    let name = s.fragment_script(q).unwrap();
    assert!(name.starts_with("QF_MyQuest_0"), "{name}");
    s.set_fragment(q, Slot::Stage(10, 0), &name, Some("Fragment_0")).unwrap();
    s.set_fragment(q, Slot::Stage(20, 0), &name, Some("Fragment_1")).unwrap();
    assert_eq!(get(&s, q, "Scripts.Script[0].Property[0].Alias"), "0");
    // Фрагмент следует за номером стадии и исчезает вместе с ней.
    s.edit(q, &[EOp::Add("Stages".into()), EOp::Set("Stages[0].StageIndex.StageIndex".into(), EVal::Val(Val::Int(10)))]).unwrap();
    s.edit(q, &[EOp::Set("Stages[0].StageIndex.StageIndex".into(), EVal::Val(Val::Int(15)))]).unwrap();
    assert_eq!(s.fragments(q).unwrap()[0].slot, Slot::Stage(15, 0));
    s.edit(q, &[EOp::Remove("Stages[0]".into())]).unwrap();
    assert_eq!(s.fragments(q).unwrap().len(), 1);
    s.undo().unwrap();
    s.edit(q, &[EOp::Set("Stages[0].StageIndex.StageIndex".into(), EVal::Val(Val::Int(10)))]).unwrap();
    // Скрипт на алиасе квеста без единого скрипта.
    let q9 = s.create(*b"QUST", "AliasOnly").unwrap();
    s.edit(q9, &[EOp::Add("ReferenceAlias".into())]).unwrap();
    s.add_alias_scripts(q9, 0).unwrap();
    s.edit(q9, &[EOp::AddScript("Scripts.AliasScripts[1].Scripts".into(), "MyAlias".into())]).unwrap_or_else(|e| {
        let mut t = vec![];
        fk_core::tree::leaves(&s.decode_winner(q9).unwrap().1.nodes, &mut |p, _| t.push(p.to_string()));
        panic!("{e:#} {t:#?}")
    });
    assert_eq!((s.quest_of(first), s.quest_of(sc)), (Some(q), Some(q)));
    let tif = s.fragment_script(first).unwrap();
    assert!(!tif.starts_with("TIF__"), "{tif}");
    s.set_fragment(first, Slot::End, &tif, Some("Fragment_0")).unwrap();
    let sf = s.fragment_script(sc).unwrap();
    s.set_fragment(sc, Slot::PhaseBegin(0), &sf, Some("Fragment_0")).unwrap();
    // Удаление фазы сдвигает действия и фрагменты.
    s.edit(sc, &[EOp::Add("Phases".into()), EOp::Add("Phases".into())]).unwrap();
    s.add_action(sc, 0, 0, 2).unwrap();
    s.add_action(sc, 2, 0, 0).unwrap();
    s.set_fragment(sc, Slot::PhaseEnd(2), &sf, Some("Fragment_2")).unwrap();
    s.edit(sc, &[set("Actions[1].EndPhase", Val::Int(1))]).unwrap();
    s.remove_phase(sc, 1).unwrap();
    assert_eq!((get(&s, sc, "Actions[0].StartPhase"), get(&s, sc, "Actions[1].EndPhase"), get(&s, sc, "Actions[1].Index")), ("1".into(), "0".into(), "2".into()));
    assert_eq!(s.fragments(sc).unwrap().iter().map(|e| e.slot).collect::<Vec<_>>(), [Slot::PhaseBegin(0), Slot::PhaseEnd(1)]);
    s.undo().unwrap();
    s.set_fragment(sc, Slot::PhaseEnd(2), &sf, None).unwrap();
    assert!(s.set_fragment(sc, Slot::Stage(1, 0), &sf, Some("Fragment_1")).is_err());
    s.save(&d.join("bak"), false).unwrap();
    let mut s = reopen(&d);
    assert_eq!(s.fragments(q).unwrap().iter().map(|e| e.slot).collect::<Vec<_>>(), [Slot::Stage(10, 0), Slot::Stage(20, 0)]);
    assert_eq!((s.fragments(first).unwrap()[0].slot, s.fragments(sc).unwrap()[0].slot), (Slot::End, Slot::PhaseBegin(0)));
    // Флаг фрагмента сброшен чужой программой, а сам он остался: виден, назван в проверке, сохраняется байт в байт.
    {
        let path = d.join(s.active_name());
        let whole = std::fs::read(&path).unwrap();
        let mut b = whole.clone();
        let head: Vec<u8> = [&[2, 2, tif.len() as u8, 0], tif.as_bytes()].concat();
        let at = b.windows(head.len()).position(|w| w == head).unwrap();
        b[at + 1] = 0;
        std::fs::write(&path, &b).unwrap();
        let mut s = reopen(&d);
        let f = s.fragments(first).unwrap();
        assert_eq!((f.len(), f[0].slot, f[0].func.as_str()), (1, Slot::Lost(0), "Fragment_0"));
        assert!(!s.decode_winner(first).unwrap().1.opaque);
        assert!(s.validate().iter().any(|i| i.key == Some(first) && i.text.contains("Fragment_0") && i.text.contains("без флага")));
        let subs = s.active.records[&first].subs().unwrap();
        let mut same = subs.clone();
        fk_core::fragments::write(*b"INFO", &mut same, &fk_core::fragments::read(*b"INFO", &subs).unwrap()).unwrap();
        assert!(same == subs);
        assert!(s.wake_fragment(first, Slot::Begin, Slot::End).is_err());
        s.wake_fragment(first, Slot::Lost(0), Slot::End).unwrap();
        assert_eq!(s.fragments(first).unwrap().iter().map(|e| (e.slot, e.func.clone())).collect::<Vec<_>>(), [(Slot::End, "Fragment_0".to_string())]);
        assert!(!s.validate().iter().any(|i| i.text.contains("без флага")));
        s.undo().unwrap();
        assert_eq!(s.fragments(first).unwrap()[0].slot, Slot::Lost(0), "отменяется одним шагом");
        std::fs::write(&path, whole).unwrap();
    }
    s.set_fragment(first, Slot::End, &tif, None).unwrap();
    assert!(s.fragments(first).unwrap().is_empty());
    assert!(s.validate().iter().all(|i| i.sev != Severity::Error));
}

#[test]
fn seq_file_follows_start_enabled() {
    let (_t, d) = nested_world();
    let mut s = open_new(&d, false);
    let q = s.create(*b"QUST", "MyQuest").unwrap();
    s.create(*b"QUST", "Other").unwrap();
    s.edit(q, &[set("General.Flags", Val::Int(0))]).unwrap();
    s.save(&d.join("bak"), false).unwrap();
    let seq = || walkdir(&d).into_iter().find(|p| p.extension().is_some_and(|e| e == "seq")).map(|p| std::fs::read(p).unwrap());
    s.edit(q, &[set("General.Flags", Val::Int(0x11))]).unwrap();
    let want: Vec<u8> = s.seq_quests().iter().flat_map(|k| s.active.records[k].h.form_id.to_le_bytes()).collect();
    assert!(s.seq_quests().contains(&q));
    s.save(&d.join("bak"), false).unwrap();
    assert_eq!(seq().unwrap(), want);
    s.edit(q, &[set("General.Flags", Val::Int(0x10))]).unwrap();
    let done = s.snapshot().save(&d.join("bak"), false).unwrap();
    s.saved(&done);
    assert_eq!(seq().unwrap().len(), want.len() - 4);
    // Об исчезнувшем из списка квесте говорится прямо.
    assert!(done.notes.len() == 1 && done.notes[0].contains("MyQuest"), "{:?}", done.notes);
}
fn walkdir(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d).unwrap().flatten().flat_map(|e| if e.path().is_dir() { walkdir(&e.path()) } else { vec![e.path()] }).collect()
}

#[test]
fn package_template_and_story_nodes() {
    let (_t, d) = nested_world();
    let mut s = open_new(&d, false);
    let t = s.create(*b"PACK", "MyTemplate").unwrap();
    s.edit(t, &[set("PackData.Type", Val::Int(19))]).unwrap();
    // Входные данные шаблона собираем напрямую: два значения с номерами 3 и 7.
    let r = s.active.records[&t].clone();
    let mut subs = r.subs().unwrap();
    let at = subs.iter().position(|x| x.sig == *b"PKCU").unwrap();
    subs[at].data[..4].copy_from_slice(&u(2));
    let end = subs.iter().position(|x| x.sig == *b"POBA").unwrap();
    subs.splice(at + 1..end, [
        Sub::new(b"ANAM", z("Bool")), Sub::new(b"CNAM", vec![1]), Sub::new(b"ANAM", z("Float")), Sub::new(b"CNAM", 5f32.to_le_bytes().to_vec()),
        Sub::new(b"UNAM", vec![3]), Sub::new(b"UNAM", vec![7]), Sub::new(b"XNAM", vec![8]),
    ]);
    let rec = r.with_subs(&subs);
    std::sync::Arc::make_mut(&mut s.active.records).insert(t, rec.into());
    let p = s.create(*b"PACK", "MyPackage").unwrap();
    s.apply_template(p, t).unwrap();
    s.apply_template(p, t).unwrap();
    let v: Vec<_> = s.active.records[&p].subs().unwrap().iter().map(|x| fk_core::sig_str(x.sig)).skip_while(|x| x != "PKCU").collect();
    assert_eq!(v, ["PKCU", "ANAM", "CNAM", "ANAM", "CNAM", "UNAM", "UNAM", "XNAM", "POBA", "INAM", "PDTO", "POEA", "INAM", "PDTO", "POCA", "INAM", "PDTO"]);
    assert_eq!((get(&s, p, "Counter.DataInputCount"), get(&s, p, "PackData.Type").contains("18") || !s.decode_winner(p).unwrap().1.opaque), ("2".into(), true));
    assert!(s.apply_template(t, p).is_err() && s.apply_template(t, t).is_err());

    let root = s.create(*b"SMEN", "Event").unwrap();
    let a = s.new_story_node(*b"SMBN", "BranchA", root).unwrap();
    let b = s.new_story_node(*b"SMQN", "NodeB", root).unwrap();
    let c = s.new_story_node(*b"SMQN", "NodeC", a).unwrap();
    let tr = s.story_tree();
    assert_eq!((tr[&None].clone(), tr[&Some(root)].clone(), tr[&Some(a)].clone()), (vec![root], vec![a, b], vec![c]));
    assert!(s.new_story_node(*b"SMQN", "Bad", b).is_err());
}

#[test]
fn compiler_reports_and_builds() {
    use fk_core::papyrus::{compile, Env};
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("Form.psc"), "ScriptName Form Hidden\nInt Function GetFormID() native\n").unwrap();
    std::fs::write(t.path().join("Quest.psc"), "ScriptName Quest extends Form Hidden\nBool Function SetStage(Int aiStage) native\nFunction Wait(Float afTime = 1.0, Bool abNow = false) native\n").unwrap();
    let env = Env::new(&[t.path().to_path_buf()], None);
    let ok = "ScriptName My extends Quest\nInt Property Count = 3 Auto\nEvent OnInit()\n  Int i = 0\n  While i < Count\n    i += 1\n    Wait(abNow = true)\n  EndWhile\n  SetStage(i * 10)\nEndEvent\n";
    let r = compile(ok, "My.psc", &env);
    let p = r.pex.unwrap_or_else(|| panic!("{:?}", r.diags));
    assert_eq!(fk_core::pexfile::read(&fk_core::pexfile::write(&p).unwrap()).unwrap(), p);
    for (bad, line, what) in [
        ("ScriptName My extends Quest\nEvent OnInit()\n  SetStage(\"a\")\nEndEvent\n", 3, "Int"),
        ("ScriptName My extends Quest\nEvent OnInit()\n  Foo()\nEndEvent\n", 3, "Foo"),
        ("ScriptName My extends Nope\n", 1, "Nope"),
        ("ScriptName My extends Quest\nEvent OnInit()\n  If true\nEndEvent\n", 4, ""),
        ("ScriptName My extends Quest\nInt x\nInt x\n", 3, "x"),
    ] {
        let r = compile(bad, "My.psc", &env);
        assert!(r.pex.is_none() && r.diags.iter().any(|d| !d.warn && d.line == line && d.msg.contains(what)), "{bad}: {:?}", r.diags);
    }
    // Число не помещается в Int: предупреждение и наибольшее значение, как в CK.
    let r = compile("ScriptName My extends Quest\nInt x = 999999999999\nInt y = -2147483648\n", "My.psc", &env);
    let v = r.pex.unwrap().object.vars;
    assert_eq!((format!("{:?} {:?}", v[0].init, v[1].init), r.diags.len()), ("Int(2147483647) Int(-2147483648)".into(), 1));
}

#[test]
fn snapshot_is_isolated_and_save_position_is_exact() {
    fn send<T: Send + Sync>(_: &T) {}
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"WEAP", "Mine").unwrap();
    let dmg = |v: i64| EOp::Set("Game.Damage".into(), EVal::Val(Val::Int(v)));
    s.edit(k, &[dmg(5)]).unwrap();
    let snap = s.snapshot();
    send(&snap);
    // Правка того же поля после снимка не вливается в уже снятый шаг.
    s.edit(k, &[dmg(6)]).unwrap();
    s.create(*b"MISC", "Later").unwrap();
    assert_eq!((get(&snap, k, "Game.Damage"), get(&s, k, "Game.Damage")), ("5".into(), "6".into()));
    assert!(snap.resolve("Later").is_err() && !snap.rows.iter().any(|r| &*r.edid == "Later"));
    let done = std::thread::scope(|t| t.spawn(|| snap.save(&d.join("bak"), false)).join().unwrap()).unwrap();
    s.saved(&done);
    assert!(s.dirty(), "правки после снимка должны считаться несохранёнными");
    s.undo().unwrap();
    s.undo().unwrap();
    assert!(!s.dirty(), "состояние снимка — это то, что на диске");
    // Прежний сохранённый шаг отменён и заменён другим: глубина та же, содержимое другое.
    s.undo().unwrap();
    s.edit(k, &[dmg(9)]).unwrap();
    assert!(s.dirty());
    let mut again = reopen(&d);
    assert_eq!(get(&again, again.resolve("Mine").unwrap(), "Game.Damage"), "5");
    // Диск сменился после снимка: сохранение без разрешения отклоняется.
    let old = again.snapshot();
    s.save(&d.join("bak"), false).unwrap();
    assert!(old.save(&d.join("bak"), false).is_err_and(|e| e.to_string().starts_with("CHANGED")));
    again.edit(k, &[dmg(1)]).unwrap();
}

/// Тема с репликами: номера идут не по порядку файла, `prev` — PNAM (`None` — поля нет).
fn topic_group(topic: Option<u32>, id: u32, infos: &[(u32, Option<u32>)]) -> Vec<u8> {
    let mut b = vec![];
    if let Some(t) = topic {
        rec(b"DIAL", t, &[Sub::new(b"EDID", z("Talk")), Sub::new(b"PNAM", 50f32.to_le_bytes().to_vec()), Sub::new(b"QNAM", u(0)), Sub::new(b"DATA", vec![0; 4]), Sub::new(b"SNAM", b"CUST".to_vec()), Sub::new(b"TIFC", u(infos.len() as u32))]).write(&mut b);
    }
    let mut c = vec![];
    for (i, p) in infos {
        let mut v = vec![];
        v.extend(p.map(|p| Sub::new(b"PNAM", u(p))));
        v.push(Sub::new(b"CNAM", vec![0]));
        rec(b"INFO", *i, &v).write(&mut c);
    }
    b.extend(group_of(id.to_le_bytes(), 7, &c));
    group_of(*b"DIAL", 0, &b)
}
fn info_ids(s: &Session, v: &[Key]) -> Vec<u32> {
    v.iter().map(|k| key_id(*k) + ((key_plugin(*k) == s.active.idx) as u32) * 0x10_0000).collect()
}

#[test]
fn reply_order_follows_the_file_when_there_is_no_link() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    // Как в Skyrim.esm: PNAM нет, порядок задаёт файл.
    std::fs::write(d.join("Skyrim.esm"), plugin(F_ESM, &[], &[topic_group(Some(0x900), 0x900, &[(0x950, None), (0x910, None), (0x930, None), (0x920, None)])])).unwrap();
    // Как в дополнениях: чужая реплика переставлена, своя вставлена между чужими, ещё одна первая, одна без указаний.
    std::fs::write(d.join("Dlc.esm"), plugin(F_ESM, &["Skyrim.esm"], &[topic_group(None, 0x900, &[(0x0100_0803, Some(0)), (0x920, Some(0x950)), (0x0100_0801, Some(0x910)), (0x0100_0802, None)])])).unwrap();
    let load = |order: &[&str], a: ActiveSpec| Session::load(&d, &order.iter().map(|s| s.to_string()).collect::<Vec<_>>(), a, "english").unwrap();
    let new = || ActiveSpec::New { name: "Mod.esp".into(), light: false, version: 1.7 };
    let s = load(&["Skyrim.esm"], new());
    let topic = s.resolve("Talk").unwrap();
    let ids = |s: &Session| s.ordered_infos(topic).iter().map(|k| (key_plugin(*k), key_id(*k))).collect::<Vec<_>>();
    assert_eq!(ids(&s), [(0, 0x950), (0, 0x910), (0, 0x930), (0, 0x920)]);
    let mut s = load(&["Skyrim.esm", "Dlc.esm"], new());
    let base = [(1, 0x803), (0, 0x950), (0, 0x920), (0, 0x910), (1, 0x801), (1, 0x802), (0, 0x930)];
    assert_eq!(ids(&s), base);

    // Новая реплика — последняя и ссылается на прежнюю последнюю; чужие записи не тронуты.
    let n = s.create_info(topic).unwrap();
    assert_eq!((*s.ordered_infos(topic).last().unwrap(), info_ids(&s, &s.ordered_infos(topic)).len()), (n, 8));
    assert_eq!(s.active.records.values().filter(|r| r.h.sig == *b"INFO").count(), 1);
    // Перестановка меняет только тех, у кого сменился сосед.
    s.move_info(topic, n, 1).unwrap();
    assert_eq!(s.ordered_infos(topic)[..3], [key(1, 0x803), n, key(0, 0x950)]);
    assert_eq!(s.active.records.values().filter(|r| r.h.sig == *b"INFO").count(), 2);
    s.remove(&[n]).unwrap();
    assert_eq!(ids(&s), base);
}

#[test]
fn moved_replies_are_written_in_talk_order() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("Skyrim.esm"), plugin(F_ESM, &[], &[])).unwrap();
    let file = plugin(0, &["Skyrim.esm"], &[topic_group(Some(0x0100_0900), 0x0100_0900, &[(0x0100_0950, None), (0x0100_0910, None), (0x0100_0930, None)])]);
    std::fs::write(d.join("Mod.esp"), &file).unwrap();
    let load = || Session::load(&d, &["Skyrim.esm".into(), "Mod.esp".into()], ActiveSpec::Existing("Mod.esp".into()), "english").unwrap();
    let mut s = load();
    let topic = s.resolve("Talk").unwrap();
    let k = |i: u32| key(1, i);
    let in_file = |b: &[u8]| -> Vec<u32> {
        let mut v = vec![];
        let (_, at) = Header::read(b).unwrap();
        walk(b, at, |e| {
            if let Ev::Rec { h, .. } = e {
                if h.sig == *b"INFO" {
                    v.push(h.form_id & 0xFFF);
                }
            }
            Ok(())
        })
        .unwrap();
        v
    };
    assert_eq!(s.ordered_infos(topic), [k(0x950), k(0x910), k(0x930)]);
    // Правка, не связанная с порядком, файл не переставляет.
    s.edit(k(0x910), &[set("FavorLevel", Val::Int(1))]).unwrap();
    assert_eq!(in_file(&s.build().unwrap()), [0x950, 0x910, 0x930]);
    s.move_info(topic, k(0x930), 0).unwrap();
    assert_eq!(s.ordered_infos(topic), [k(0x930), k(0x950), k(0x910)]);
    assert_eq!(in_file(&s.build().unwrap()), [0x930, 0x950, 0x910]);
    // Смена номера реплики место не меняет.
    s.renumber(&[(k(0x950), 0xA00)]).unwrap();
    assert_eq!(s.ordered_infos(topic), [k(0x930), k(0xA00), k(0x910)]);
    s.save(&d.join("bak"), false).unwrap();
    let s = load();
    assert_eq!(s.ordered_infos(topic), [k(0x930), k(0xA00), k(0x910)]);
    assert_eq!(in_file(&s.build().unwrap()), [0x930, 0xA00, 0x910]);
}

/// Раскладки, найденные в оригинальных файлах игры: их нет в новых модах.
#[test]
fn oldest_record_layouts_are_understood() {
    use fk_core::tree::{decode_rec, Cx};
    let old = Cx { version: 18, ..Cx::plain() };
    let cell = [Sub::new(b"DATA", vec![2]), Sub::new(b"XCLC", vec![0; 12]), Sub::new(b"LTMP", u(0)), Sub::new(b"LNAM", u(0x9F)), Sub::new(b"XCLW", vec![0; 4])];
    let def = schema().get(*b"CELL").unwrap();
    let d = decode_rec(def, &cell, &old);
    assert!(!d.opaque);
    assert_eq!(find(&d.nodes, "Flags").unwrap().val(), Some(&Val::Int(2)));
    // Правка не удлиняет старое поле.
    let x = fk_core::edit::apply(def, cell.to_vec(), &fk_core::edit::Op::Set("Flags".into(), Val::Int(3)), &old).unwrap();
    assert_eq!(x[0].data, [3]);
    let new = [Sub::new(b"DATA", vec![2, 1])];
    assert_eq!(find(&decode_rec(def, &new, &Cx::plain()).nodes, "Flags").unwrap().val(), Some(&Val::Int(0x102)));

    // Дерево процедур: переопределение флагов идёт после номеров входных данных.
    let step = |pfo: Sub| vec![Sub::new(b"ANAM", z("Procedure")), Sub::new(b"CITC", u(0)), Sub::new(b"PNAM", z("Travel")), Sub::new(b"FNAM", u(1)), Sub::new(b"PKC2", vec![4]), Sub::new(b"PKC2", vec![5]), pfo];
    let mut pack = vec![Sub::new(b"PKDT", vec![0; 12]), Sub::new(b"PSDT", vec![0; 12]), Sub::new(b"PKCU", vec![0; 12]), Sub::new(b"XNAM", vec![1]), Sub::new(b"ANAM", z("Sequence")), Sub::new(b"CITC", u(0)), Sub::new(b"PRCB", vec![0; 8])];
    pack.extend(step(Sub::new(b"PFO2", [vec![4, 0, 0, 0], vec![0; 8], vec![2, 0xA7, 0x92, 0x34]].concat())));
    pack.extend(step(Sub::new(b"PFOR", [vec![0, 0x20, 0, 0], vec![0; 8]].concat())));
    let d = decode_rec(schema().get(*b"PACK").unwrap(), &pack, &Cx::plain());
    assert!(!d.opaque);
    assert_eq!(find(&d.nodes, "ProcedureTree").unwrap().children.len(), 3);
    assert_eq!(find(&d.nodes, "ProcedureTree[1].FlagsOverride2[0].PreferredSpeedOverride").unwrap().val(), Some(&Val::Int(2)));
    assert_eq!(find(&d.nodes, "ProcedureTree[2].FlagsOverride[0].SetGeneralFlags").unwrap().val(), Some(&Val::Int(0x2000)));
    // Два значения подряд: второе — охватывающей ветви. Так в четырёх пакетах Skyrim.esm.
    pack.push(Sub::new(b"PFOR", [vec![0, 0, 0x80, 0], vec![0; 8]].concat()));
    let d = decode_rec(schema().get(*b"PACK").unwrap(), &pack, &Cx::plain());
    assert!(!d.opaque);
    assert_eq!(find(&d.nodes, "ProcedureTree").unwrap().children.len(), 3);
    assert_eq!(find(&d.nodes, "ProcedureTree[2].FlagsOverride[1].SetGeneralFlags").unwrap().val(), Some(&Val::Int(0x800000)));
}

/// Взрывы версий формы 19–30: порядок полей другой. Значения — как в Skyrim.esm.
#[test]
fn old_explosions_are_read_in_their_own_order() {
    use fk_core::edit::{apply, Op};
    use fk_core::tree::{decode_rec, Cx};
    let def = schema().get(*b"EXPL").unwrap();
    let f = |x: f32| x.to_bits();
    let read = |v: &[u32]| {
        let subs = vec![Sub::new(b"DATA", v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())];
        let d = decode_rec(def, &subs, &Cx::plain());
        assert!(!d.opaque);
        (subs, d)
    };
    let val = |d: &fk_core::tree::Decoded, p: &str| find(&d.nodes, &format!("Data.{p}")).unwrap().val().cloned().unwrap();
    let v24 = [f(10.0), 0, f(2000.0), 0, 0x1C23C, 0x59, f(512.0), 0x26113, 0, 1];
    let mut v28 = v24.to_vec();
    v28.push(0);
    for v in [&v24[..], &v28] {
        let (subs, d) = read(v);
        assert_eq!((val(&d, "Force"), val(&d, "Radius"), val(&d, "IsRadius")), (Val::F32(10.0), Val::F32(2000.0), Val::F32(512.0)));
        assert_eq!((val(&d, "Sound1"), val(&d, "Impact")), (Val::Form(0x1C23C), Val::Form(0x26113)));
        assert_eq!((val(&d, "Flags"), val(&d, "SoundLevel")), (Val::Int(0x59), Val::Int(1)));
        // Правка меняет только своё поле и не переводит запись в новую раскладку.
        let after = apply(def, subs.clone(), &Op::Set("Data.Radius".into(), Val::F32(1.0)), &Cx::plain()).unwrap();
        assert_eq!((after[0].data.len(), &after[0].data[8..12]), (v.len() * 4, &1f32.to_le_bytes()[..]));
        assert_eq!((&after[0].data[..8], &after[0].data[12..]), (&subs[0].data[..8], &subs[0].data[12..]));
    }
    let (_, d) = read(&[0, 0, 0, 0, 0, 0, 0, f(50.0), f(60.0), f(25.0), 0x141, 2]);
    assert_eq!((val(&d, "Damage"), val(&d, "Radius"), val(&d, "IsRadius"), val(&d, "Flags"), val(&d, "SoundLevel")), (Val::F32(50.0), Val::F32(60.0), Val::F32(25.0), Val::Int(0x141), Val::Int(2)));
    assert!(find(&d.nodes, "Data.VerticalMult").is_none());
}

#[test]
fn package_counters_follow_their_lists() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let idle = s.create(*b"IDLE", "Wave").unwrap();
    let m = s.create(*b"IDLM", "Marker").unwrap();
    s.edit(m, &[EOp::Add("AnimationCount".into()), EOp::Add("Animations".into())]).unwrap();
    for i in 0..3 {
        s.edit(m, &[EOp::Add("Animations".into()), EOp::Set(format!("Animations[{i}]"), EVal::Form(Some(idle)))]).unwrap();
    }
    let n = |s: &Session, k: Key, p: &str| get(s, k, p);
    let len = |s: &Session| find(&s.decode_winner(m).unwrap().1.nodes, "Animations").unwrap().children.len().to_string();
    assert_eq!(n(&s, m, "AnimationCount"), len(&s));
    s.edit(m, &[EOp::Remove("Animations[0]".into())]).unwrap();
    assert_eq!(n(&s, m, "AnimationCount"), len(&s));
    let p = s.create(*b"PACK", "Pack").unwrap();
    s.edit(p, &[EOp::Add("PackageData".into()), EOp::Add("PackageData.DataInputValues".into())]).unwrap();
    let len = |s: &Session| find(&s.decode_winner(p).unwrap().1.nodes, "PackageData.DataInputValues").unwrap().children.len().to_string();
    assert_eq!(n(&s, p, "Counter.DataInputCount"), len(&s));
}

/// GetWithinDistance в условиях пакета: с флагом «Use packdata» второй параметр — номер входного значения.
#[test]
fn package_data_replaces_a_number_in_conditions() {
    use fk_core::tree::{decode_rec, Cx};
    let read = |flags: u8, p2: u32| {
        let mut c = vec![flags, 0, 0, 0];
        c.extend(1f32.to_le_bytes());
        c.extend([639u16.to_le_bytes(), [0; 2]].concat());
        [0x1Cu32, p2, 0, 0, u32::MAX].iter().for_each(|x| c.extend(x.to_le_bytes()));
        let d = decode_rec(schema().get(*b"PERK").unwrap(), &[Sub::new(b"CTDA", c)], &Cx::plain());
        let v = |p: &str| find(&d.nodes, &format!("Conditions[0].Condition.{p}")).unwrap().val().cloned().unwrap();
        (v("Param1"), v("Param2"))
    };
    assert_eq!(read(0x08, 0x1E), (Val::Int(0x1C), Val::Int(0x1E)));
    assert_eq!(read(0, 512f32.to_bits()), (Val::Form(0x1C), Val::F32(512.0)));
}

/// Номер строки вместо текста испортил бы поле: в плагине без файлов строк он отвергается.
#[test]
fn string_number_is_refused_where_text_is_stored() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"MISC", "Thing").unwrap();
    s.edit(k, &[EOp::Set("Name".into(), EVal::Val(Val::Str("Тыква".into())))]).unwrap();
    let before = get(&s, k, "Name");
    assert!(s.edit(k, &[EOp::Set("Name".into(), EVal::Val(Val::LStr(7, Some("Трон".into()))))]).is_err());
    assert_eq!((get(&s, k, "Name"), s.decode_winner(k).unwrap().1.opaque), (before, false));
}

#[test]
fn npc_is_dressed_by_its_records() {
    use fk_core::actor::look;
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    let id = |s: &str| Sub::new(b"EDID", z(s));
    let sub = |s: &Sig, b: Vec<u8>| Sub::new(s, b);
    let race = |i: u32, name: &str, flags: u32, kin: u32| {
        let mut data = vec![0u8; 128];
        data[32..36].copy_from_slice(&u(flags));
        let mut v = vec![id(name), sub(b"DESC", z("")), sub(b"WNAM", u(0x20)), sub(b"BOD2", vec![0; 8]), sub(b"DATA", data),
            sub(b"MNAM", vec![]), sub(b"ANAM", z("actors\\m\\skeleton.nif")), sub(b"FNAM", vec![]), sub(b"ANAM", z("actors\\f\\skeleton_female.nif")),
            sub(b"NAM0", vec![]), sub(b"MNAM", vec![]), sub(b"INDX", u(0)), sub(b"HEAD", u(0x40)), sub(b"INDX", u(1)), sub(b"HEAD", u(0x41))];
        if kin != 0 {
            v.push(sub(b"RNAM", u(kin)));
        }
        rec(b"RACE", i, &v)
    };
    // Слоты: 32 — тело (бит 2), 33 — кисти (бит 3), 37 — ступни (бит 7), 38 — голени (бит 8), 31 — волосы (бит 1).
    let arma = |i: u32, name: &str, race: u32, slots: u32, pr: u8, m: &str, f: &str, more: Vec<Sub>| {
        let mut v = vec![id(name), sub(b"BOD2", [u(slots), u(0)].concat()), sub(b"RNAM", u(race)), sub(b"DNAM", vec![pr, pr, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0])];
        for (s, p) in [(b"MOD2", m), (b"MOD3", f)] {
            if !p.is_empty() {
                v.push(sub(s, z(p)));
            }
        }
        v.extend(more);
        rec(b"ARMA", i, &v)
    };
    let armo = |i: u32, name: &str, slots: u32, parts: &[u32]| {
        let mut v = vec![id(name), sub(b"BOD2", [u(slots), u(0)].concat())];
        v.extend(parts.iter().map(|p| sub(b"MODL", u(*p))));
        v.extend([sub(b"DATA", vec![0; 8]), sub(b"DNAM", u(0))]);
        rec(b"ARMO", i, &v)
    };
    let hdpt = |i: u32, name: &str, kind: u32, path: &str, extra: &[u32]| {
        let mut v = vec![id(name), sub(b"MODL", z(path)), sub(b"DATA", vec![0]), sub(b"PNAM", u(kind))];
        v.extend(extra.iter().map(|x| sub(b"HNAM", u(*x))));
        rec(b"HDPT", i, &v)
    };
    let npc = |i: u32, name: &str, flags: u32, template: u16, more: Vec<Sub>| {
        let mut c = vec![0u8; 24];
        c[..4].copy_from_slice(&u(flags));
        c[18..20].copy_from_slice(&template.to_le_bytes());
        let mut v = vec![id(name), sub(b"ACBS", c)];
        v.extend(more);
        rec(b"NPC_", i, &v)
    };
    let f = |x: f32| x.to_le_bytes().to_vec();
    let entry = |k: u32| sub(b"LVLO", [u(1), u(k), u(1)].concat());
    let recs = [
        group(b"TXST", &[rec(b"TXST", 0x60, &[id("SkinSet"), sub(b"OBND", vec![0; 12]), sub(b"TX00", z("кожа.dds")), sub(b"TX01", z("кожа_n.dds")), sub(b"DNAM", vec![0; 2])])]),
        group(b"HDPT", &[hdpt(0x40, "Eyes", 2, "глаза.nif", &[]), hdpt(0x41, "RaceHair", 3, "лысина.nif", &[]), hdpt(0x42, "OwnHair", 3, "коса.nif", &[0x43]), hdpt(0x43, "HairLine", 0, "пробор.nif", &[])]),
        group(b"CLFM", &[rec(b"CLFM", 0x50, &[id("Red"), sub(b"CNAM", vec![255, 0, 51, 0]), sub(b"FNAM", u(1))])]),
        group(b"RACE", &[race(0x10, "Nord", 2, 0), race(0x11, "NordVampire", 0, 0x10)]),
        group(b"ARMA", &[
            arma(0x30, "NakedBody", 0x10, 0x104, 0, "тело_1.nif", "дева_1.nif", vec![sub(b"NAM0", u(0x60))]),
            arma(0x31, "NakedHands", 0x10, 0x8, 0, "руки_1.nif", "", vec![]),
            arma(0x32, "CoatAA", 0x11, 0x4, 5, "кафтан_1.nif", "платье_1.nif", vec![sub(b"MODL", u(0x10))]),
            arma(0x33, "BootsAA", 0x10, 0x180, 5, "сапоги.nif", "сапоги.nif", vec![]),
            arma(0x34, "HoodAA", 0x10, 0x2, 5, "капюшон.nif", "капюшон.nif", vec![]),
        ]),
        group(b"ARMO", &[armo(0x20, "Skin", 0x10C, &[0x30, 0x31]), armo(0x21, "Coat", 0x4, &[0x32]), armo(0x22, "Boots", 0x80, &[0x33]), armo(0x23, "Hood", 0x2, &[0x34]), armo(0x24, "Coat2", 0x4, &[0x32])]),
        group(b"LVLI", &[
            rec(b"LVLI", 0x70, &[id("AnyHat"), sub(b"OBND", vec![0; 12]), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LLCT", vec![2]), entry(0x23), entry(0x22)]),
            rec(b"LVLI", 0x71, &[id("Whole"), sub(b"OBND", vec![0; 12]), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![4]), sub(b"LLCT", vec![2]), entry(0x22), entry(0x70)]),
        ]),
        group(b"OTFT", &[rec(b"OTFT", 0x80, &[id("Clothes"), sub(b"INAM", [u(0x21), u(0x71), u(0x24)].concat())])]),
        group(b"NPC_", &[
            npc(0x90, "Bjorn", 0, 0, vec![sub(b"RNAM", u(0x10)), sub(b"PNAM", u(0x42)), sub(b"HCLF", u(0x50)), sub(b"NAM7", f(75.0)), sub(b"DOFT", u(0x80)), sub(b"QNAM", [f(0.5), f(0.25), f(1.0)].concat())]),
            // Черты берёт у Бьорна, одежда своя (её нет).
            npc(0x91, "Double", 1, 1, vec![sub(b"TPLT", u(0x90)), sub(b"RNAM", u(0x11)), sub(b"NAM7", f(0.0))]),
            npc(0x92, "Vampire", 1, 0x100, vec![sub(b"TPLT", u(0x90)), sub(b"RNAM", u(0x11)), sub(b"NAM7", f(0.0))]),
            npc(0x93, "Loop", 0, 1, vec![sub(b"TPLT", u(0x93)), sub(b"RNAM", u(0x10))]),
        ]),
    ];
    std::fs::write(d.join("Skyrim.esm"), plugin(F_ESM, &[], &recs)).unwrap();
    let mut s = Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let paths = |a: &fk_core::actor::Actor| a.parts.iter().map(|p| (p.path.clone(), p.hidden)).collect::<Vec<_>>();
    let at = |s: &Session, n: &str| look(s, s.resolve(n).unwrap()).unwrap();

    let a = at(&s, "Bjorn");
    assert_eq!((a.skeleton.as_str(), a.female, a.weight), ("actors\\m\\skeleton.nif", false, 0.75));
    // Кафтан закрыл тело, сапоги — голени: у голого тела слотов не осталось. Капюшон достался из вложенного списка.
    assert_eq!(paths(&a), [("руки_1.nif".into(), 0x186), ("кафтан_1.nif".into(), 0x18A), ("сапоги.nif".into(), 0xE), ("капюшон.nif".into(), 0x18C)]);
    assert_eq!(a.covered, 0x186);
    assert_eq!((a.parts[0].thin.as_deref(), a.parts[2].thin.as_deref()), (Some("руки_0.nif"), None));
    assert_eq!(a.face, "actors\\character\\facegendata\\facegeom\\Skyrim.esm\\00000090.nif");
    // Своя причёска вместо расовой, с дополнительной частью; глаза от расы.
    assert_eq!(a.head.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["коса.nif", "пробор.nif", "глаза.nif"]);
    assert_eq!((a.hair, a.skin), (Some([1.0, 0.0, 0.2]), Some([0.5, 0.25, 1.0])));
    assert_eq!(a.notes.len(), 2, "{:?}", a.notes);
    assert!(a.notes[0].contains("AnyHat") && a.notes[1].contains("Coat2"), "{:?}", a.notes);

    // Шаблон отдаёт черты: пол, расу, вес и лицо; тело с набором текстур кожи.
    let b = at(&s, "Double");
    assert_eq!((b.female, b.weight, b.face == a.face), (false, 0.75, true));
    assert_eq!(paths(&b), [("тело_1.nif".into(), 0x8), ("руки_1.nif".into(), 0x104)]);
    assert_eq!(b.parts[0].skin.as_ref().unwrap()[..2], ["кожа.dds".to_string(), "кожа_n.dds".to_string()]);

    // Раса без своих моделей одевается как родственная; женской модели нет — берётся мужская; FaceGen расе не положен.
    let c = at(&s, "Vampire");
    assert_eq!((c.skeleton.as_str(), c.face.as_str(), c.head.len()), ("actors\\f\\skeleton_female.nif", "", 0));
    assert_eq!(c.parts.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["руки_1.nif", "платье_1.nif", "сапоги.nif", "капюшон.nif"]);

    // Замкнутый шаблон не вешает программу.
    assert!(look(&s, s.resolve("Loop").unwrap()).is_none());
    assert!(look(&s, s.resolve("Coat").unwrap()).is_none());
    // Правка сразу меняет вид.
    let k = s.resolve("Bjorn").unwrap();
    s.edit(k, &[EOp::Set("Weight".into(), EVal::Val(Val::F32(20.0)))]).unwrap();
    assert_eq!(at(&s, "Bjorn").weight, 0.2);
}

#[test]
fn water_look_is_read_from_its_record() {
    use fk_core::water::water;
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("Skyrim.esm"), plugin(F_ESM, &[], &[])).unwrap();
    let mut s = Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let k = s.create(*b"WATR", "River").unwrap();
    let f = |p: &str, v: f32| set(&format!("Data.{p}"), Val::F32(v));
    s.edit(k, &[
        set("Opacity", Val::Int(60)), set("LayerTwo", Val::Str("вода_n.dds".into())), set("Data.ColorProperties.DeepColor", Val::Bytes(vec![255, 0, 51, 0])),
        f("WaterPropertiesFresnelAmount", 0.25), f("NoisePropertiesWindSpeed.LayerThree", 1.5), f("NoisePropertiesUVScale.LayerOne", 640.0),
    ]).unwrap();
    let w = water(&s, k).unwrap();
    assert_eq!((w.opacity, w.deep, w.fresnel, w.speed[2], w.scale[0]), (0.6, [1.0, 0.0, 0.2], 0.25, 1.5, 640.0));
    assert_eq!(w.textures, ["", "вода_n.dds", ""]);
    // Нетронутое поле — значение по умолчанию из схемы; не вода — ничего.
    assert_eq!(w.sun_power, 50.0);
    let x = s.create(*b"MISC", "Thing").unwrap();
    assert!(water(&s, x).is_none());
}

#[test]
fn a_new_race_works_like_its_basis_but_is_clean() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let id = |v: u32| u(v);
    let mut data = vec![0u8; 164];
    data[0..2].copy_from_slice(&[6, 10]);
    data[16..20].copy_from_slice(&1.03f32.to_le_bytes());
    let base = rec(b"RACE", 0x800, &[
        Sub::new(b"EDID", z("NordLike")), Sub::new(b"FULL", z("Норд")), Sub::new(b"DESC", z("Описание норда")),
        Sub::new(b"SPCT", u(1)), Sub::new(b"SPLO", id(0x805)),
        Sub::new(b"WNAM", id(0x806)), Sub::new(b"DATA", data),
        Sub::new(b"MNAM", vec![]), Sub::new(b"ANAM", z("Actors\\Character\\skeleton.nif")),
    ]);
    let recs = [
        group(b"FLST", &[rec(b"FLST", 0x801, &[Sub::new(b"EDID", z("HeadRaces")), Sub::new(b"LNAM", id(0x800))]), rec(b"FLST", 0x802, &[Sub::new(b"EDID", z("Unrelated")), Sub::new(b"LNAM", id(0x800))])]),
        group(b"HDPT", &[rec(b"HDPT", 0x803, &[Sub::new(b"EDID", z("Hair")), Sub::new(b"RNAM", id(0x801))])]),
        group(b"RACE", &[base]),
        group(b"SPEL", &[rec(b"SPEL", 0x805, &[Sub::new(b"EDID", z("Resist"))])]),
        group(b"ARMO", &[rec(b"ARMO", 0x806, &[Sub::new(b"EDID", z("Skin"))])]),
        group(b"ARMA", &[rec(b"ARMA", 0x807, &[Sub::new(b"EDID", z("Torso")), Sub::new(b"RNAM", id(0x800))])]),
    ];
    std::fs::write(d.join("Base.esm"), plugin(1, &[], &recs)).unwrap();
    let mut s = Session::load(d, &order(&["Base.esm"]), ActiveSpec::New { name: "New.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let nord = s.resolve("NordLike").unwrap();
    assert_eq!(s.head_lists(nord), [s.resolve("HeadRaces").unwrap()], "посторонний список не трогаем");
    let (k, n) = s.create_race("MyRace", nord, fk_core::race::RaceWith { heads: true }).unwrap();
    assert_eq!(n, 1);
    let look = |s: &Session| {
        let r = &s.active.records[&k];
        r.subs().unwrap()
    };
    let v = look(&s);
    let one = |v: &[Sub], g: &[u8; 4]| v.iter().find(|x| x.sig == *g).map(|x| x.data.clone());
    assert_eq!(one(&v, b"FULL").unwrap(), z("MyRace"));
    assert_eq!(one(&v, b"DESC").unwrap(), z(""));
    assert!(one(&v, b"SPLO").is_none() && one(&v, b"SPCT").is_none(), "чужие способности не берём");
    let dt = one(&v, b"DATA").unwrap();
    assert_eq!((dt[0], dt[1], f32::from_le_bytes(dt[16..20].try_into().unwrap())), (0xFF, 0, 1.03));
    assert_eq!(one(&v, b"ANAM").unwrap(), z("Actors\\Character\\skeleton.nif"));
    let form = |s: &Session, d: Vec<u8>| s.global(s.active.idx, u32::from_le_bytes(d.try_into().unwrap())).unwrap();
    assert_eq!(form(&s, one(&v, b"RNAM").unwrap()), nord, "броня основы подходит");
    assert_eq!(form(&s, one(&v, b"NAM8").unwrap()), nord, "и морфы лица");
    // Порядок полей — как в схеме: запись разбирается без остатка.
    assert!(s.validate().iter().all(|i| i.key != Some(k) || i.sev != Severity::Error), "{:?}", s.validate().iter().map(|i| &i.text).collect::<Vec<_>>());
    s.save(&d.join("backups"), false).unwrap();
    assert!(s.head_lists(k).len() == 1 && s.armour_race(k) == nord);
    s.undo();
    assert!(!s.exists(k) && s.active.records.is_empty(), "одна отмена убирает и расу, и списки");
    let e = s.create(*b"RACE", "EmptyRace").unwrap();
    let r = s.active.records[&e].subs().unwrap();
    assert_eq!(one(&r, b"DATA").unwrap()[16..20], 1f32.to_le_bytes());
}

/// Шаблон пакета: `Travel` к месту и `Wait` внутри последовательности.
fn template(id: u32, edid: &str) -> Rec {
    let step = |kind: &str, kids: Option<u32>, name: Option<&str>, uses: &[u8]| {
        let mut v = vec![Sub::new(b"ANAM", z(kind)), Sub::new(b"CITC", u(0))];
        v.extend(kids.map(|n| Sub::new(b"PRCB", [u(n), u(0)].concat())));
        v.extend(name.iter().flat_map(|n| [Sub::new(b"PNAM", z(n)), Sub::new(b"FNAM", u(0))]));
        v.extend(uses.iter().map(|i| Sub::new(b"PKC2", vec![*i])));
        v
    };
    let value = |kind: &str, d: Sub| vec![Sub::new(b"ANAM", z(kind)), d];
    let name = |i: u8, n: &str| vec![Sub::new(b"UNAM", vec![i]), Sub::new(b"BNAM", z(n)), Sub::new(b"PNAM", u(1))];
    let mark = |m: &[u8; 4]| vec![Sub::new(m, vec![]), Sub::new(b"INAM", u(0)), Sub::new(b"PDTO", vec![0; 8])];
    let mut pkdt = vec![0u8; 12];
    pkdt[4] = 19;
    let subs = [
        vec![Sub::new(b"EDID", z(edid)), Sub::new(b"PKDT", pkdt), Sub::new(b"PSDT", vec![0; 12]), Sub::new(b"PKCU", [u(2), u(0), u(1)].concat())],
        value("Location", Sub::new(b"PLDT", vec![0; 12])), value("Float", Sub::new(b"CNAM", 5f32.to_le_bytes().to_vec())),
        vec![Sub::new(b"UNAM", vec![0]), Sub::new(b"UNAM", vec![1]), Sub::new(b"XNAM", vec![2])],
        step("Sequence", Some(2), None, &[]), step("Procedure", None, Some("Travel"), &[0]), step("Procedure", None, Some("Wait"), &[1]),
        name(0, "Place to Travel"), name(1, "Wait Time"), mark(b"POBA"), mark(b"POEA"), mark(b"POCA"),
    ].concat();
    rec(b"PACK", id, &subs)
}

#[test]
fn the_procedure_tree_is_rebuilt_step_by_step() {
    use fk_core::procs::Tweak as T;
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    std::fs::write(d.join("Base.esm"), plugin(1, &[], &[group(b"PACK", &[template(0x800, "TravelAndWait"), template(0x801, "Other")])])).unwrap();
    let mut s = Session::load(d, &order(&["Base.esm"]), ActiveSpec::New { name: "New.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let k = s.resolve("TravelAndWait").unwrap();
    assert!(s.pack_round_trip(k).unwrap());
    let show = |s: &Session| s.steps(k).unwrap().iter().map(|x| format!("{}{}", "-".repeat(x.deep), x.branch.clone().unwrap_or(x.proc.clone()))).collect::<Vec<_>>().join(" ");
    assert_eq!(show(&s), "Sequence -Travel -Wait");
    assert_eq!(s.known_procs().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Travel", "Wait"]);
    let r = s.tweak(k, &T::Branch(Some(0), "Random".into())).unwrap();
    assert_eq!((r, show(&s).as_str()), (3, "Sequence -Travel -Wait -Random"));
    // Новая процедура приносит с собой своё входное значение под новым номером.
    let p = s.tweak(k, &T::Proc(Some(r), "Travel".into())).unwrap();
    assert_eq!((p, show(&s).as_str()), (4, "Sequence -Travel -Wait -Random --Travel"));
    let (steps, inputs) = (s.steps(k).unwrap(), s.pack_inputs(k));
    assert_eq!((steps[p].inputs.clone(), steps[1].inputs.clone(), inputs.len()), (vec![2], vec![0], 3));
    assert_eq!((inputs[2].name.as_str(), inputs[2].kind.as_str(), inputs[2].public), ("Place to Travel", "Location", true));
    s.tweak(k, &T::Use(p, 0, 0)).unwrap();
    assert_eq!(s.steps(k).unwrap()[p].inputs, [0]);
    assert!(s.tweak(k, &T::Use(p, 0, 9)).is_err() && s.tweak(k, &T::Proc(Some(p), "Wait".into())).is_err() && s.tweak(k, &T::Proc(None, "Dance".into())).is_err());
    // Перестановка: Wait в случайную ветвь первым, потом вся ветвь — в начало.
    assert_eq!(s.tweak(k, &T::Move(2, Some(3), 0)).unwrap(), 3);
    assert_eq!(show(&s), "Sequence -Travel -Random --Wait --Travel");
    assert_eq!(s.tweak(k, &T::Move(2, Some(0), 0)).unwrap(), 1);
    assert_eq!(show(&s), "Sequence -Random --Wait --Travel -Travel");
    assert!(s.tweak(k, &T::Move(0, Some(1), 0)).is_err(), "ветвь внутрь самой себя");
    s.tweak(k, &T::Wrap(4, "Stacked".into())).unwrap();
    s.tweak(k, &T::Kind(1, "Simultaneous".into())).unwrap();
    s.tweak(k, &T::Repeat(1, true)).unwrap();
    s.tweak(k, &T::WaitAll(1, true)).unwrap();
    s.tweak(k, &T::Ends(5, true)).unwrap();
    assert_eq!(show(&s), "Sequence -Simultaneous --Wait --Travel -Stacked --Travel");
    let v = s.steps(k).unwrap();
    assert!(v[1].repeat && v[1].wait_all && v[5].ends && !v[3].ends && v[0].kids == [1, 4] && v[5].parent == Some(4));
    // Запись по-прежнему разбирается по схеме и переживает сохранение.
    assert!(!s.decode_winner(k).unwrap().1.opaque);
    assert_eq!(get(&s, k, "Counter.DataInputCount"), "3");
    let was = s.steps(k).unwrap();
    s.save(&d.join("backups"), false).unwrap();
    let mut s = Session::load(d, &order(&["Base.esm", "New.esp"]), ActiveSpec::Existing("New.esp".into()), "russian").unwrap();
    assert_eq!(s.steps(k).unwrap(), was);
    s.tweak(k, &T::Remove(1)).unwrap();
    assert_eq!(show(&s), "Sequence -Stacked --Travel");
}

#[test]
fn a_perk_gets_activation_choices_with_their_own_code() {
    use fk_core::fragments::Slot;
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let k = s.create(*b"PERK", "Choices").unwrap();
    let steps = s.history().count();
    assert_eq!((s.add_choice(k, "Осмотреть").unwrap(), s.add_choice(k, "Обыскать").unwrap()), (0, 1));
    assert_eq!(s.history().count(), steps + 2);
    let script = s.fragment_script(k).unwrap();
    assert!(script.starts_with("PRKF_Choices_"), "{script}");
    s.set_fragment(k, Slot::Perk(1), &script, Some("Fragment_0")).unwrap();
    let c = s.choices(k);
    assert_eq!(c.iter().map(|c| (c.effect, c.label.as_str(), c.fragment, c.now, c.replace)).collect::<Vec<_>>(), [(0, "Осмотреть", 0, false, false), (1, "Обыскать", 1, false, false)]);
    s.edit(k, &[set("Effects[0].ScriptFlags.Flags", Val::Int(3))]).unwrap();
    assert!(s.choices(k)[0].now && s.choices(k)[0].replace);
    // Эффект, созданный вручную, получает номер ноль и делит код с первым; разделить можно одной кнопкой.
    s.edit(k, &[set("Effects[1].ScriptFlags.FragmentIndex", Val::Int(0))]).unwrap();
    assert_eq!(s.split_choice(k, 1).unwrap(), 2);
    assert_eq!(get(&s, k, "Effects[1].Effect.EntryPoint"), "Activate");
    assert!(!s.decode_winner(k).unwrap().1.opaque && s.validate().iter().all(|i| i.sev != Severity::Error));
    s.save(&d.join("backups"), false).unwrap();
    let r = reopen(&d);
    assert_eq!((r.choices(k), r.fragments(k).unwrap()), (s.choices(k), s.fragments(k).unwrap()));
}

#[test]
fn alias_groups_copy_rename_and_keep_script_props() {
    use fk_core::fragments::Slot;
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let q = s.create(*b"QUST", "Slots").unwrap();
    let steps = s.history().count();
    let ids = s.new_alias_group(q, "group".into(), false, &["Slot00".into(), "Slot01".into(), "Slot02".into()]).unwrap();
    assert_eq!(ids.len(), 3);
    assert_eq!(s.history().count(), steps + 1);
    assert_eq!(s.aliases(q).iter().map(|a| a.1.as_str()).collect::<Vec<_>>(), ["Slot00", "Slot01", "Slot02"]);
    // Поля и скрипты алиаса копируются новому участнику.
    s.edit(q, &[EOp::Add("ReferenceAlias[0].Keywords".into()), EOp::Set("ReferenceAlias[0].Keywords[0]".into(), EVal::Form(Some(s.resolve("LibKeyword").unwrap())))]).unwrap();
    s.add_alias_scripts(q, ids[0]).unwrap();
    s.edit(q, &[EOp::AddScript("Scripts.AliasScripts[1].Scripts".into(), "MyAlias".into())]).unwrap();
    let more = s.alias_group_edit(q, "more".into(), &[], &[], &[(ids[0], "Slot03".into())]).unwrap();
    assert_eq!(s.aliases(q).len(), 4);
    assert_eq!(get(&s, q, "ReferenceAlias[3].AliasName"), "Slot03");
    assert_eq!(get(&s, q, "ReferenceAlias[3].Keywords[0]"), "LibKeyword [KYWD:01000801]");
    let (_pl, dec) = s.decode_winner(q).unwrap();
    let vm = find(&dec.nodes, "Scripts").unwrap();
    let n = vm.children.iter().filter(|c| c.key == "AliasScripts" && matches!(c.children[1].val(), Some(Val::Int(i)) if *i == more[0])).count();
    assert_eq!(n, 1);
    assert!(vm.children.iter().any(|c| c.key == "AliasScripts" && matches!(c.children[1].val(), Some(Val::Int(i)) if *i == more[0]) && c.children.iter().any(|s| s.key == "Scripts" && s.children.iter().any(|x| x.key == "Script" && x.label == "MyAlias"))));
    // Переименование группы не меняет AliasID и сохраняет старое свойство Alias_ в VMAD.
    s.set_fragment(q, Slot::Stage(10, 0), "QF_Slots", Some("Fragment_0")).unwrap_or_else(|e| panic!("{e:#}"));
    s.edit(q, &[EOp::Add("ReferenceAlias[1].Keywords".into()), EOp::Set("ReferenceAlias[1].Keywords[0]".into(), EVal::Form(Some(s.resolve("LibKeyword").unwrap())))]).unwrap();
    let names: Vec<(i64, String)> = s.aliases(q).into_iter().enumerate().map(|(i, (id, _, _))| (id, format!("Seat{i:02}"))).collect();
    let old_ids: Vec<i64> = s.aliases(q).iter().map(|a| a.0).collect();
    s.alias_group_edit(q, "rename".into(), &names, &[], &[]).unwrap();
    assert_eq!(s.aliases(q).iter().map(|a| (a.0, a.1.clone())).collect::<Vec<_>>(), old_ids.iter().copied().zip(names.iter().map(|x| x.1.clone())).collect::<Vec<_>>());
    let props = s.alias_prop_names(q);
    assert!(props.iter().any(|(_, n)| n == "Alias_Slot00"), "{props:?}");
    assert!(!props.iter().any(|(_, n)| n == "Alias_Seat00"), "{props:?}");
    // Добавление ещё одного фрагмента после переименования не создаёт свойств под новыми именами.
    s.set_fragment(q, Slot::Stage(20, 0), "QF_Slots", Some("Fragment_1")).unwrap();
    let props = s.alias_prop_names(q);
    assert!(!props.iter().any(|(_, n)| n.starts_with("Alias_Seat")), "{props:?}");
    assert_eq!(props.iter().filter(|(_, n)| n.starts_with("Alias_Slot")).count(), 4);
    // Удаление последнего алиаса группы не трогает остальные номера.
    let ids: Vec<i64> = s.aliases(q).iter().map(|a| a.0).collect();
    s.alias_group_edit(q, "cut".into(), &[], &[ids[3]], &[]).unwrap();
    assert_eq!(s.aliases(q).iter().map(|a| a.0).collect::<Vec<_>>(), ids[..3].to_vec());
}

#[test]
fn alias_group_removes_optional_field_missing_on_a_member() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let q = s.create(*b"QUST", "Slots").unwrap();
    s.new_alias_group(q, "group".into(), false, &["Slot00".into(), "Slot01".into()]).unwrap();
    // Поле «Типы голосов» (VTCK) есть только у первого участника: правка группы не должна падать на втором.
    s.edit(q, &[EOp::Add("ReferenceAlias[0].VoiceTypes".into())]).unwrap();
    let steps = s.history().count();
    let ops = [EOp::Remove("ReferenceAlias[0].VoiceTypes".into()), EOp::Remove("ReferenceAlias[1].VoiceTypes".into())];
    s.edit(q, &ops).unwrap();
    assert_eq!(s.history().count(), steps + 1);
    assert!(matches!(find(&s.decode_winner(q).unwrap().1.nodes, "ReferenceAlias[0].VoiceTypes").map(|n| &n.kind), Some(fk_core::tree::Kind::Missing(_))));
    // Повторное удаление уже отсутствующего необязательного поля — не ошибка.
    s.edit(q, &ops).unwrap();
}

#[test]
fn alias_scripts_copy_reads_counter_before_any_alias_block() {
    let (_t, d) = world();
    let mut s = open_new(&d, false);
    let q = s.create(*b"QUST", "Slots").unwrap();
    // Алиас вне группы со скриптами идёт в VMAD раньше шаблона группы.
    s.edit(q, &[EOp::Add("ReferenceAlias".into()), EOp::Set("ReferenceAlias[0].AliasName".into(), EVal::Val(Val::Str("Other00".into())))]).unwrap();
    s.new_alias_group(q, "group".into(), false, &["Slot00".into(), "Slot01".into()]).unwrap();
    let aliases = s.aliases(q);
    let (other, slot0) = (aliases.iter().find(|a| a.1 == "Other00").unwrap().0, aliases.iter().find(|a| a.1 == "Slot00").unwrap().0);
    s.add_alias_scripts_many(q, &[other, slot0]).unwrap();
    s.edit(q, &[EOp::AddScript("Scripts.AliasScripts[1].Scripts".into(), "OtherScript".into()), EOp::AddScript("Scripts.AliasScripts[2].Scripts".into(), "MyAlias".into())]).unwrap();
    assert!(!s.decode_winner(q).unwrap().1.opaque);
    let added = s.alias_group_edit(q, "more".into(), &[], &[], &[(slot0, "Slot02".into())]).unwrap();
    assert_eq!(added.len(), 1);
    let (_pl, dec) = s.decode_winner(q).unwrap();
    assert!(!dec.opaque, "VMAD после копирования алиаса не должен становиться нераспознанным");
    let vm = find(&dec.nodes, "Scripts").unwrap();
    let blocks: Vec<_> = vm.children.iter().filter(|c| c.key == "AliasScripts").collect();
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    let script_on = |id: i64, name: &str| blocks.iter().any(|c| matches!(c.children[1].val(), Some(Val::Int(i)) if *i == id) && c.children.iter().any(|s| s.key == "Scripts" && s.children.iter().any(|x| x.key == "Script" && x.label == name)));
    assert!(script_on(other, "OtherScript"));
    assert!(script_on(slot0, "MyAlias"));
    assert!(script_on(added[0], "MyAlias"));
    assert!(s.fragments(q).is_ok());
}
