//! Навмеш и земля в плагине: новые, правленые, скопированные, связанные с соседями.
use fk_core::nav::{flag, Draft, Home, Nav, CELL_CRC};
use fk_core::navmap::NAVI;
use fk_core::place::Site;
use fk_core::plugin::*;
use fk_core::session::*;
use fk_core::world::Spot;
use fk_core::Sig;
use std::path::{Path, PathBuf};

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}
fn rec(sig: &Sig, id: u32, flags: u32, subs: &[Sub]) -> Vec<u8> {
    let mut b = vec![];
    Rec { h: RecHeader { sig: *sig, flags, form_id: id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }.write(&mut b);
    b
}
fn grp(label: [u8; 4], kind: i32, body: &[Vec<u8>]) -> Vec<u8> {
    let body = body.concat();
    [b"GRUP".to_vec(), (body.len() as u32 + 24).to_le_bytes().to_vec(), label.to_vec(), kind.to_le_bytes().to_vec(), vec![0; 8], body].concat()
}
fn grid(x: i32, y: i32) -> Vec<Sub> {
    vec![Sub::new(b"DATA", vec![2, 0]), Sub::new(b"XCLC", [x.to_le_bytes(), y.to_le_bytes(), [0; 4]].concat())]
}
/// Плоский навмеш из квадратов `n`×`m` со стороной `s` от точки `at`.
fn plate(home: Home, at: [f32; 3], n: u16, m: u16, s: f32) -> Draft {
    let mut d = Draft::new(home);
    for y in 0..=m {
        for x in 0..=n {
            d.add_vertex([at[0] + x as f32 * s, at[1] + y as f32 * s, at[2]]).unwrap();
        }
    }
    let v = |x: u16, y: u16| y * (n + 1) + x;
    for y in 0..m {
        for x in 0..n {
            d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)]).unwrap();
            d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)]).unwrap();
        }
    }
    d
}
fn mesh(id: u32, d: &Draft) -> Vec<u8> {
    let n = d.finish(id as Key).0;
    rec(b"NAVM", id, 0, &[Sub::new(b"NVNM", n.write(&mut |k| Ok(k as u32)).unwrap())])
}

