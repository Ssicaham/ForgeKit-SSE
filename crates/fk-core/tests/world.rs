//! Расстановка объектов: правила размещения, запись на диск, отмена.
use fk_core::place::{Rules, angles, arrival, matrix, Site};
use fk_core::plugin::*;
use fk_core::session::*;
use fk_core::tree::Val;
use fk_core::world::{Placed, Spot, F_DISABLED};
use fk_core::Sig;
use std::path::{Path, PathBuf};

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}
fn u(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}
fn rec(sig: &Sig, id: u32, flags: u32, subs: &[Sub]) -> Vec<u8> {
    let mut b = vec![];
    Rec { h: RecHeader { sig: *sig, flags, form_id: id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }.write(&mut b);
    b
}
fn grp(label: [u8; 4], kind: i32, body: &[Vec<u8>]) -> Vec<u8> {
    let body = body.concat();
    [b"GRUP".to_vec(), u(body.len() as u32 + 24), label.to_vec(), kind.to_le_bytes().to_vec(), vec![0; 8], body].concat()
}
fn named(sig: &Sig, id: u32, edid: &str) -> Vec<u8> {
    rec(sig, id, 0, &[Sub::new(b"EDID", z(edid))])
}
fn at(base: u32, p: [f32; 3], more: &[Sub]) -> Vec<Sub> {
    let data = p.iter().chain(&[0.0; 3]).flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    [vec![Sub::new(b"NAME", u(base))], more.to_vec(), vec![Sub::new(b"DATA", data)]].concat()
}
fn grid(x: i32, y: i32) -> Vec<Sub> {
    vec![Sub::new(b"DATA", vec![2, 0]), Sub::new(b"XCLC", [x.to_le_bytes(), y.to_le_bytes(), [0; 4]].concat())]
}
fn save(d: &Path, name: &str, flags: u32, groups: &[Vec<u8>]) {
    let mut h = Header::new(false, 1.7);
    h.h.flags = flags;
    let mut o = vec![];
    h.write(&mut o);
    groups.iter().for_each(|g| o.extend(g));
    std::fs::write(d.join(name), o).unwrap();
}

/// Главный файл: внутренняя ячейка Room с двумя дверями и мир Land из ячеек (0,0) и (−1,0) и постоянной ячейки.
fn game() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    let l = |x: u32| x.to_le_bytes();
    let room = rec(b"CELL", 0x900, 0, &[Sub::new(b"EDID", z("Room")), Sub::new(b"DATA", vec![1, 0]), Sub::new(b"LTMP", u(0))]);
    let inside = grp(l(0x900), 6, &[
        grp(l(0x900), 8, &[rec(b"REFR", 0x910, F_PERSISTENT, &at(0x802, [0.0, 100.0, 0.0], &[]))]),
        grp(l(0x900), 9, &[rec(b"REFR", 0x911, 0, &at(0x801, [10.0, 20.0, 30.0], &[]))]),
    ]);
    let home = rec(b"CELL", 0xA00, F_PERSISTENT, &grid(0, 0));
    let (zero, left) = (rec(b"CELL", 0xA01, 0, &grid(0, 0)), rec(b"CELL", 0xA02, 0, &grid(-1, 0)));
    let land = [
        rec(b"WRLD", 0x9FF, 0, &[Sub::new(b"EDID", z("Land")), Sub::new(b"DATA", vec![0])]),
        grp(l(0x9FF), 1, &[
            home,
            grp(l(0xA00), 6, &[grp(l(0xA00), 8, &[rec(b"REFR", 0xA10, F_PERSISTENT, &at(0x802, [500.0, 500.0, 0.0], &[]))])]),
            grp([0, 0, 0, 0], 4, &[grp([0, 0, 0, 0], 5, &[zero, grp(l(0xA01), 6, &[grp(l(0xA01), 9, &[rec(b"REFR", 0xA11, 0, &at(0x801, [100.0, 100.0, 0.0], &[])), rec(b"ACHR", 0xA12, 0, &at(0x803, [200.0, 100.0, 0.0], &[]))])])])]),
            grp([0, 0, 0xFF, 0xFF], 4, &[grp([0, 0, 0xFF, 0xFF], 5, &[left])]),
        ]),
    ];
    save(&d, "Skyrim.esm", F_ESM, &[
        grp(*b"STAT", 0, &[named(b"STAT", 0x10, "MapMarker"), named(b"STAT", 0x17, "PlaneMarker"), named(b"STAT", 0x1F, "RoomMarker"), named(b"STAT", 0x20, "PortalMarker"), named(b"STAT", 0x21, "CollisionMarker"), named(b"STAT", 0x801, "Rock")]), grp(*b"DOOR", 0, &[named(b"DOOR", 0x802, "Gate")]), grp(*b"NPC_", 0, &[named(b"NPC_", 0x803, "Guard")]),
        grp(*b"KYWD", 0, &[named(b"KYWD", 0x804, "Link")]), grp(*b"ACTI", 0, &[named(b"ACTI", 0x805, "Trigger")]),
        grp(*b"CELL", 0, &[grp(u(4).try_into().unwrap(), 2, &[grp(u(0).try_into().unwrap(), 3, &[room, inside])])]),
        grp(*b"WRLD", 0, &land),
    ]);
    (t, d)
}
fn order(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
fn new(d: &Path) -> Session {
    Session::load(d, &order(&["Skyrim.esm"]), ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap()
}
fn again(s: &mut Session, d: &Path) -> Session {
    s.save(&d.join("bak"), false).unwrap();
    Session::load(d, &order(&["Skyrim.esm", "My.esp"]), ActiveSpec::Existing("My.esp".into()), "english").unwrap()
}
fn spot(x: f32, y: f32, zz: f32) -> Spot {
    Spot { pos: [x, y, zz], ..Default::default() }
}
/// Скелет файла: группы и записи по порядку.
fn shape(b: &[u8]) -> Vec<String> {
    let (_, n) = Header::read(b).unwrap();
    let mut v = vec![];
    walk(b, n, |e| {
        v.push(match e {
            Ev::Group(g) => format!("[{}", g.kind),
            Ev::End => "]".into(),
            Ev::Rec { h, .. } => format!("{}:{:06X}", fk_core::sig_str(h.sig), h.form_id & 0xFF_FFFF),
        });
        Ok(())
    }).unwrap();
    v
}

#[test]
fn angles_follow_the_game() {
    // Поворот по Z — по часовой стрелке, если смотреть сверху: север становится востоком.
    let m = matrix([0.0, 0.0, 90f32.to_radians()]);
    let col = |i: usize| [m[0][i], m[1][i], m[2][i]].map(|x| x.round());
    assert_eq!((col(1), col(0)), ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]));
    // X крутит вокруг оси мира, а не предмета, даже если предмет уже повёрнут.
    let m = matrix([90f32.to_radians(), 0.0, 90f32.to_radians()]);
    assert_eq!([m[0][2], m[1][2], m[2][2]].map(|x| x.round()), [0.0, 1.0, 0.0]);
    for r in [[0.1, 0.2, 0.3], [3.0, 1.2, 6.0], [1.0, 5.5, 2.0], [0.4, std::f32::consts::FRAC_PI_2, 1.0], [2.0, 4.712_389, 0.5]] {
        let (a, b) = (matrix(r), matrix(angles(matrix(r))));
        assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 2e-3), "{r:?}");
        assert!(angles(matrix(r)).iter().all(|a| (0.0..=6.2832).contains(a)));
    }
}

