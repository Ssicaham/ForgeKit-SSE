//! Отчёты по файлам на маленьком моде: чего нет, сколько весит, что лежит зря, что устарело.
#[allow(dead_code)]
mod common;
use fk_core::bsa::{self, From};
use fk_core::place::Site;
use fk_core::reports::Scope;
use fk_core::session::*;
use fk_core::tree::Val;
use fk_core::world::Spot;
use fk_model::assets::Assets;
use fk_model::census;
use fk_model::modt::{self, Info};

fn text(p: &str, t: &str) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Str(t.into()))) }

#[test]
fn files_of_a_mod_are_counted() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    std::fs::create_dir_all(d.join("meshes")).unwrap();
    std::fs::create_dir_all(d.join("textures/lod")).unwrap();
    std::fs::write(d.join("meshes/slab.nif"), common::slab()).unwrap();
    std::fs::write(d.join("meshes/bad.nif"), &common::slab()[..200]).unwrap();
    std::fs::write(d.join("textures/lod/wall.dds"), vec![0; 4096]).unwrap();
    let mut s = Session::load(d, &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let mut stat = |n: &str, m: &str| { let k = s.create(*b"STAT", n).unwrap(); s.edit(k, &[EOp::Add("Model".into()), text("Model", m)]).unwrap(); k };
    let (good, _bad, _lost) = (stat("Good", "Slab.nif"), stat("Bad", "bad.nif"), stat("Lost", "nothere.nif"));
    let a = Assets::open(d, &[]);
    let r = census::missing(&s, &a, Scope::Mine);
    let rows: Vec<(&str, &str)> = r.lines.iter().map(|l| (l.cells[0].as_str(), l.cells[1].as_str())).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.contains(&("meshes\\nothere.nif", "файла нет")) && rows.contains(&("textures\\lod\\wall_n.dds", "текстуры нет")) && rows.iter().any(|x| x.0 == "meshes\\bad.nif"));

    // Нагрузка и размеры: плита из двух треугольников стоит дважды.
    let room = s.create_cell("Room").unwrap();
    for x in [0.0, 500.0] { s.place(good, Site::Cell(room), Spot { pos: [x, 0.0, 0.0], ..Default::default() }).unwrap(); }
    let r = census::load(&s, &a, &[room]);
    assert_eq!(r.lines[0].cells[2..].iter().map(|c| c.as_str()).collect::<Vec<_>>(), ["2", "4", "2", "0", "4"]);
    let r = census::sizes(&s, &a, Scope::Mine);
    assert_eq!((r.lines.len(), r.lines[0].cells[2].as_str(), r.lines[0].cells[7].as_str()), (1, "2", "2"), "{r:?}");

    // Каждая ячейка загружена: плохая модель названа, ход виден, наружные пропускаются по просьбе.
    s.place(_bad, Site::Cell(room), Spot { pos: [0.0, 500.0, 0.0], ..Default::default() }).unwrap();
    let w = s.create_world("Island").unwrap();
    s.create_land(w, (0, 0)).unwrap();
    let out = s.grid_cell(w, (0, 0)).unwrap();
    s.place(_lost, Site::World(w), Spot { pos: [100.0, 100.0, 0.0], ..Default::default() }).unwrap();
    let count = |inside: bool| { let c = fk_model::making::Course::default(); let r = census::cells(&s, &a, Scope::Mine, inside, &c); let n = |x: &std::sync::atomic::AtomicUsize| x.load(std::sync::atomic::Ordering::Relaxed); (r, n(&c.done), n(&c.all)) };
    let (r, done, all) = count(true);
    assert_eq!((r.lines.len(), r.lines[0].key, done, all), (1, Some(room), 1, 1), "{r:?}");
    assert!(r.lines[0].cells[1].contains("Bad") && r.lines[0].cells[2].contains("meshes\\bad.nif"));
    let (r, done, all) = count(false);
    assert!(done == all && all >= 2 && r.lines.iter().any(|l| l.key == Some(out) && l.cells[2].contains("файла нет")), "{r:?}");

    // У новой записи габариты нулевые: модель их больше.
    let v = census::stale(&s, &a, &[good]);
    assert_eq!((v.len(), v[0].bounds, &v[0].info), (1, Some([[0, 0, 10], [100, 100, 10]]), &None), "списка текстур в записи не было");
    s.edit(good, &[EOp::Add("ModelInfo".into()), EOp::Set("ModelInfo".into(), EVal::Val(Val::Bytes(Info { textures: vec![modt::mark("old.dds")], nodes: vec![] }.write())))]).unwrap();
    let v = census::stale(&s, &a, &[good]);
    assert!(v[0].info.is_some());
    assert_eq!(census::refresh(&mut s, &v).unwrap(), 1);
    assert!(census::stale(&s, &a, &[good]).is_empty(), "после обновления всё сходится");
    let d2 = s.decode_winner(good).unwrap().1;
    let Some(Val::Bytes(b)) = fk_core::tree::find(&d2.nodes, "ModelInfo").unwrap().val() else { panic!() };
    assert_eq!(Info::read(b).unwrap().textures, [modt::mark("textures\\lod\\wall.dds"), modt::mark("textures\\lod\\wall_n.dds")]);
    s.undo();
    assert_eq!(census::stale(&s, &a, &[good]).len(), 1, "отмена одна на всё");

    // В архиве мода лежит то, что никому не нужно.
    let files = vec![("meshes\\slab.nif".to_string(), From::File(d.join("meshes/slab.nif"))), ("meshes\\forgotten.nif".to_string(), From::File(d.join("meshes/slab.nif")))];
    std::fs::rename(d.join("meshes/slab.nif"), d.join("slab.tmp")).unwrap();
    let files: Vec<_> = files.into_iter().map(|f| (f.0, From::File(d.join("slab.tmp")))).collect();
    bsa::write(&d.join("My.bsa"), &files, false, &|_| true).unwrap();
    let r = census::spare(&s, d, &["My.esp".into()]).unwrap();
    assert_eq!(r.lines.iter().map(|l| l.cells[0].as_str()).collect::<Vec<_>>(), ["meshes\\forgotten.nif"]);
}