/// Комната Room с навмешем 0x920 и мир Land: ячейки (0,0) и (1,0) со своими навмешами 0xA20 и 0xA21.
/// Карта: готовый путь через навмеш 0x920, он же в указателе.
fn game() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("Data");
    std::fs::create_dir(&d).unwrap();
    let l = |x: u32| x.to_le_bytes();
    let world = |x: i16| Home::World(0x9FF, (x, 0));
    let room = rec(b"CELL", 0x900, 0, &[Sub::new(b"EDID", z("Room")), Sub::new(b"DATA", vec![1, 0]), Sub::new(b"LTMP", vec![0; 4])]);
    let inside = grp(l(0x900), 6, &[grp(l(0x900), 9, &[mesh(0x920, &plate(Home::Cell(Some(0x900)), [-200.0, -200.0, 0.0], 4, 4, 100.0))])]);
    let cell = |id: u32, x: i32, nav: Vec<u8>| [rec(b"CELL", id, 0, &grid(x, 0)), grp(l(id), 6, &[grp(l(id), 9, &[nav])])].concat();
    let land = [
        rec(b"WRLD", 0x9FF, 0, &[Sub::new(b"EDID", z("Land")), Sub::new(b"DATA", vec![0])]),
        grp(l(0x9FF), 1, &[
            rec(b"CELL", 0xA00, F_PERSISTENT, &grid(0, 0)),
            grp([0; 4], 4, &[grp([0; 4], 5, &[
                cell(0xA01, 0, mesh(0xA20, &plate(world(0), [3696.0, 0.0, 0.0], 4, 4, 100.0))),
                cell(0xA02, 1, mesh(0xA21, &plate(world(1), [4096.0, 0.0, 8.0], 2, 4, 100.0))),
            ])]),
        ]),
    ];
    let n = plate(Home::Cell(Some(0x900)), [0.0; 3], 1, 1, 100.0).finish(0x920).0;
    let info = [l(0x920).to_vec(), l(0x40).to_vec(), vec![0; 16], l(0).to_vec(), l(1).to_vec(), l(0x920).to_vec(), l(0).to_vec(), vec![0], CELL_CRC.to_le_bytes().to_vec(), l(0).to_vec(), l(0x900).to_vec()].concat();
    let other = [l(0xA20).to_vec(), vec![0; 20], vec![0; 12], vec![0], CELL_CRC.to_le_bytes().to_vec(), l(0x9FF).to_vec(), vec![0; 4]].concat();
    let paths = [l(1), l(2), l(0x920), l(0xA20), l(1), l(0x920), l(7)].concat();
    assert!(n.verts.len() == 4);
    let mut h = Header::new(false, 1.7);
    h.h.flags = F_ESM;
    let mut o = vec![];
    h.write(&mut o);
    for g in [
        grp(*b"DOOR", 0, &[rec(b"DOOR", 0x802, 0, &[Sub::new(b"EDID", z("Gate"))])]),
        grp(*b"LTEX", 0, &[rec(b"LTEX", 0x850, 0, &[Sub::new(b"EDID", z("Snow"))]), rec(b"LTEX", 0x851, 0, &[Sub::new(b"EDID", z("Road"))])]),
        grp(*b"NAVI", 0, &[rec(b"NAVI", NAVI as u32, 0, &[Sub::new(b"NVER", l(12).to_vec()), Sub::new(b"NVMI", info), Sub::new(b"NVMI", other), Sub::new(b"NVPP", paths)])]),
        grp(*b"CELL", 0, &[grp(l(4), 2, &[grp(l(0), 3, &[room, inside])])]),
        grp(*b"WRLD", 0, &land),
    ] {
        o.extend(g);
    }
    std::fs::write(d.join("Skyrim.esm"), o).unwrap();
    (t, d)
}
fn new(d: &Path) -> Session {
    Session::load(d, &["Skyrim.esm".into()], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap()
}
fn again(s: &mut Session, d: &Path) -> Session {
    s.save(&d.join("bak"), false).unwrap();
    Session::load(d, &["Skyrim.esm".into(), "My.esp".into()], ActiveSpec::Existing("My.esp".into()), "english").unwrap()
}
/// Номера навмешей в карте плагина и есть ли у них пометка «остров».
fn map(s: &Session) -> Vec<(Key, bool)> {
    let me = s.active.idx;
    s.active.records.get(&NAVI).map(|r| r.subs().unwrap().iter().filter(|x| x.sig == *b"NVMI").map(|x| (s.global(me, u32at(&x.data, 0)).unwrap(), u32at(&x.data, 4) & 0x20 != 0)).collect()).unwrap_or_default()
}
fn at(p: [f32; 3]) -> Spot {
    Spot { pos: p, ..Default::default() }
}
/// Каждая связь взаимна, у каждой двери есть обратная запись.
fn sound(s: &Session, keys: &[Key]) {
    for &k in keys {
        assert_eq!(s.nav_flaws(k), [], "{k:x}");
        for d in s.nav(k).unwrap().doors {
            let mut back = None;
            let p = *s.versions(d.door.unwrap()).last().unwrap();
            s.peek(d.door.unwrap(), &mut |x, y| {
                if x == *b"XNDP" {
                    back = Some((s.global(p, u32at(y, 0)), i16::from_le_bytes([y[4], y[5]])));
                }
                true
            });
            assert_eq!(back, Some((Some(k), d.tri)));
        }
    }
}

#[test]
fn borders_are_joined_both_ways_and_follow_the_edits() {
    let (_t, d) = game();
    let mut s = new(&d);
    let before = s.build().unwrap();
    let (a, b) = (0xA20, 0xA21);
    let j = s.join_navs(&[0xA01]).unwrap();
    assert_eq!((j.links, j.gone, j.doors), (4, 0, 0));
    sound(&s, &[a, b]);
    assert_eq!((s.nav(a).unwrap().neighbours(), s.nav(b).unwrap().neighbours()), (vec![b], vec![a]));
    assert_eq!(s.join_navs(&[0xA01, 0xA02]).unwrap(), fk_core::navmap::Joined::default(), "второй раз делать нечего");
    // Карта: запись указателя скопирована из игры, свои сведения добавлены, чужих лишних нет.
    assert_eq!(map(&s), [(0x920, false), (a, false), (b, false)]);
    // Удаляем первый треугольник: на его место переезжает последний, сосед узнаёт новый номер.
    let mut e = s.draft(a).unwrap();
    let links = s.nav(b).unwrap().links.len();
    e.remove_faces(&[0]);
    s.set_nav(a, &e, "проба").unwrap();
    sound(&s, &[a, b]);
    assert_eq!(s.nav(b).unwrap().links.len(), links);
    // Удаляем треугольник у границы: переход исчезает с обеих сторон.
    let mut e = s.draft(a).unwrap();
    let t = (0..e.faces.len()).find(|i| e.faces[*i].out.iter().flatten().any(|o| o.mesh == Some(b))).unwrap();
    e.remove_faces(&[t]);
    s.set_nav(a, &e, "проба").unwrap();
    sound(&s, &[a, b]);
    assert_eq!(s.nav(b).unwrap().links.len(), links - 1);
    let r = again(&mut s, &d);
    sound(&r, &[a, b]);
    assert_eq!((r.nav(a).unwrap(), map(&r)), (s.nav(a).unwrap(), map(&s)));
    assert!(r.validate().iter().all(|i| i.sev != Severity::Error), "{:?}", r.validate());
    while s.undo().is_some() {}
    assert_eq!(s.build().unwrap(), before);
}

#[test]
fn doors_stand_on_their_triangles() {
    let (_t, d) = game();
    let mut s = new(&d);
    // Навмеши соседних ячеек сходятся на границе, но ещё не сшиты: проверка называет все четыре стороны.
    let border = s.nav_flaws(0xA20);
    assert!(border.len() == 4 && border.iter().all(|f| f.kind == fk_core::navcheck::Kind::Border && f.at[0] == 4096.0 && f.tri.is_some()), "{border:?}");
    s.join_navs(&[0xA01]).unwrap();
    let (gate, room, land) = (s.resolve("Gate").unwrap(), s.resolve("Room").unwrap(), s.resolve("Land").unwrap());
    let inner = s.place(gate, Site::Cell(room), at([0.0, 200.0, 0.0])).unwrap();
    let outer = s.place(gate, Site::World(land), at([3900.0, 390.0, 0.0])).unwrap();
    s.join_doors(inner, outer).unwrap();
    let on = |s: &Session, nav: Key, door: Key| {
        let n = s.nav(nav).unwrap();
        let t = n.doors.iter().find(|x| x.door == Some(door))?.tri as usize;
        assert!(n.tris[t].flags & flag::DOOR != 0);
        // Вошедший через парную дверь появляется на этом же треугольнике.
        let far = s.placed(door).unwrap().door.unwrap().0;
        let p = s.placed(far).unwrap().door.unwrap().1.pos;
        assert!(fk_core::nav::height(n.corners(t).unwrap(), p).is_some());
        Some(t)
    };
    let was = on(&s, 0x920, inner).unwrap();
    assert!(on(&s, 0xA20, outer).is_some());
    sound(&s, &[0x920, 0xA20]);
    // Другое место появления — другой треугольник.
    s.set_arrival(inner, &at([-150.0, -150.0, 0.0])).unwrap();
    assert_ne!(on(&s, 0x920, inner).unwrap(), was);
    // Место мимо навмеша: связи нет, и флаг двери снят.
    s.set_arrival(inner, &at([9000.0, 0.0, 0.0])).unwrap();
    let n = s.nav(0x920).unwrap();
    assert!(n.doors.is_empty() && n.tris.iter().all(|t| t.flags & flag::DOOR == 0));
    s.undo();
    assert!(on(&s, 0x920, inner).is_some());
    let r = again(&mut s, &d);
    sound(&r, &[0x920, 0xA20]);
    // Дверь удалили — навмеш о ней не помнит.
    s.erase(&[inner]).unwrap();
    assert!(s.nav(0x920).unwrap().doors.is_empty());
}

#[test]
fn a_copied_cell_brings_its_navmesh() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (gate, room) = (s.resolve("Gate").unwrap(), s.resolve("Room").unwrap());
    // Две двери одной комнаты ведут друг к другу.
    let a = s.place(gate, Site::Cell(room), at([-100.0, 200.0, 0.0])).unwrap();
    let b = s.place(gate, Site::Cell(room), at([100.0, 200.0, 0.0])).unwrap();
    s.join_doors(a, b).unwrap();
    assert_eq!(s.nav(0x920).unwrap().doors.len(), 2);
    let c = s.copy_cell(room, "Room2").unwrap();
    let v = s.navs_in(c);
    assert_eq!(v.len(), 1);
    let n = s.nav(v[0]).unwrap();
    assert_eq!((n.home, n.tris.len(), n.doors.len()), (Home::Cell(Some(c)), 32, 0), "копии дверей никуда не ведут");
    sound(&s, &v);
    // С правилом «как в CK» двери копии ведут на прежнее место, а навмеш помнит их.
    s.undo();
    s.rules.cut_doors = false;
    let c = s.copy_cell(room, "Room3").unwrap();
    let v = s.navs_in(c);
    let n = s.nav(v[0]).unwrap();
    assert_eq!(n.doors.len(), 2);
    assert!(n.doors.iter().all(|x| s.placed(x.door.unwrap()).unwrap().cell == c));
    sound(&s, &v);
    assert_eq!(map(&s).iter().filter(|x| x.0 == v[0]).count(), 1);
    sound(&again(&mut s, &d), &[]);
}