#[test]
fn new_objects_land_in_their_cells() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (rock, guard, room, land) = (s.resolve("Rock").unwrap(), s.resolve("Guard").unwrap(), s.resolve("Room").unwrap(), s.resolve("Land").unwrap());
    let clean = s.build().unwrap();
    let a = s.place(rock, Site::Cell(room), Spot { pos: [1.0, 2.0, 3.0], rot: [0.1, 0.2, 0.3], scale: 1.5 }).unwrap();
    let b = s.place(guard, Site::World(land), spot(-10.0, 5.0, 0.0)).unwrap();
    // Такой ячейки в мире ещё нет: она создаётся вместе с объектом.
    let far = s.place(rock, Site::World(land), spot(9000.0, -1.0, 0.0)).unwrap();

    let mut s2 = again(&mut s, &d);
    let p = s2.placed(a).unwrap();
    assert_eq!((p.sig, p.base, p.cell, p.spot, p.persistent()), (*b"REFR", Some(rock), room, Spot { pos: [1.0, 2.0, 3.0], rot: [0.1, 0.2, 0.3], scale: 1.5 }, false));
    let q = s2.placed(b).unwrap();
    assert_eq!((q.sig, s2.cell_at(q.cell).unwrap().0), (*b"ACHR", Some((-1, 0))));
    let f = s2.placed(far).unwrap();
    assert_eq!((s2.cell_at(f.cell).unwrap().0, key_plugin(f.cell), s2.world_of(f.cell)), (Some((2, -1)), 1, Some(land)));
    assert_eq!(s2.map().world(land).unwrap().grid.len(), 3);
    assert_eq!(s2.map().inside, [room]);
    assert!(s2.validate().iter().all(|i| i.sev != Severity::Error));
    assert!(s2.place(room, Site::Cell(room), spot(0.0, 0.0, 0.0)).is_err() && s2.place(rock, Site::Cell(room), spot(f32::NAN, 0.0, 0.0)).is_err());
    assert!(s2.place(rock, Site::Cell(room), Spot { scale: 11.0, ..Default::default() }).is_err() && !s2.dirty());

    // Отмена возвращает плагин к пустому.
    while s.undo().is_some() {}
    assert_eq!(s.build().unwrap()[24..].len(), clean[24..].len());
    assert!(s.children(room).len() == 2 && s.active.records.is_empty());
}

