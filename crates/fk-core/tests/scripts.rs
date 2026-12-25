//! Скрипты на записях целиком: заполнение свойств, использование, переименование, сборка многих сразу.
use fk_core::fragments::Slot;
use fk_core::pex::Library;
use fk_core::scripts::*;
use fk_core::session::*;
use fk_core::tree::{find, Val};
use std::sync::Arc;

const BASE: &[(&str, &str)] = &[
    ("Form", "ScriptName Form Hidden\n"), ("Keyword", "ScriptName Keyword extends Form Hidden\n"), ("Quest", "ScriptName Quest extends Form Hidden\n"), ("ObjectReference", "ScriptName ObjectReference extends Form Hidden\n"),
    ("Actor", "ScriptName Actor extends ObjectReference Hidden\n"), ("Faction", "ScriptName Faction extends Form Hidden\n"), ("Alias", "ScriptName Alias Hidden\n"), ("ReferenceAlias", "ScriptName ReferenceAlias extends Alias Hidden\n"),
    ("MyQuest", "ScriptName MyQuest extends Quest\nKeyword Property TheWord Auto\nFaction Property TheWord2 Auto\nReferenceAlias Property Alias_Hero Auto\nActor Property HeroRef Auto\nInt Property Count = 3 Auto\nOther Property Friend Auto\nKeyword Property Nothing Auto\nFunction Go()\n  Other.Hi()\nEndFunction\n"),
    ("Other", "ScriptName Other extends Quest\nFunction Hi() global\nEndFunction\n"),
];
fn data() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Source/Scripts");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::create_dir_all(t.path().join("Scripts")).unwrap();
    BASE.iter().for_each(|(n, x)| std::fs::write(d.join(format!("{n}.psc")), x).unwrap());
    t
}
fn build(t: &tempfile::TempDir, names: &[&str]) -> Vec<Built> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let v = build_all(t.path(), None, &[], &names, &|| true);
    v.iter().filter_map(|b| Some((b.name.clone(), b.pex.clone()?))).for_each(|(n, p)| std::fs::write(t.path().join(format!("Scripts/{n}.pex")), p).unwrap());
    v
}
fn script_names(s: &Session, k: Key) -> Vec<String> {
    let (_, d) = s.decode_winner(k).unwrap();
    find(&d.nodes, "Scripts").unwrap().children.iter().filter(|c| c.key == "Script").map(|c| c.label.to_string()).collect()
}

#[test]
fn many_scripts_build_at_once() {
    let t = data();
    assert_eq!(stale(t.path()).len(), BASE.len());
    let all: Vec<&str> = BASE.iter().map(|b| b.0).collect();
    let v = build(&t, &all);
    assert_eq!(v.len(), BASE.len());
    assert!(v.iter().all(|b| b.pex.is_some()), "{:?}", v.iter().map(|b| (&b.name, &b.diags)).collect::<Vec<_>>());
    assert!(stale(t.path()).is_empty());
    std::fs::write(t.path().join("Source/Scripts/Bad.psc"), "ScriptName Bad\nInt x = \"a\" +\n").unwrap();
    let v = build_all(t.path(), None, &[], &["Bad".into(), "Нет".into()], &|| true);
    assert!(v.iter().all(|b| b.pex.is_none() && !b.diags.is_empty()));
    assert_eq!(stale(t.path()), ["Bad"]);
    // Правка в редакторе важнее файла; остановка прекращает работу.
    let v = build_all(t.path(), None, &[("Bad".into(), "ScriptName Bad\n".into())], &["Bad".into()], &|| true);
    assert!(v[0].pex.is_some());
    assert!(build_all(t.path(), None, &[], &["Other".into()], &|| false).is_empty());
}