#[test]
fn a_new_navmesh_beside_a_bigger_one_is_an_island() {
    let (_t, d) = game();
    let mut s = new(&d);
    let (room, land) = (s.resolve("Room").unwrap(), s.resolve("Land").unwrap());
    let small = s.create_nav(Site::Cell(room), &plate(Home::Cell(None), [500.0, 0.0, 0.0], 1, 1, 64.0)).unwrap();
    // Во внешнем мире ячейку выбирает место: записи этой ячейки ещё не было.
    let far = s.create_nav(Site::World(land), &plate(Home::Cell(None), [-1000.0, -1000.0, 0.0], 3, 3, 64.0)).unwrap();
    assert_eq!(s.nav(far).unwrap().home, Home::World(land, (-1, -1)));
    assert_eq!(map(&s), [(0x920, false), (small, true), (far, false)]);
    assert!(s.create_nav(Site::Cell(room), &Draft::new(Home::Cell(None))).is_err());
    let r = again(&mut s, &d);
    let n: Nav = r.nav(small).unwrap();
    assert_eq!((n.tris.len(), n.home), (2, Home::Cell(Some(room))));
    // Главный навмеш остаётся главным, даже если другой его перерос: так записано и в карте игры.
    s.set_nav(small, &plate(Home::Cell(Some(room)), [500.0, 0.0, 0.0], 9, 9, 64.0), "вырос").unwrap();
    assert!(s.nav(small).unwrap().tris.len() > s.nav(0x920).unwrap().tris.len());
    assert_eq!(map(&s), [(0x920, false), (small, true), (far, false)]);
    // Убираем: свой исчезает, чужой помечается удалённым.
    s.erase_nav(small).unwrap();
    s.erase_nav(0x920).unwrap();
    // Чужой навмеш прячется под землю; помечается удалённым, только если так велено в настройках.
    assert!(!s.exists(small) && s.navs_in(room).is_empty() && s.nav_buried(0x920) && s.active.records[&0x920].h.flags & F_DELETED == 0);
    s.undo();
    s.rules.bury = false;
    s.erase_nav(0x920).unwrap();
    assert!(s.navs_in(room).is_empty() && s.active.records[&0x920].h.flags & F_DELETED != 0);
}