#[test]
fn moving_changes_the_cell_and_undo_returns_it() {
    let (_t, d) = game();
    let mut s = new(&d);
    let land = s.resolve("Land").unwrap();
    let (stone, gate) = (key(0, 0xA11), key(0, 0xA10));
    let cell = |s: &Session, k: Key| { let p = s.placed(k).unwrap(); (s.cell_at(p.cell).unwrap().0.unwrap(), p.cell, s.parent(k).unwrap().1) };
    assert_eq!(cell(&s, stone), ((0, 0), key(0, 0xA01), 9));
    s.move_to(&[(stone, spot(-5.0, 100.0, 7.0)), (gate, spot(-500.0, 100.0, 7.0))]).unwrap();
    assert_eq!(cell(&s, stone), ((-1, 0), key(0, 0xA02), 9));
    // Постоянный объект остаётся в постоянной ячейке, где бы ни стоял.
    assert_eq!(cell(&s, gate), ((0, 0), key(0, 0xA00), 8));
    let left = |s: &Session| (s.placed_in(key(0, 0xA01)).len(), s.placed_in(key(0, 0xA02)).len());
    assert_eq!(left(&s), (1, 1), "в прежней ячейке его больше нет");
    let mut r = again(&mut s, &d);
    assert_eq!((cell(&r, stone).0, left(&r), r.placed(stone).unwrap().spot.pos), ((-1, 0), (1, 1), [-5.0, 100.0, 7.0]));
    let had = r.build().unwrap();
    // Обратно, в файле, где запись уже стоит на месте: она должна переехать и в группах.
    r.move_to(&[(stone, spot(5.0, 100.0, 7.0))]).unwrap();
    assert_eq!(cell(&r, stone).0, (0, 0));
    let now = shape(&r.build().unwrap());
    let i = |v: &[String], x: &str| v.iter().position(|y| y == x).unwrap_or_else(|| panic!("нет {x} в {v:?}"));
    assert!(i(&now, "CELL:000A01") < i(&now, "REFR:000A11") && now.iter().filter(|x| *x == "REFR:000A11").count() == 1);
    assert!(r.undo().is_some() && cell(&r, stone).0 == (-1, 0));
    assert_eq!(r.build().unwrap(), had, "отмена вернула файл до байта");
    assert!(r.redo().is_some() && cell(&r, stone).0 == (0, 0));
    // Убрать правку из плагина — вернуть объект туда, где он стоял в игре.
    r.remove(&[stone]).unwrap();
    assert_eq!((cell(&r, stone).0, r.placed(stone).unwrap().spot.pos), ((0, 0), [100.0, 100.0, 0.0]));
    // Ячейки, опустевшие после переноса, в плагине не остаются, а изменённые — остаются.
    let rock = r.resolve("Rock").unwrap();
    let before = r.build().unwrap();
    let k = r.place(rock, Site::World(land), spot(9000.0, 9000.0, 0.0)).unwrap();
    let first = r.placed(k).unwrap().cell;
    r.move_to(&[(k, spot(-9000.0, 9000.0, 0.0))]).unwrap();
    assert!(!r.exists(first) && r.exists(r.placed(k).unwrap().cell));
    let second = r.placed(k).unwrap().cell;
    r.edit(second, &[EOp::Add("EditorID".into()), EOp::Set("EditorID".into(), EVal::Val(Val::Str("Named".into())))]).unwrap();
    r.erase(&[k]).unwrap();
    assert!(r.exists(second), "ячейке дали имя — она нужна");
    while r.history().count() > 2 { r.undo(); }
    assert_eq!(r.build().unwrap(), before);
    // Из мира в комнату: объект тот же, ячейка другая.
    let room = r.resolve("Room").unwrap();
    r.carry(&[(stone, spot(1.0, 1.0, 1.0)), (gate, spot(2.0, 1.0, 1.0))], Site::Cell(room)).unwrap();
    assert_eq!((r.parent(stone), r.parent(gate)), (Some((room, 9)), Some((room, 8))));
    let r = again(&mut r, &d);
    assert_eq!((r.placed_in(room).len(), r.map().world(land).unwrap().home), (4, Some(key(0, 0xA00))));
}

#[test]
fn linked_objects_become_persistent() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (land, rock) = (s.resolve("Land").unwrap(), s.resolve("Rock").unwrap());
    let (stone, guard) = (key(0, 0xA11), key(0, 0xA12));
    let mine = s.place(rock, Site::World(land), spot(10.0, 10.0, 0.0)).unwrap();
    s.edit(guard, &[EOp::Add("LinkedReferences".into()), EOp::Set("LinkedReferences[0].Ref".into(), EVal::Form(Some(stone)))]).unwrap();
    let up = |s: &Session, k: Key| (s.parent(k).unwrap(), s.placed(k).unwrap().persistent());
    assert_eq!((up(&s, stone), up(&s, guard)), (((key(0, 0xA00), 8), true), ((key(0, 0xA01), 9), false)));
    // Ссылка из обычного поля делает то же.
    s.edit(mine, &[EOp::Add("EnableParent".into()), EOp::Set("EnableParent.Reference".into(), EVal::Form(Some(guard)))]).unwrap();
    assert_eq!(up(&s, guard), ((key(0, 0xA00), 8), true));
    s.set_persistent(&[mine], true).unwrap();
    s.set_record_flag(guard, F_PERSISTENT, false).unwrap();
    assert_eq!((up(&s, mine), up(&s, guard)), (((key(0, 0xA00), 8), true), ((key(0, 0xA01), 9), false)));
    let r = again(&mut s, &d);
    assert_eq!((up(&r, mine), up(&r, guard), up(&r, stone).1), (((key(0, 0xA00), 8), true), ((key(0, 0xA01), 9), false), true));
    let p = r.placed(mine).unwrap();
    assert_eq!((p.enable, r.placed(guard).unwrap().links), (Some((guard, 0)), vec![(None, stone)]));
}