#[test]
fn properties_are_filled_by_name_and_type() {
    let t = data();
    build(&t, &BASE.iter().map(|b| b.0).collect::<Vec<_>>());
    let lib = Arc::new(Library::scan(t.path()));
    let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Fill.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let word = s.create(*b"KYWD", "TheWord").unwrap();
    // Имя совпало, а тип другой: подставлять нельзя.
    s.create(*b"KYWD", "TheWord2").unwrap();
    let friend = s.create(*b"QUST", "Friend").unwrap();
    let q = s.create(*b"QUST", "FillQuest").unwrap();
    s.edit(q, &[EOp::Add("ReferenceAlias".into()), EOp::Set("ReferenceAlias[0].AliasID".into(), EVal::Val(Val::Int(7))), EOp::Set("ReferenceAlias[0].AliasName".into(), EVal::Val(Val::Str("Hero".into())))]).unwrap();
    s.edit(q, &[EOp::AddScript("Scripts".into(), "MyQuest".into())]).unwrap();
    s.edit(q, &[EOp::AddProp("Scripts.Script[0]".into(), "TheWord".into(), 1)]).unwrap();
    let f = s.fills(q, &lib, &[]);
    let mut got: Vec<(&str, Key, i64)> = f.iter().map(|f| (f.prop.name.as_str(), f.form, f.alias)).collect();
    got.sort();
    assert_eq!(got, [("Alias_Hero", q, 7), ("Friend", friend, -1), ("TheWord", word, -1)]);
    assert_eq!(s.fill(q, &f).unwrap(), 3);
    let at = |s: &Session, n: &str| { let (p, d) = s.decode_winner(q).unwrap(); let n = find(&d.nodes, "Scripts.Script[0]").unwrap().children.iter().find(|c| c.label == n).unwrap().clone(); let form = if let Some(Val::Form(f)) = n.children.iter().find(|c| c.key == "Form").unwrap().val() { s.global(p, *f) } else { None }; (form, n.children.iter().find(|c| c.key == "Alias").and_then(|c| c.val().cloned())) };
    assert_eq!(at(&s, "TheWord").0, Some(word));
    assert_eq!(at(&s, "Alias_Hero"), (Some(q), Some(Val::Int(7))));
    // Второй раз заполнять нечего, и всё отменяется одним шагом.
    assert!(s.fills(q, &lib, &[]).is_empty());
    s.undo();
    assert_eq!(s.fills(q, &lib, &[]).len(), 3);
}

#[test]
fn script_is_found_and_renamed_everywhere() {
    let t = data();
    let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Name.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let a = s.create(*b"ACTI", "Lever").unwrap();
    s.edit(a, &[EOp::AddScript("Scripts".into(), "Other".into())]).unwrap();
    s.edit(a, &[EOp::AddScript("Scripts".into(), "MyQuest".into()), EOp::AddProp("Scripts.Script[1]".into(), "Text".into(), 2), EOp::Set("Scripts.Script[1].Property[0]".into(), EVal::Val(Val::Str("Other".into())))]).unwrap();
    let q = s.create(*b"QUST", "NameQuest").unwrap();
    s.edit(q, &[EOp::Add("Stages".into()), EOp::Add("Stages[0].LogEntries".into())]).unwrap();
    s.set_fragment(q, Slot::Stage(0, 0), "Other", Some("Fragment_0")).unwrap();
    let u = s.script_users("other");
    assert_eq!(u.iter().map(|x| x.0).collect::<Vec<_>>(), { let mut v = vec![a, q]; v.sort(); v });
    let before = s.build().unwrap();
    assert_eq!(s.rename_script("Other", "Renamed_Script").unwrap(), 2);
    assert_eq!(script_names(&s, a), ["Renamed_Script", "MyQuest"]);
    // Строка в свойстве с тем же словом — не имя скрипта.
    let (_, d) = s.decode_winner(a).unwrap();
    assert_eq!(find(&d.nodes, "Scripts.Script[1].Property[0]").unwrap().val(), Some(&Val::Str("Other".into())));
    assert_eq!(s.fragment_script(q).unwrap(), "Renamed_Script");
    assert_eq!(s.fragments(q).unwrap()[0].func, "Fragment_0");
    assert!(s.script_users("Other").is_empty());
    assert_eq!(s.own_scripts(), ["MyQuest", "Renamed_Script"]);
    s.undo();
    assert_eq!(s.build().unwrap(), before);
    assert!(s.rename_script("Other", "плохое имя").is_err());
    assert_eq!(mentions(&[t.path().join("Source/Scripts")], "Other").iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>(), ["MyQuest"]);
}

#[test]
fn scripts_of_other_mods_are_told_from_own() {
    let t = data();
    let put = |n: &str, s: &[&str]| fk_core::bsa::write(&t.path().join(n), &s.iter().map(|x| (format!("scripts\\{x}.pex"), fk_core::bsa::From::Bytes(vec![1]))).collect::<Vec<_>>(), true, &|_| true).unwrap();
    put("Skyrim - Misc.bsa", &["actor", "quest"]);
    put("Fill.bsa", &["myquest"]);
    std::fs::write(t.path().join("Scripts/Actor.pex"), b"x").unwrap();
    let l = Library::scan(t.path());
    assert!(l.foreign("actor", "Fill.esp") && l.foreign("quest", "Fill.esp"), "отдельный файл рядом ничего не меняет");
    assert!(!l.foreign("myquest", "Fill.esp") && l.foreign("myquest", "Other.esp") && !l.foreign("nothing", "Fill.esp"));
}