#[test]
fn pieces_become_meshes_and_meshes_are_merged() {
    let (_t, d) = game();
    let mut s = new(&d);
    s.join_navs(&[0xA01]).unwrap();
    let whole = s.nav(0xA20).unwrap();
    // Вырезаем столбец посередине: навмеш распадается на две части, правая связана с соседней ячейкой.
    let mut e = s.draft(0xA20).unwrap();
    let gone: Vec<usize> = (0..e.faces.len()).filter(|i| (3796.0..3896.0).contains(&e.middle(*i)[0])).collect();
    assert_eq!(gone.len(), 8);
    e.remove_faces(&gone);
    s.set_nav(0xA20, &e, "проба").unwrap();
    assert_eq!(s.nav_flaws(0xA20).len(), 1, "проверка видит две части");
    let j = s.join_navs(&[0xA01]).unwrap();
    assert_eq!((j.split, j.links), (1, 0));
    let v = s.navs_in(0xA01);
    let other = *v.iter().find(|k| **k != 0xA20).unwrap();
    let count = |s: &Session, k: Key| s.nav(k).unwrap().tris.len();
    assert_eq!((count(&s, 0xA20), count(&s, other)), (16, 8));
    sound(&s, &[0xA20, other, 0xA21]);
    assert!(s.nav(0xA21).unwrap().neighbours() == [0xA20], "большая часть осталась на месте");
    // Обратно: меньшая вливается в большую, дыра зашивается двумя рядами треугольников.
    let (dv, df) = s.merge_navs(0xA20, other).unwrap();
    assert!(!s.exists(other) && df == 16 && dv == 15);
    assert_eq!(count(&s, 0xA20), 24);
    let mut e = s.draft(0xA20).unwrap();
    let at = |e: &Draft, x: f32, y: f32| e.verts.iter().position(|v| v[0] == x && v[1] == y).unwrap() as u16;
    for i in 0..4 {
        let y = i as f32 * 100.0;
        let q = [at(&e, 3796.0, y), at(&e, 3896.0, y), at(&e, 3896.0, y + 100.0), at(&e, 3796.0, y + 100.0)];
        e.add_face([q[0], q[1], q[2]]).unwrap();
        e.add_face([q[0], q[2], q[3]]).unwrap();
    }
    s.set_nav(0xA20, &e, "проба").unwrap();
    sound(&s, &[0xA20, 0xA21]);
    let n = s.nav(0xA20).unwrap();
    assert_eq!((n.tris.len(), n.verts.len(), n.links.len()), (whole.tris.len(), whole.verts.len(), whole.links.len()));
    sound(&again(&mut s, &d), &[0xA20, 0xA21]);
}