#[test]
fn own_objects_vanish_and_foreign_ones_are_switched_off() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, rock) = (s.resolve("Room").unwrap(), s.resolve("Rock").unwrap());
    let old = key(0, 0x911);
    let a = s.place(rock, Site::Cell(room), spot(1.0, 0.0, 0.0)).unwrap();
    let b = s.place(rock, Site::Cell(room), spot(2.0, 0.0, 0.0)).unwrap();
    for (k, t) in [(b, a), (b, old), (old, a)] {
        let n = s.placed(k).unwrap().links.len();
        s.edit(k, &[EOp::Add("LinkedReferences".into()), EOp::Set(format!("LinkedReferences[{n}].Ref"), EVal::Form(Some(t)))]).unwrap();
    }
    s.edit(b, &[EOp::Add("EnableParent".into()), EOp::Set("EnableParent.Reference".into(), EVal::Form(Some(a)))]).unwrap();
    assert_eq!(s.dependents(&[a]), { let mut v = vec![b, old]; v.sort(); v });
    let before = s.build().unwrap();
    let e = s.erase(&[a, old]).unwrap();
    assert_eq!((e.gone, e.off), (1, 1));
    assert!(!s.exists(a));
    let q = s.placed(b).unwrap();
    assert_eq!((q.links, q.enable), (vec![(None, old)], None), "ссылки на удалённый объект убраны, на оставшийся — нет");
    let p = s.placed(old).unwrap();
    assert!(p.disabled() && !p.deleted() && p.spot.pos == [10.0, 20.0, -30_000.0]);
    assert!(s.validate().iter().all(|i| i.sev != Severity::Error));
    s.undo();
    assert_eq!(s.build().unwrap(), before);
    assert!(s.erase(&[rock]).is_err(), "сам базовый объект так не удаляется");
    assert_eq!(p.flags & F_DISABLED, F_DISABLED);
}

/// Каждое отличие от CK выключается само по себе.
#[test]
fn each_rule_can_be_switched_off() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, land, rock, gate) = (s.resolve("Room").unwrap(), s.resolve("Land").unwrap(), s.resolve("Rock").unwrap(), s.resolve("Gate").unwrap());
    let warned = |s: &Session, t: &str| s.validate().iter().any(|i| i.sev == Severity::Warn && i.text.contains(t));

    // Пометка «удалён»: в записи остаётся только базовый объект, как в файлах игры; проверка предупреждает о ссылке.
    let old = key(0, 0x911);
    let a = s.place(rock, Site::Cell(room), spot(1.0, 0.0, 0.0)).unwrap();
    s.edit(a, &[EOp::Add("LinkedReferences".into()), EOp::Set("LinkedReferences[0].Ref".into(), EVal::Form(Some(old)))]).unwrap();
    s.rules = Rules { bury: false, ..Rules::default() };
    let was = s.placed(old).unwrap();
    assert!(!warned(&s, "помеченный удалённым"));
    let e = s.erase(&[old]).unwrap();
    let p = s.placed(old).unwrap();
    assert_eq!((e.off, p.deleted(), p.disabled(), p.base, p.enable), (1, true, false, was.base, None));
    assert_eq!(s.active.records[&old].subs().unwrap().iter().map(|x| x.sig).collect::<Vec<_>>(), [*b"NAME"]);
    assert!(warned(&s, "помеченный удалённым"));
    assert!(again(&mut s, &d).placed(old).unwrap().deleted());
    s.rules = Rules::default();
    s.erase(&[old]).unwrap();
    let p = s.placed(old).unwrap();
    assert!(p.disabled() && !p.deleted() && p.spot.pos == [was.spot.pos[0], was.spot.pos[1], -30_000.0], "с правилом пометка снимается");

    // Постоянство не включается само.
    let (_t, d) = game();
    let mut s = new(&d);
    s.rules = Rules { keep_targets: false, ..Rules::default() };
    let v: Vec<Key> = [1.0, 2.0].iter().map(|x| s.place(rock, Site::World(land), spot(*x, 0.0, 0.0)).unwrap()).collect();
    s.link(&v, None).unwrap();
    assert!(v.iter().all(|k| !s.placed(*k).unwrap().persistent()) && s.placed(v[0]).unwrap().links.len() == 1);
    assert!(warned(&s, "не постоянный"));
    s.set_persistent(&v, true).unwrap();
    assert!(!warned(&s, "не постоянный"));

    // Пустая ячейка остаётся.
    let mut s = new(&d);
    s.rules = Rules { tidy_cells: false, ..Rules::default() };
    let k = s.place(rock, Site::World(land), spot(9000.0, 9000.0, 0.0)).unwrap();
    let first = s.placed(k).unwrap().cell;
    s.move_to(&[(k, spot(-9000.0, 9000.0, 0.0))]).unwrap();
    assert!(s.exists(first) && s.placed(k).unwrap().cell != first);

    // Копия двери ведёт туда же и потому постоянна.
    let mut s = new(&d);
    s.rules = Rules { cut_doors: false, ..Rules::default() };
    let b = s.place(gate, Site::Cell(room), spot(2.0, 0.0, 0.0)).unwrap();
    s.join_doors(b, key(0, 0x910)).unwrap();
    let held = s.share();
    let c = s.paste(&held, &[(b, spot(50.0, 0.0, 0.0))], Site::Cell(room)).unwrap()[0];
    let p = s.placed(c).unwrap();
    assert_eq!((p.door.map(|d| d.0), p.persistent()), (Some(key(0, 0x910)), true));
    assert_eq!(s.placed(key(0, 0x910)).unwrap().door.unwrap().0, b, "обратная дверь ведёт к оригиналу");
}

