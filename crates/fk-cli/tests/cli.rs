//! Команды запускаются настоящей программой на маленьком моде.
#[path = "../../fk-model/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;
use fk_core::bsa::Bsa;
use fk_core::place::Site;
use fk_core::session::*;
use fk_core::tree::Val;
use fk_core::world::Spot;
use std::path::Path;
use std::process::Command;

/// Код выхода и всё напечатанное.
fn run(home: &Path, a: &[&str]) -> (i32, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_forgekit-cli"));
    for v in ["XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA", "HOME"] { c.env(v, home); }
    let o = c.args(a).args(["--lang", "ru"]).output().unwrap();
    (o.status.code().unwrap(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}
fn text(p: &str, t: &str) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Str(t.into()))) }

#[test]
fn a_mod_is_built_without_the_window() {
    let t = tempfile::tempdir().unwrap();
    let (home, d) = (t.path().join("home"), t.path().join("Data"));
    for x in [&home, &d.join("meshes")] { std::fs::create_dir_all(x).unwrap(); }
    std::fs::write(d.join("meshes/slab.nif"), common::slab()).unwrap();
    let mut s = Session::load(&d, &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
    let slab = s.create(*b"STAT", "Slab").unwrap();
    s.edit(slab, &[EOp::Add("Model".into()), text("Model", "slab.nif")]).unwrap();
    let room = s.create_cell("Room").unwrap();
    let r = s.place(slab, Site::Cell(room), Spot::default()).unwrap();
    let q = s.create(*b"QUST", "Start").unwrap();
    s.edit(q, &[EOp::Set("General.Flags".into(), EVal::Val(Val::Int(1)))]).unwrap();
    // Номер за пределами лёгкого плагина: команде будет что ужимать.
    s.renumber(&[(slab, 0x5000)]).unwrap();
    s.save(&home.join("b"), false).unwrap();
    let _ = r;
    let data = d.to_str().unwrap();
    let ok = |a: &[&str]| { let r = run(&home, a); assert_eq!(r.0, 0, "{a:?}: {}", r.1); r.1 };

    assert!(run(&home, &[]).1.contains("forgekit") || run(&home, &[]).1.contains("ForgeKit"));
    assert_eq!(run(&home, &["nonsense", data, "My.esp"]).0, 2);
    assert_eq!(run(&home, &["check", data, "Other.esp"]).0, 2, "нет такого плагина");
    assert_eq!(run(&home, &["report", data, "My.esp", "missing", "--oops"]).0, 2, "незнакомый ключ");
    ok(&["verify", data]);
    assert!(ok(&["check", data, "My.esp"]).contains("ошибок 0"));
    let r = ok(&["report", data, "My.esp", "missing"]);
    assert!(r.contains("textures\\lod\\wall.dds") && r.contains("Строк: 2"), "{r}");
    let out = t.path().join("sizes.txt");
    ok(&["report", data, "My.esp", "sizes", "--out", out.to_str().unwrap()]);
    assert!(std::fs::read_to_string(&out).unwrap().contains("meshes\\slab.nif\t"));

    std::fs::remove_file(d.join("Seq/My.seq")).unwrap();
    ok(&["seq", data, "My.esp"]);
    assert_eq!(std::fs::read(d.join("Seq/My.seq")).unwrap().len(), 4);
    let tables = t.path().join("tables");
    ok(&["texts", data, "My.esp", tables.to_str().unwrap(), "stages", "Cells"]);
    assert_eq!(std::fs::read_dir(&tables).unwrap().count(), 2);
    ok(&["faces", data, "My.esp"]);

    ok(&["pack", data, "My.esp", "--one"]);
    // В архиве файлы идут по свёртке имени, а не по алфавиту.
    let mut names: Vec<String> = Bsa::open(&d.join("My.bsa")).unwrap().names().map(String::from).collect();
    names.sort();
    assert_eq!(names, ["meshes\\slab.nif", "seq\\my.seq"]);

    // Лёгкий плагин: номер ужат, объект по-прежнему стоит на своей статике, прежний файл в копиях.
    assert!(ok(&["esl", data, "My.esp"]).contains("сменили номер 1"));
    let s = Session::load(&d, &["My.esp".into()], ActiveSpec::Existing("My.esp".into()), "english").unwrap();
    let slab = s.resolve("Slab").unwrap();
    assert!(is_light("My.esp", s.active.header.h.flags) && key_id(slab) <= 0xFFF);
    assert_eq!(s.placed_in(s.resolve("Room").unwrap())[0].base, Some(slab));
    // Второй плагин держится за номера первого: молча их менять нельзя.
    let mut b = Session::load(&d, &["My.esp".into()], ActiveSpec::New { name: "Patch.esp".into(), light: false, version: 1.7 }, "english").unwrap();
    let k = b.resolve("Slab").unwrap();
    b.edit(k, &[text("Model", "other.nif")]).unwrap();
    b.save(&home.join("b"), false).unwrap();
    let mut s = Session::load(&d, &["My.esp".into()], ActiveSpec::Existing("My.esp".into()), "english").unwrap();
    s.set_meta("", "", false).unwrap();
    let k = s.resolve("Slab").unwrap();
    s.renumber(&[(k, 0x6000)]).unwrap();
    s.save(&home.join("b"), false).unwrap();
    let r = run(&home, &["esl", data, "My.esp"]);
    assert!(r.0 == 2 && r.1.contains("Patch.esp"), "{r:?}");
}