#[test]
fn land_is_created_shaped_and_painted() {
    use fk_core::ground::Brush;
    let (_t, d) = game();
    let mut s = new(&d);
    let (land, snow, road) = (s.resolve("Land").unwrap(), s.resolve("Snow").unwrap(), s.resolve("Road").unwrap());
    let before = s.build().unwrap();
    let a = s.create_land(land, (0, 0)).unwrap();
    assert!(s.create_land(land, (0, 0)).is_err());
    let around = [(0, 0), (1, 0), (2, 0)];
    let mut g = s.open_ground(land, &around);
    assert_eq!(g.tiles.len(), 1);
    // Холм у восточной кромки; ячейка рядом появляется уже после него и встаёт с ним вровень.
    let hill = Brush { at: [4096.0, 2048.0], radius: 800.0, falloff: 0.7 };
    g.raise(&hill, 300.0);
    s.save_ground(&g, "холм").unwrap();
    let b = s.create_land(land, (1, 0)).unwrap();
    let mut g = s.open_ground(land, &around);
    assert_eq!(g.height((32, 16)), Some(304.0), "300 округляется до шага записи");
    // От кромки земля спускается плавно, а дальше полосы сглаживания ровная.
    let down: Vec<f32> = (32..46).map(|x| g.height((x, 16)).unwrap()).collect();
    assert!(down.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] <= 48.0) && down[13] == 0.0, "{down:?}");
    g.soften(&hill, 1.0);
    g.paint(&hill, Some(snow), 1.0, 1.0);
    g.paint(&Brush { radius: 300.0, ..hill }, Some(road), 0.5, 1.0);
    g.set_base([5000.0, 100.0], Some(road));
    g.tint(&hill, [200, 100, 50], 1.0);
    s.save_ground(&g, "краска").unwrap();
    let r = again(&mut s, &d);
    for (k, c) in [(a, (0, 0)), (b, (1, 0))] {
        let l = r.soil(k).unwrap();
        assert_eq!(Some(&l), s.soil(k).as_ref());
        assert_eq!(l.heights, g.tiles[&c].soil.heights);
        assert!(l.quads.iter().flat_map(|q| &q.coats).all(|c| c.weight.iter().any(|w| *w > 0.0)));
    }
    // Кромка соседей совпадает во всём.
    let (x, y) = (r.soil(a).unwrap(), r.soil(b).unwrap());
    for i in 0..33 {
        assert_eq!((x.heights[i * 33 + 32], x.normals[i * 33 + 32], x.colors.as_ref().unwrap()[i * 33 + 32]), (y.heights[i * 33], y.normals[i * 33], y.colors.as_ref().unwrap()[i * 33]));
    }
    assert_eq!((y.quads[0].base, y.quads[1].base, y.quads[0].coats.iter().map(|c| c.texture).collect::<Vec<_>>()), (Some(road), None, vec![Some(snow)]), "основа из слоёв убрана");
    let subs = r.active.records[&a].subs().unwrap();
    assert_eq!((u32at(&subs[0].data, 0) & 7, subs[1].data.len(), subs[2].data.len(), subs[3].data.len()), (7, 3267, 1096, 3267));
    assert!(subs.iter().filter(|x| x.sig == *b"VTXT").all(|x| x.data.chunks(8).map(|c| u32at(c, 0)).is_sorted()));
    s.hide_quad(s.grid_cell(land, (1, 0)).unwrap(), 2, true).unwrap();
    let r = again(&mut s, &d);
    assert_eq!(r.hidden_quads(r.grid_cell(land, (1, 0)).unwrap()), 4);
    assert!(r.validate().iter().all(|i| i.sev != Severity::Error), "{:?}", r.validate());
    while s.undo().is_some() {}
    assert_eq!(s.build().unwrap(), before);
}