#[test]
fn copies_keep_their_links_to_each_other() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, land, rock, gate) = (s.resolve("Room").unwrap(), s.resolve("Land").unwrap(), s.resolve("Rock").unwrap(), s.resolve("Gate").unwrap());
    let a = s.place(rock, Site::Cell(room), spot(1.0, 0.0, 0.0)).unwrap();
    let b = s.place(gate, Site::Cell(room), spot(2.0, 0.0, 0.0)).unwrap();
    s.edit(a, &[EOp::Add("EditorID".into()), EOp::Set("EditorID".into(), EVal::Val(Val::Str("myRock".into())))]).unwrap();
    s.edit(b, &[EOp::Add("LinkedReferences".into()), EOp::Set("LinkedReferences[0].Ref".into(), EVal::Form(Some(a)))]).unwrap();
    s.join_doors(b, key(0, 0x910)).unwrap();
    // Вырезать: оригиналов уже нет, вставка берёт их из снимка.
    let held = s.share();
    s.erase(&[a, b]).unwrap();
    let v = s.paste(&held, &[(a, spot(100.0, 0.0, 0.0)), (b, spot(-100.0, 0.0, 0.0))], Site::World(land)).unwrap();
    let (x, y) = (s.placed(v[0]).unwrap(), s.placed(v[1]).unwrap());
    assert_eq!((x.edid.as_str(), x.persistent(), y.links.clone(), y.door), ("myRockCopy01", true, vec![(None, v[0])], None));
    assert_eq!((s.parent(v[0]).unwrap().1, s.cell_at(y.cell).unwrap().0), (8, Some((-1, 0))));
    let again_ = s.paste(&held, &[(a, spot(0.0, 0.0, 0.0)), (a, spot(5.0, 0.0, 0.0))], Site::Cell(room));
    assert_eq!(s.placed(again_.unwrap()[1]).unwrap().edid, "myRockCopy03");
    let r = again(&mut s, &d);
    assert_eq!(r.placed(v[1]).unwrap().links, [(None, v[0])]);
    // После смены номеров старый буфер непригоден.
    let mut r = r;
    let held = r.share();
    r.renumber(&[(v[1], 0xE00)]).unwrap();
    assert!(r.paste(&held, &[(v[0], spot(0.0, 0.0, 0.0))], Site::Cell(room)).is_err());
}

#[test]
fn doors_lead_to_each_other() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, gate, rock) = (s.resolve("Room").unwrap(), s.resolve("Gate").unwrap(), s.resolve("Rock").unwrap());
    let (inner, outer) = (key(0, 0x910), key(0, 0xA10));
    s.join_doors(inner, outer).unwrap();
    let (a, b) = (s.placed(inner).unwrap(), s.placed(outer).unwrap());
    assert_eq!((a.door.unwrap().0, b.door.unwrap().0), (outer, inner));
    // Дверь (0, 100, 0) без поворота: вошедший стоит с южной стороны и смотрит на юг.
    let t = b.door.unwrap().1;
    assert!((t.pos[1] - 36.0).abs() < 1e-3 && t.pos[0].abs() < 1e-3 && (t.rot[2] - std::f32::consts::PI).abs() < 1e-6, "{t:?}");
    let east = arrival(&Spot { rot: [0.0, 0.0, std::f32::consts::FRAC_PI_2], ..Default::default() });
    assert!((east.pos[0] + 64.0).abs() < 1e-3);
    // Новая пара: прежняя дверь остаётся без неё, но на месте.
    let new = s.place(gate, Site::Cell(room), spot(50.0, 0.0, 0.0)).unwrap();
    s.join_doors(inner, new).unwrap();
    assert_eq!((s.placed(outer).unwrap().door, s.placed(new).unwrap().door.unwrap().0, s.placed(new).unwrap().persistent()), (None, inner, true));
    let stone = s.place(rock, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap();
    assert!(s.join_doors(new, stone).is_err() && s.join_doors(new, new).is_err());
    let r = again(&mut s, &d);
    assert_eq!(r.placed(inner).unwrap().door.unwrap().0, new);
}

#[test]
fn cells_are_created_and_copied_whole() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, rock) = (s.resolve("Room").unwrap(), s.resolve("Rock").unwrap());
    let c = s.create_cell("MyHall").unwrap();
    let mut subs = vec![];
    s.peek(c, &mut |g, d| { subs.push((fk_core::sig_str(g), d.len())); true });
    let subs: Vec<(&str, usize)> = subs.iter().map(|x| (x.0.as_str(), x.1)).collect();
    assert_eq!(subs, [("EDID", 7), ("DATA", 2), ("XCLL", 92), ("LTMP", 4), ("XCLW", 4)]);
    s.place(rock, Site::Cell(c), spot(3.0, 0.0, 0.0)).unwrap();
    let e = s.copy_cell(room, "Room2").unwrap();
    let mut was: Vec<_> = s.placed_in(room).iter().map(|p| (p.base, p.spot.pos.map(|x| x as i32))).collect();
    let mut now: Vec<_> = s.placed_in(e).iter().map(|p| (p.base, p.spot.pos.map(|x| x as i32))).collect();
    was.sort();
    now.sort();
    assert_eq!((was.len(), &was), (2, &now));
    assert!(s.placed_in(e).iter().all(|p: &Placed| key_plugin(p.key) == 1));
    s.swap_base(&[s.placed_in(c)[0].key], s.resolve("Gate").unwrap()).unwrap();
    assert!(s.swap_base(&[s.placed_in(c)[0].key], s.resolve("Guard").unwrap()).is_err(), "камень не может стать человеком");
    assert!(s.create_cell("myhall").is_err() && s.copy_cell(key(0, 0xA01), "X").is_err());
    let r = again(&mut s, &d);
    assert_eq!((r.map().inside.len(), r.placed_in(e).len(), r.placed_in(c)[0].base), (3, 2, r.resolve("Gate").ok()));
    assert!(r.validate().iter().all(|i| i.sev != Severity::Error));
}