#[test]
fn a_path_goes_through_borders_and_doors_and_says_where_it_ends() {
    use fk_core::navpath::{Hop, Walker};
    let (_t, d) = game();
    let mut s = new(&d);
    let world = s.map().worlds[0].key;
    let (one, two) = (s.grid_cell(world, (0, 0)).unwrap(), s.grid_cell(world, (1, 0)).unwrap());
    let mid = |s: &Session, k: Key, t: usize| s.draft(k).unwrap().middle(t);
    let (a, b) = (s.navs_in(one)[0], s.navs_in(two)[0]);
    let (from, to) = (s.stop_at(one, mid(&s, a, 0)).unwrap(), s.stop_at(two, mid(&s, b, 3)).unwrap());
    assert_eq!((from.nav, from.tri, to.nav, to.tri), (a, 0, b, 3));
    let p = s.find_path(from, to, Walker::default()).unwrap();
    assert!(!p.whole && p.gap > 0.0 && p.tris.iter().all(|t| t.0 == a), "границы ещё не связаны: {p:?}");
    s.join_navs(&[one, two]).unwrap();
    let p = s.find_path(from, to, Walker::default()).unwrap();
    assert!(p.whole && p.hops.is_empty() && p.legs.len() == 1);
    let straight = (0..3).map(|i| (from.at[i] - to.at[i]).powi(2)).sum::<f32>().sqrt();
    assert!(p.length < straight * 1.02 && p.length > straight * 0.98, "на ровном месте путь прямой: {} и {straight}", p.length);
    assert_eq!((p.legs[0][0], *p.legs[0].last().unwrap()), (from.at, to.at));
    // Через дверь в комнату.
    let room = s.resolve("Room").unwrap();
    let base = s.resolve("Gate").unwrap();
    let m = s.nav(a).unwrap();
    let at_out = mid(&s, a, m.tris.len() - 1);
    let out = s.place(base, Site::World(world), at(at_out)).unwrap();
    let inn = s.place(base, Site::Cell(room), at([150.0, 150.0, 0.0])).unwrap();
    s.join_doors(out, inn).unwrap();
    let home = s.navs_in(room)[0];
    let goal = s.stop_at(room, mid(&s, home, 0)).unwrap();
    let p = s.find_path(from, goal, Walker::default()).unwrap();
    assert!(p.whole, "{p:?}");
    assert_eq!(p.hops, [Hop::Door(out)]);
    assert!(p.legs.len() == 2 && *p.legs[1].last().unwrap() == goal.at);
    assert!(!s.find_path(from, goal, Walker { no_doors: true, ..Default::default() }).unwrap().whole);
    // Вода не для тех, кто её обходит.
    s.edit_navs(&[home], "вода", |_, d| { let all: Vec<usize> = (0..d.faces.len()).collect(); d.set_flag(&all, flag::WATER, true); Ok(()) }).unwrap();
    assert!(!s.find_path(from, goal, Walker { dry: true, ..Default::default() }).unwrap().whole);
}

#[test]
fn a_rebuilt_navmesh_reuses_the_records_of_the_game() {
    use fk_core::grow::{grow, Recipe, Terrain};
    let (_t, d) = game();
    let mut s = new(&d);
    s.rules.bury = false;
    let room = s.resolve("Room").unwrap();
    let old = s.navs_in(room)[0];
    // Вторым навмешем этой же ячейки пусть будет свой.
    let own = s.create_nav(Site::Cell(room), &plate(Home::Cell(Some(room)), [600.0, 0.0, 0.0], 1, 1, 100.0)).unwrap();
    let mut t = Terrain { seeds: vec![[0.0; 3]], ..Default::default() };
    t.add(&[[-400.0, -400.0, 0.0], [400.0, -400.0, 0.0], [400.0, 400.0, 0.0], [-400.0, 400.0, 0.0]], &[[0, 1, 2], [0, 2, 3]]);
    let g = grow(&t, &Recipe::default(), None, s.blank_nav(room).home()).unwrap();
    let (k, _) = s.replace_navs(room, &g.draft).unwrap();
    assert_eq!(k, old, "запись игры осталась той же");
    assert!(!s.navs_in(room).contains(&own), "свой лишний удалён");
    assert_eq!(s.nav(k).unwrap().tris.len(), 2);
    sound(&s, &s.navs_in(room));
    s.undo();
    assert!(s.navs_in(room).contains(&own) && s.nav(old).unwrap().tris.len() == 32, "одна отмена возвращает всё");
    // Наоборот: свой больше, поэтому чужой прячется под землю, а не помечается удалённым.
    s.set_nav(own, &plate(Home::Cell(Some(room)), [600.0, 0.0, 0.0], 5, 5, 100.0), "больше").unwrap();
    let (k, _) = s.replace_navs(room, &g.draft).unwrap();
    assert_eq!(k, own);
    assert!(s.nav_buried(old) && s.active.records[&old].h.flags & F_DELETED == 0);
}

#[test]
fn a_region_grows_its_objects_and_grows_them_again() {
    use fk_core::strew::{Crop, Plan};
    let (_t, d) = game();
    let mut s = new(&d);
    let land = s.resolve("Land").unwrap();
    for g in [(0, 0), (1, 0)] { s.create_land(land, g).unwrap(); }
    let tree = s.create(*b"TREE", "Pine").unwrap();
    let rock = s.create(*b"STAT", "Rock").unwrap();
    let r = s.create_region(land, "Wood", vec![[0.0, 0.0], [8192.0, 0.0], [8192.0, 4096.0], [0.0, 4096.0]]).unwrap();
    assert!(s.plan(r).is_none() && s.seeds(r, &[(0, 0)], 1).is_err());
    let mut p = Plan { crops: vec![Crop { radius: 256, density: 60.0, ..Crop::new(rock, None) }, Crop { band: 700, ..Crop::new(tree, Some(0)) }], priority: 50, alone: true };
    s.set_plan(r, &p).unwrap();
    assert_eq!(s.plan(r).unwrap(), p);
    let steps = s.history().count();
    p.crops[1].density = 45.0;
    s.set_plan(r, &p).unwrap();
    p.crops[1].density = 50.0;
    s.set_plan(r, &p).unwrap();
    assert_eq!(s.history().count(), steps, "подряд — один шаг");
    s.seal();
    // Сохраняется и читается с новыми мастерами.
    let r2 = again(&mut s, &d);
    assert_eq!(r2.plan(r).unwrap(), p);
    assert!(r2.validate().iter().all(|i| i.sev != Severity::Error), "{:?}", r2.validate().iter().map(|i| &i.text).collect::<Vec<_>>());
    let cells = [(0, 0), (1, 0)];
    let v = s.seeds(r, &cells, 3).unwrap();
    let (rocks, trees) = v.iter().partition::<Vec<_>, _>(|x| x.crop == 0);
    assert!(rocks.len() > 40 && trees.len() > 40, "{} {}", rocks.len(), trees.len());
    let t = std::time::Instant::now();
    let new = s.plant(r, &v, &[]).unwrap();
    eprintln!("поставлено {} за {:?}", new.len(), t.elapsed());
    assert_eq!(new.len(), v.len());
    for (k, x) in new.iter().zip(&v) {
        let p = s.placed(*k).unwrap();
        assert_eq!((p.base, s.cell_at(p.cell).unwrap().0), (Some([rock, tree][x.crop]), Some(x.spot.grid())));
        assert!((0..3).all(|i| (p.spot.pos[i] - x.spot.pos[i]).abs() < 0.01));
    }
    // Ещё раз, с другим зерном: прежние уступают место.
    s.seal();
    let w = s.seeds(r, &cells, 4).unwrap();
    assert_ne!(v, w);
    let next = s.plant(r, &w, &new).unwrap();
    assert!(new.iter().all(|k| !s.exists(*k)) && next.iter().all(|k| s.exists(*k)));
    s.undo();
    assert!(new.iter().all(|k| s.exists(*k)) && !s.exists(next[0]));
    // Текстура из списка ложится на землю, а не становится объектом.
    let snow = s.resolve("Snow").unwrap();
    s.set_plan(r, &Plan { crops: vec![Crop { radius: 512, density: 100.0, ..Crop::new(snow, None) }], priority: 50, alone: false }).unwrap();
    let v = s.seeds(r, &cells, 1).unwrap();
    assert!(v.len() > 10 && s.plant(r, &v, &[]).unwrap().is_empty());
    let g = s.open_ground(land, &cells);
    let hit = v.iter().filter(|x| g.texture_at([x.spot.pos[0], x.spot.pos[1]]) == Some(Some(snow))).count();
    assert!(hit * 10 > v.len() * 9, "{hit} из {}", v.len());
}