#[test]
fn volumes_have_what_the_game_expects() {
    use fk_core::place::{builtin, Solid};
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, trigger) = (s.resolve("Room").unwrap(), s.resolve("Trigger").unwrap());
    // Активатор без модели сразу становится триггером с объёмом.
    let t = s.place(trigger, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap();
    let v = s.placed(t).unwrap().volume.unwrap();
    assert_eq!((v.half, v.color, v.kind), ([128.0; 3], [0.8, 0.3, 0.2, 0.15], 1));
    s.resize(t, [10.0, 20.0, 30.0]).unwrap();
    assert_eq!(s.placed(t).unwrap().volume.unwrap().half, [10.0, 20.0, 30.0]);
    assert!(s.resize(key(0, 0x911), [1.0; 3]).is_err() && s.resize(t, [-1.0, 1.0, 1.0]).is_err());
    // Преграда и вырез в навмеше отличаются только слоем столкновений.
    let wall = s.place_solid(Solid::Collision, builtin::COLLISION, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap();
    let cut = s.place_solid(Solid::NavCut, builtin::COLLISION, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap();
    assert_eq!((s.placed(wall).unwrap().layer, s.placed(cut).unwrap().layer), (None, Some(49)));
    s.set_layer(wall, Some(1)).unwrap();
    s.set_layer(cut, None).unwrap();
    assert_eq!((s.placed(wall).unwrap().layer, s.placed(cut).unwrap().layer), (Some(1), None));
    // Две комнаты и портал между ними, повёрнутый боком: ось Y смотрит на восток.
    let a = s.place_solid(Solid::Room, builtin::ROOM, Site::Cell(room), spot(-600.0, 0.0, 0.0)).unwrap();
    let b = s.place_solid(Solid::Room, builtin::ROOM, Site::Cell(room), spot(600.0, 0.0, 0.0)).unwrap();
    let door = Spot { rot: [0.0, 0.0, std::f32::consts::FRAC_PI_2], ..spot(0.0, 0.0, 0.0) };
    let p = s.place_solid(Solid::Portal, builtin::PORTAL, Site::Cell(room), door).unwrap();
    s.join_rooms(p).unwrap();
    let (_, n) = s.decode_winner(p).unwrap();
    let form = |f: &str| match fk_core::tree::find(&n.nodes, f).and_then(|n| n.val()) { Some(Val::Form(x)) => s.global(s.active.idx, *x), _ => None };
    assert_eq!((form("PortalData[0].Origin"), form("PortalData[0].Destination")), (Some(b), Some(a)));
    let q = s.placed(a).unwrap();
    assert!(q.persistent() && q.bound == Some([512.0, 512.0, 256.0]) && q.holds([-100.0, 0.0, 0.0]) && !q.holds([0.0, 0.0, 0.0]));
    s.resize(a, [300.0, 300.0, 100.0]).unwrap();
    assert_eq!(s.placed(a).unwrap().bound, Some([300.0, 300.0, 100.0]), "у комнаты размер записан дважды");
    // Комната больше не достаёт до портала.
    assert!(s.join_rooms(p).is_err() && s.join_rooms(a).is_err());
    let r = again(&mut s, &d);
    assert!(r.validate().iter().filter(|i| i.sev == Severity::Error).count() == 0);
    assert_eq!(r.placed(p).unwrap().volume.unwrap().kind, 3);
}

#[test]
fn a_new_world_gets_cells_as_it_is_filled() {
    let (_t, d) = game();
    let mut s = new(&d);
    let rock = s.resolve("Rock").unwrap();
    let w = s.create_world("MyIsland").unwrap();
    assert!(s.home_cell(w).is_some() && s.create_world("MyIsland").is_err());
    let a = s.place(rock, Site::World(w), spot(5000.0, -100.0, 0.0)).unwrap();
    s.place(rock, Site::World(w), spot(200_000.0, 300_000.0, 0.0)).unwrap();
    s.set_persistent(&[a], true).unwrap();
    let r = again(&mut s, &d);
    let m = r.map();
    let at = m.world(w).unwrap();
    assert_eq!((at.grid.keys().copied().collect::<Vec<_>>(), at.home, r.placed(a).unwrap().cell), (vec![(1, -1), (48, 73)], r.home_cell(w), r.home_cell(w).unwrap()));
    // Ячейки далеко друг от друга лежат в разных блоках файла.
    let f = shape(&std::fs::read(d.join("My.esp")).unwrap());
    assert_eq!((f.iter().filter(|x| *x == "[4").count(), f.iter().filter(|x| *x == "[5").count()), (2, 2));
    assert!(r.validate().iter().all(|i| i.sev != Severity::Error));
}

#[test]
fn links_parents_and_arrivals() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, rock, word) = (s.resolve("Room").unwrap(), s.resolve("Rock").unwrap(), s.resolve("Link").unwrap());
    let v: Vec<Key> = (0..3).map(|i| s.place(rock, Site::Cell(room), spot(i as f32 * 10.0, 0.0, 0.0)).unwrap()).collect();
    s.link(&v, None).unwrap();
    s.link(&[v[0], v[2]], Some(word)).unwrap();
    // Та же связь ещё раз заменяет цель, а не копится.
    s.link(&[v[0], v[2]], None).unwrap();
    assert_eq!(s.placed(v[0]).unwrap().links, [(None, v[2]), (Some(word), v[2])]);
    assert_eq!((s.placed(v[1]).unwrap().links, s.placed(v[1]).unwrap().persistent()), (vec![(None, v[2])], true));
    s.set_enable_parent(&v[..2], v[2], true).unwrap();
    s.set_enable_parent(&v[..1], v[2], false).unwrap();
    assert_eq!((s.placed(v[0]).unwrap().enable, s.placed(v[1]).unwrap().enable), (Some((v[2], 0)), Some((v[2], 1))));
    // Что есть в мире в начале игры, решает тот, за кем объект следует; «наоборот» переворачивает ответ.
    let on = |s: &Session| v.iter().map(|k| s.starts_on(&s.placed(*k).unwrap())).collect::<Vec<_>>();
    assert_eq!(on(&s), [true, false, true]);
    // Сам он при этом может быть включён: в игре его всё равно нет.
    s.set_record_flag(v[2], 0x800, true).unwrap();
    assert_eq!(on(&s), [false, true, false]);
    assert!(!s.placed(v[0]).unwrap().disabled());
    s.undo();
    assert!(s.set_enable_parent(&v, v[2], false).is_err() && s.link(&v[..1], None).is_err());
    s.add_activate_parent(&v[..1], v[1]).unwrap();
    s.add_activate_parent(&v[..1], v[2]).unwrap();
    let (_, n) = s.decode_winner(v[0]).unwrap();
    assert_eq!(fk_core::tree::find(&n.nodes, "ActivateParentRefs").unwrap().children.len(), 2);
    s.set_radius(v[0], 120.0).unwrap();
    s.set_radius(v[0], -20.0).unwrap();
    assert_eq!(s.placed(v[0]).unwrap().radius, Some(-20.0));
    let (inner, outer) = (key(0, 0x910), key(0, 0xA10));
    assert!(s.set_arrival(inner, &spot(1.0, 2.0, 3.0)).is_err(), "дверь ещё никуда не ведёт");
    s.join_doors(inner, outer).unwrap();
    let here = Spot { pos: [1.0, 2.0, 3.0], rot: [0.0, 0.0, 1.5], scale: 1.0 };
    s.set_arrival(inner, &here).unwrap();
    let r = again(&mut s, &d);
    assert_eq!(r.placed(outer).unwrap().door, Some((inner, here)));
}

/// Настоящие моды: расстановка в каждом, где есть свои объекты, и отмена до исходных байтов.
#[test]
fn corpus_objects_move_and_return() {
    let Ok(dir) = std::env::var("FORGEKIT_CORPUS") else { return };
    fn files(d: &Path, v: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { files(&p, v) } else if p.extension().is_some_and(|x| ["esp", "esm", "esl"].iter().any(|y| x.eq_ignore_ascii_case(y))) { v.push(p) }
        }
    }
    let mut all = vec![];
    files(Path::new(&dir), &mut all);
    all.sort();
    let (mut plugins, mut moved, mut cells) = (0, 0, 0);
    for p in all {
        let t = tempfile::tempdir().unwrap();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        std::fs::copy(&p, t.path().join(&name)).unwrap();
        let Ok((h, _)) = Header::read(&std::fs::read(&p).unwrap()) else { continue };
        // Мастеров в наборе нет: вместо них пустые файлы.
        for m in &h.masters {
            if !t.path().join(m).exists() { save(t.path(), m, F_ESM, &[]) }
        }
        let list: Vec<String> = h.masters.iter().cloned().chain([name.clone()]).collect();
        let Ok(mut s) = Session::load(t.path(), &list, ActiveSpec::Existing(name.clone()), "english") else { continue };
        let me = s.active.idx;
        let mine: Vec<Placed> = s.active.records.keys().filter_map(|k| s.placed(*k)).filter(|p| (0.01..=10.0).contains(&p.spot.scale) && !p.deleted()).collect();
        if mine.is_empty() { continue }
        let before = s.build().unwrap();
        // Сдвиг на ячейку: внешние временные объекты переезжают.
        let step: Vec<(Key, Spot)> = mine.iter().map(|p| (p.key, Spot { pos: [p.spot.pos[0] + 4096.0, p.spot.pos[1], p.spot.pos[2] + 1.0], ..p.spot })).collect();
        s.move_to(&step).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        for (k, to) in &step {
            let q = s.placed(*k).unwrap();
            assert_eq!(q.spot, *to, "{name}");
            if let (Some(_), false) = (s.world_of(q.cell), q.persistent()) {
                assert_eq!(s.cell_at(q.cell).unwrap().0, Some(to.grid()), "{name}");
                cells += 1;
            }
        }
        let after = s.build().unwrap();
        std::fs::write(t.path().join("bak"), &after).unwrap();
        std::fs::write(t.path().join(&name), &after).unwrap();
        let r = Session::load(t.path(), &list, ActiveSpec::Existing(name.clone()), "english").unwrap();
        assert!(step.iter().all(|(k, to)| r.placed(*k).is_some_and(|q| q.spot == *to && q.cell == s.placed(*k).unwrap().cell)), "{name}: перечитанный файл отличается");
        s.undo();
        assert_eq!(s.build().unwrap(), before, "{name}: отмена не вернула файл");
        // Удаление и копирование своих.
        let own: Vec<(Key, Spot)> = mine.iter().filter(|p| key_plugin(p.key) == me).map(|p| (p.key, p.spot)).take(50).collect();
        if let Some(p) = own.first().map(|o| s.placed(o.0).unwrap()) {
            let to = s.world_of(p.cell).map_or(Site::Cell(p.cell), Site::World);
            let held = s.share();
            let n = s.paste(&held, &own, to).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            s.erase(&n).unwrap();
            s.undo();
            s.undo();
            assert_eq!(s.build().unwrap(), before, "{name}: копии остались");
        }
        plugins += 1;
        moved += step.len();
    }
    println!("плагинов с объектами {plugins}, объектов переставлено {moved}, из них сменили ячейку во внешнем мире {cells}");
    assert!(plugins > 3 && moved > 100);
}

/// Физика не трогает то, что стоит как в игре или держится на стойке.
#[test]
fn untouched_things_sleep_and_racks_hold() {
    use fk_core::place::Poise;
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, rock, rack) = (s.resolve("Room").unwrap(), s.resolve("Rock").unwrap(), s.resolve("Trigger").unwrap());
    let old = key(0, 0x911);
    let mine = s.place(rock, Site::Cell(room), spot(5.0, 0.0, 0.0)).unwrap();
    assert_eq!(s.poise(&[old, mine]), [Poise::Asleep, Poise::Free]);
    // Копия в плагине без сдвига ничего не меняет, сдвиг — меняет.
    s.set_record_flag(old, 1 << 9, true).unwrap();
    assert_eq!(s.poise(&[old]), [Poise::Asleep]);
    s.move_to(&[(old, spot(11.0, 20.0, 30.0))]).unwrap();
    assert_eq!(s.poise(&[old]), [Poise::Free]);
    let r = s.place(rack, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap();
    s.link(&[r, old], None).unwrap();
    s.set_record_flag(mine, 1 << 29, true).unwrap();
    assert_eq!(s.poise(&[old, mine]), [Poise::Held, Poise::Held]);
}

/// У внутренней ячейки ноль в высоте воды — «не задано»: так записано у 158 помещений игры, и воды в них нет.
#[test]
fn zero_height_is_not_water_indoors() {
    use fk_core::stage::{Area, Looks};
    let (_t, d) = game();
    let mut s = new(&d);
    let room = s.create_cell("Cellar").unwrap();
    let mut level = |z: f32| {
        s.edit(room, &[EOp::Set("Flags".into(), EVal::Val(Val::Int(3))), EOp::Set("WaterHeight".into(), EVal::Val(Val::F32(z)))]).unwrap();
        s.stage(Area::Inside(room), &mut Looks::default()).water.iter().map(|w| w.1).collect::<Vec<_>>()
    };
    assert_eq!(level(0.0), Vec::<f32>::new());
    assert_eq!(level(-120.0), [-120.0]);
}