/// Два мастера, и нужны записи обоих: сначала второго, потом первого. Мастер, добавленный позже, встаёт раньше и
/// сдвигает номера, поэтому взятый до него номер указывал бы на чужую запись.
#[test]
fn numbers_survive_a_master_added_in_the_middle() {
    use fk_core::race::RaceWith;
    use fk_core::strew::{Crop, Plan};
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let name = |n: &str| Sub::new(b"EDID", z(n));
    let form = |f: u32| f.to_le_bytes().to_vec();
    let file = |n: &str, masters: &[&str], groups: Vec<Vec<u8>>| {
        let mut h = Header::new(false, 1.7);
        h.h.flags = F_ESM;
        h.masters = masters.iter().map(|m| m.to_string()).collect();
        let mut o = vec![];
        h.write(&mut o);
        o.extend(groups.concat());
        std::fs::write(d.join(n), o).unwrap();
    };
    file("A.esm", &[], vec![grp(*b"TREE", 0, &[rec(b"TREE", 0x800, 0, &[name("PineA")])])]);
    file("B.esm", &[], vec![grp(*b"TREE", 0, &[rec(b"TREE", 0x800, 0, &[name("PineB")])]), grp(*b"RACE", 0, &[rec(b"RACE", 0x810, 0, &[name("RaceB"), Sub::new(b"DESC", z("")), Sub::new(b"DATA", vec![0; 164])])]), grp(*b"WRLD", 0, &[rec(b"WRLD", 0x9FF, 0, &[name("LandB"), Sub::new(b"DATA", vec![0])])])]);
    // Третий, поздний: список рас, которым подходит причёска, и в нём раса второго.
    file("C.esm", &["B.esm"], vec![grp(*b"FLST", 0, &[rec(b"FLST", 0x0100_0801, 0, &[name("ListC"), Sub::new(b"LNAM", form(0x810))])]), grp(*b"HDPT", 0, &[rec(b"HDPT", 0x0100_0802, 0, &[name("HairC"), Sub::new(b"RNAM", form(0x0100_0801))])])]);
    let order = ["A.esm", "B.esm", "C.esm"].map(String::from);
    let mut s = Session::load(d, &order, ActiveSpec::New { name: "Mine.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let [a, b, race, list, land] = ["PineA", "PineB", "RaceB", "ListC", "LandB"].map(|n| s.resolve(n).unwrap());
    // Регион лежит в мире второго, а растут в нём деревья обоих.
    let r = s.create_region(land, "Mix", vec![[0.0, 0.0], [100.0, 0.0], [0.0, 100.0]]).unwrap();
    s.set_plan(r, &Plan { crops: vec![Crop::new(b, None), Crop::new(a, None)], priority: 1, alone: false }).unwrap();
    assert_eq!(s.plan(r).unwrap().crops.iter().map(|c| c.base).collect::<Vec<_>>(), [Some(b), Some(a)]);
    assert_eq!(s.region(r).unwrap().world, Some(land));
    s.undo();
    s.undo();
    assert!(s.active.records.is_empty());
    let (k, n) = s.create_race("Mixed", race, RaceWith { heads: true }).unwrap();
    assert_eq!((n, s.head_lists(k)), (1, vec![list]), "новая раса стоит в списке под своим номером");
    assert_eq!((s.form_of(k, "ArmorRace"), s.form_of(k, "HeadData.MorphRace").or(s.form_of(k, "MorphRace"))), (Some(race), Some(race)));
    assert!(s.validate().iter().all(|i| i.sev != Severity::Error), "{:?}", s.validate().iter().map(|i| &i.text).collect::<Vec<_>>());
}
