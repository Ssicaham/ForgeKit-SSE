//! Большой мир: наибольшие высоты, перенос и удаление прямоугольника ячеек, карта высот.
use fk_core::land::SIDE;
use fk_core::place::Site;
use fk_core::plugin::*;
use fk_core::session::*;
use fk_core::shift::{Block, Parts, Shift};
use fk_core::sight::Quads;
use fk_core::tops::{quarters, Sheet, Tops};
use fk_core::tree::Val;
use fk_core::world::Spot;
use std::path::{Path, PathBuf};

fn mine(d: &Path) -> Session {
    Session::load(d, &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap()
}
fn spot(x: f32, y: f32, z: f32) -> Spot { Spot { pos: [x, y, z], ..Default::default() } }
fn text(p: &str, t: &str) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Str(t.into()))) }
/// Наклонная земля: высота растёт на восток.
fn slope(s: &mut Session, w: Key, g: (i32, i32), base: f32) {
    if s.grid_cell(w, g).and_then(|c| s.land_of(c)).is_none() { s.create_land(w, g).unwrap(); }
    let mut gr = s.open_ground(w, &[g]);
    let v: Vec<_> = (0..33).flat_map(|y| (0..33).map(move |x| ((g.0 * 32 + x, g.1 * 32 + y), base + x as f32 * 16.0))).collect();
    gr.set_heights(&v);
    s.save_ground(&gr, "склон").unwrap();
}
fn heights(s: &Session, w: Key, g: (i32, i32)) -> Option<Vec<f32>> {
    s.soil(s.land_of(s.grid_cell(w, g)?)?).map(|x| x.heights)
}

/// Все плагины папки.
fn files(d: &Path, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { files(&p, v) } else if p.extension().is_some_and(|x| ["esp", "esm"].iter().any(|y| x.eq_ignore_ascii_case(y))) { v.push(p) }
    }
}
/// Видимость дальней земли, посчитанная CK: читается нашим деревом, у каждой видимой плитки видны все большие, а
/// плитка под самой ячейкой видна всегда. При любом другом порядке детей это бы не сошлось.
#[test]
fn corpus_visibility_is_read_in_the_right_order() {
    let Ok(dir) = std::env::var("FORGEKIT_CORPUS") else { return };
    let q = Quads { corner: (-96, -96), size: 256 };
    let mut all = vec![];
    files(Path::new(&dir), &mut all);
    let (mut n, mut bits) = (0, 0);
    for p in all {
        let b = std::fs::read(&p).unwrap();
        let Ok((_, at)) = Header::read(&b) else { continue };
        let _ = walk(&b, at, |e| {
            let Ev::Rec { h, payload, .. } = e else { return Ok(()) };
            if h.sig != *b"CELL" { return Ok(()) }
            let Ok(subs) = decode_subs(&h, payload) else { return Ok(()) };
            let find = |s: &[u8; 4]| subs.iter().find(|x| x.sig == *s).map(|x| x.data.clone());
            let (Some(g), Some(d)) = (find(b"XCLC"), find(b"TVDT")) else { return Ok(()) };
            let i = |o: usize| i32::from_le_bytes(g[o..o + 4].try_into().unwrap());
            let on: std::collections::HashSet<(i32, (i32, i32))> = q.read(&d).unwrap().into_iter().collect();
            let up = |v: i32, l: i32| (v + 96).div_euclid(l) * l - 96;
            for (l, c) in on.iter().filter(|x| x.0 < 256) { assert!(on.contains(&(l * 2, (up(c.0, l * 2), up(c.1, l * 2)))), "{}: {l} {c:?}", p.display()) }
            assert!(on.contains(&(4, (up(i(0), 4), up(i(4), 4)))), "{}: своя плитка {} {}", p.display(), i(0), i(4));
            (n, bits) = (n + 1, bits + on.len());
            Ok(())
        });
    }
    println!("ячеек с видимостью {n}, видимых плиток {bits}");
    assert!(n >= 100);
}

#[test]
fn max_heights_are_stored_in_cells_and_in_the_world() {
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    slope(&mut s, w, (0, 0), 0.0);
    slope(&mut s, w, (2, -1), 1000.0);
    let cells = s.touched_cells(w);
    assert_eq!(cells.iter().map(|c| c.0).collect::<Vec<_>>(), [(0, 0), (2, -1)]);
    let mut tops = s.bare_tops(w, &cells);
    // Крыша в южной ячейке.
    tops[1].mesh(&[[9000.0, -3000.0, 5000.0], [9100.0, -3000.0, 5000.0], [9000.0, -2900.0, 5000.0]], &[[0, 1, 2]]);
    assert_eq!(s.set_tops(w, &tops).unwrap(), 2);
    let field = s.tops_field(cells[0].1).unwrap();
    assert_eq!((field.len(), &field[..4]), (1028, &128f32.to_le_bytes()[..]), "самый низкий верх — 16, он округлён до 128");
    let sheet = s.tops_sheet(w).unwrap();
    assert_eq!((sheet.lo, sheet.hi), ((0, -1), (2, 0)));
    assert_eq!(sheet.get((0, 0)), quarters(&field));
    assert_eq!(sheet.get((1, 0)), Some([0; 4]), "пустое место");
    assert_eq!(sheet.get((2, -1)).unwrap()[0], 64 + 20, "5000 → 20 шагов по 256");
    // Второй раз писать нечего, отмена одна.
    let rev = s.revision;
    assert_eq!((s.set_tops(w, &tops).unwrap(), s.revision), (0, rev));
    s.undo();
    assert!(s.tops_field(cells[0].1).is_none() && s.tops_sheet(w).is_none());
}

#[test]
fn normals_are_recalculated() {
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    slope(&mut s, w, (0, 0), 0.0);
    assert_eq!(s.renew_normals(w, &[(0, 0), (5, 5)]).unwrap(), 0, "нормали и так верны");
    let k = s.land_of(s.grid_cell(w, (0, 0)).unwrap()).unwrap();
    let good = s.soil(k).unwrap().normals;
    // Чужая программа оставила нормали прежними.
    let r = s.active.records[&k].clone();
    let mut subs = r.subs().unwrap();
    subs.iter_mut().find(|x| x.sig == *b"VNML").unwrap().data = [0u8, 0, 127].repeat(SIDE * SIDE);
    std::sync::Arc::make_mut(&mut s.active.records).insert(k, std::sync::Arc::new(r.with_subs(&subs)));
    assert_eq!(s.renew_normals(w, &[(0, 0)]).unwrap(), 1);
    assert_eq!(s.soil(k).unwrap().normals, good);
}

/// Мир из трёх ячеек с дверью наружу; ячейки переезжают на две клетки к востоку и на 512 вверх.
#[test]
fn a_block_of_cells_moves_with_everything_in_it() {
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let (w, room) = (s.create_world("Island").unwrap(), s.create_cell("Room").unwrap());
    for x in 0..4 { slope(&mut s, w, (x, 0), x as f32 * 512.0); }
    let rock = s.create(*b"STAT", "Rock").unwrap();
    let gate = s.create(*b"DOOR", "Gate").unwrap();
    let a = s.place(rock, Site::World(w), spot(100.0, 200.0, 300.0)).unwrap();
    let stay = s.place(rock, Site::World(w), spot(3.0 * 4096.0 + 50.0, 60.0, 70.0)).unwrap();
    let (out, inn) = (s.place(gate, Site::World(w), spot(4096.0 + 500.0, 500.0, 600.0)).unwrap(), s.place(gate, Site::Cell(room), spot(0.0, 0.0, 0.0)).unwrap());
    s.join_doors(out, inn).unwrap();
    let c0 = s.grid_cell(w, (0, 0)).unwrap();
    s.edit(c0, &[EOp::Add("EditorID".into()), text("EditorID", "Harbor"), EOp::Set("WaterHeight".into(), EVal::Val(Val::F32(64.0)))]).unwrap();
    // Навмеш в первых двух ячейках, сшитый по границе.
    let quad = |x: f32| {
        let mut d = fk_core::nav::Draft::new(fk_core::nav::Home::Cell(None));
        for p in [[x, 0.0], [x + 4096.0, 0.0], [x + 4096.0, 4096.0], [x, 4096.0]] { d.add_vertex([p[0], p[1], 10.0]).unwrap(); }
        d.add_face([0, 1, 2]).unwrap();
        d.add_face([0, 2, 3]).unwrap();
        d
    };
    let (n0, n1, n2) = (s.create_nav(Site::World(w), &quad(0.0)).unwrap(), s.create_nav(Site::World(w), &quad(4096.0)).unwrap(), s.create_nav(Site::World(w), &quad(8192.0)).unwrap());
    let cells: Vec<Key> = (0..3).map(|x| s.grid_cell(w, (x, 0)).unwrap()).collect();
    s.join_navs(&cells).unwrap();
    assert!(s.nav(n1).unwrap().neighbours().contains(&n0) && s.nav(n1).unwrap().neighbours().contains(&n2));
    let before = s.build().unwrap();
    let was = heights(&s, w, (0, 0)).unwrap();
    let old_arrival = s.placed(inn).unwrap().door.unwrap().1.pos;

    // Прямоугольник (0..1, 0) → (2..3, 0): новое место частью занято.
    let go = Shift { world: w, from: Block::new((1, 0), (0, 0)), by: (2, 0), z: 509.0, what: Parts::default(), seam: false };
    let m = s.shift_cells(&go).unwrap();
    assert_eq!((m.refs, m.navs, m.lands, m.cells, m.flat), (2, 2, 2, 2, 0));
    // Высота округлена до шага земли: 512.
    assert_eq!(s.placed(a).unwrap().spot.pos, [8292.0, 200.0, 812.0]);
    assert_eq!(s.cell_at(s.placed(a).unwrap().cell).unwrap().0, Some((2, 0)));
    assert_eq!(s.placed(stay).unwrap().spot.pos[2], 70.0, "что стояло на новом месте, остаётся");
    assert_eq!(heights(&s, w, (2, 0)).unwrap(), was.iter().map(|h| h + 512.0).collect::<Vec<_>>());
    assert!(heights(&s, w, (0, 0)).is_none() && heights(&s, w, (1, 0)).is_none(), "на прежнем месте земли нет");
    let to = s.grid_cell(w, (2, 0)).unwrap();
    let d = s.decode_winner(to).unwrap().1;
    let leaf = |p: &str| fk_core::tree::find(&d.nodes, p).and_then(|n| n.val()).cloned();
    assert_eq!((leaf("EditorID"), leaf("WaterHeight")), (Some(Val::Str("Harbor".into())), Some(Val::F32(576.0))));
    // Дверь: место появления снаружи сдвинулось, комната не тронута.
    let new = s.placed(inn).unwrap().door.unwrap().1.pos;
    assert_eq!((0..3).map(|i| new[i] - old_arrival[i]).collect::<Vec<_>>(), [8192.0, 0.0, 512.0]);
    assert_eq!(s.placed(inn).unwrap().spot.pos, [0.0; 3]);
    // Навмеши остались сшиты друг с другом, а с тем, кто не ехал, — нет.
    let (x, y, z) = (s.nav(n0).unwrap(), s.nav(n1).unwrap(), s.nav(n2).unwrap());
    assert!(x.neighbours().contains(&n1) && y.neighbours() == [n0] && z.neighbours().is_empty(), "{:?} {:?}", y.neighbours(), z.neighbours());
    assert_eq!((x.verts[0], x.home), ([8192.0, 0.0, 522.0], fk_core::nav::Home::World(w, (2, 0))));
    assert_eq!(s.parent(n0).unwrap().0, to);
    // Записанный файл читается так же.
    s.save(&t.path().join("bak"), false).unwrap();
    let r = Session::load(t.path(), &["My.esp".into()], ActiveSpec::Existing("My.esp".into()), "english").unwrap();
    assert_eq!((r.placed(a).unwrap().spot.pos, r.nav(n0).unwrap().verts[0], heights(&r, w, (3, 0))), (s.placed(a).unwrap().spot.pos, x.verts[0], heights(&s, w, (3, 0))));
    s.undo();
    assert_eq!(s.build().unwrap(), before, "одна отмена возвращает всё");
}

/// Перенесённая земля подходит к соседней без щели, и у общей кромки одна высота.
#[test]
fn the_seam_of_moved_land_is_closed() {
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    for x in 0..4 { slope(&mut s, w, (x, 0), if x == 3 { 0.0 } else { 3000.0 }); }
    s.shift_cells(&Shift { world: w, from: Block::new((0, 0), (0, 0)), by: (2, 0), z: 0.0, what: Parts::default(), seam: true }).unwrap();
    let (a, b, c) = (heights(&s, w, (1, 0)).unwrap(), heights(&s, w, (2, 0)).unwrap(), heights(&s, w, (3, 0)).unwrap());
    for y in 0..SIDE {
        assert_eq!((a[y * SIDE + 32], b[y * SIDE + 32]), (b[y * SIDE], c[y * SIDE]), "строка {y}");
    }
    assert_eq!(b[16 * SIDE + 16], 3000.0f32 / 8.0 * 8.0 + 256.0, "середина ячейки прежняя");
    let steep = (0..SIDE).flat_map(|y| (1..SIDE).map(move |x| (x, y))).map(|(x, y)| (b[y * SIDE + x] - b[y * SIDE + x - 1]).abs()).fold(0.0, f32::max);
    assert!(steep <= 1016.0, "{steep}");
}

fn rec(sig: &[u8; 4], id: u32, flags: u32, subs: &[Sub]) -> Vec<u8> {
    let mut b = vec![];
    Rec { h: RecHeader { sig: *sig, flags, form_id: id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }.write(&mut b);
    b
}
/// Чужой мир: своё в нём удаляется совсем, чужое остаётся безвредным.
#[test]
fn foreign_cells_are_cleared_safely() {
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    slope(&mut s, w, (0, 0), 800.0);
    let rock = s.create(*b"STAT", "Rock").unwrap();
    let far = s.place(rock, Site::World(w), spot(100.0, 200.0, 300.0)).unwrap();
    s.save(&t.path().join("bak"), false).unwrap();
    std::fs::rename(t.path().join("My.esp"), t.path().join("Base.esp")).unwrap();
    let mut s = Session::load(t.path(), &["Base.esp".into()], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
    let mut mine = |x: f32| s.place(rock, Site::World(w), spot(x, 0.0, 0.0)).unwrap();
    let (a, b) = (mine(50.0), mine(5000.0));
    // На (1, 0) своя ячейка, в (0, 0) — чужая.
    assert_eq!(key_plugin(s.grid_cell(w, (1, 0)).unwrap()), s.active.idx);
    let (m, e) = s.clear_cells(w, &Block::new((0, 0), (1, 0)), Parts::default()).unwrap();
    assert_eq!((m.refs, m.lands, m.flat, e.gone, e.off), (3, 1, 1, 2, 1));
    assert!(!s.exists(a) && !s.exists(b) && s.placed(far).unwrap().disabled());
    assert_eq!(heights(&s, w, (0, 0)).unwrap(), vec![s.bare_height(w); SIDE * SIDE]);
    assert!(s.grid_cell(w, (1, 0)).is_none() && s.grid_cell(w, (0, 0)).is_some());
    s.undo();
    assert!(s.exists(a) && s.grid_cell(w, (1, 0)).is_some() && !s.placed(far).unwrap().disabled());
    assert!(s.clear_cells(w, &Block::new((50, 50), (60, 60)), Parts::default()).is_err());
    let _ = rec;
}

/// Наибольшие высоты настоящих ячеек игры, которые CK записал в плагины модов: ни один квадрат не ниже нашей земли, а
/// сводка мира следует из ячеек.
#[test]
fn corpus_heights_agree_with_the_creation_kit() {
    let Ok(dir) = std::env::var("FORGEKIT_CORPUS") else { return };
    let mut all = vec![];
    files(Path::new(&dir), &mut all);
    let (mut lands, mut same, mut squares) = (0, 0, 0);
    for p in all {
        let b = std::fs::read(&p).unwrap();
        let Ok((_, n)) = Header::read(&b) else { continue };
        let (mut up, mut cells, mut worlds): (Vec<(i32, [u8; 4])>, std::collections::HashMap<u32, (Option<u32>, (i32, i32), Vec<u8>)>, std::collections::HashMap<u32, Sheet>) = Default::default();
        let _ = walk(&b, n, |e| {
            match e {
                Ev::Group(g) => up.push((g.kind, g.label)),
                Ev::End => drop(up.pop()),
                Ev::Rec { h, payload, .. } => {
                    let at = |kind: i32| up.iter().rev().find(|x| x.0 == kind).map(|x| u32::from_le_bytes(x.1));
                    let Ok(subs) = decode_subs(&h, payload) else { return Ok(()) };
                    let find = |s: &[u8; 4]| subs.iter().find(|x| x.sig == *s).map(|x| x.data.clone());
                    match &h.sig {
                        b"WRLD" => drop(find(b"MHDT").and_then(|d| Sheet::read(&d)).map(|x| worlds.insert(h.form_id, x))),
                        b"CELL" => if let (Some(g), Some(m)) = (find(b"XCLC"), find(b"MHDT")) {
                            let i = |o: usize| i32::from_le_bytes(g[o..o + 4].try_into().unwrap());
                            cells.insert(h.form_id, (at(1), (i(0), i(4)), m));
                        },
                        b"LAND" => if let (Some(c), Some(v)) = (at(6).and_then(|c| cells.get(&c)), find(b"VHGT")) {
                            let mut t = Tops::new(c.1);
                            t.soil(&fk_core::land::Soil { heights: fk_core::land::heights(&v).unwrap(), normals: vec![], colors: None, quads: Default::default() });
                            let low = f32::from_le_bytes(c.2[..4].try_into().unwrap());
                            for (i, z) in t.up.iter().enumerate() {
                                let ck = low + c.2[4 + i] as f32 * 128.0;
                                assert!(ck >= *z, "{}: квадрат {i} у CK ниже земли: {ck} и {z}", p.display());
                                squares += (ck - 128.0 < *z) as usize;
                            }
                            lands += 1;
                        },
                        _ => {}
                    }
                }
            }
            Ok(())
        });
        for (w, g, m) in cells.values() {
            if let Some(q) = w.and_then(|w| worlds.get(&w)).and_then(|s| s.get(*g)) {
                assert_eq!(Some(q), quarters(m), "{} {g:?}", p.display());
                same += 1;
            }
        }
    }
    assert!(lands >= 3 && same >= 9 && squares > 800, "{lands} {same} {squares}");
}

/// Карта высот записывается во многие ячейки сразу: кромки сходятся, у соседей за краем земля прежняя, отмена одна.
#[test]
fn a_heightmap_is_laid_over_many_cells() {
    use fk_core::relief::{Area, Lay, Noise};
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    slope(&mut s, w, (0, 0), 0.0);
    slope(&mut s, w, (4, 1), 700.0);
    let tex = s.create(*b"LTEX", "Grass").unwrap();
    let mut g = s.open_ground(w, &[(0, 0)]);
    g.set_base([100.0, 100.0], Some(tex));
    s.save_ground(&g, "основа").unwrap();
    let (before, neighbour) = (s.build().unwrap(), heights(&s, w, (4, 1)).unwrap());
    let block = Block::new((0, 0), (3, 2));
    let mut m = s.relief(w, &block).unwrap();
    assert_eq!((m.wide, m.tall, m.real.iter().filter(|x| **x).count()), (129, 97, 1));
    assert_eq!((m.at(32, 5), m.at(100, 90)), (512.0, s.bare_height(w)));
    m.add_noise(Area::of(&m), &Noise { amplitude: 3000.0, base: 500.0, size: 9000.0, ..Default::default() }, 1.0, true);
    let l = s.lay_relief(w, &m, None, Lay::default()).unwrap();
    assert_eq!((l.cells, l.new, l.cut), (12, 11, 0));
    // Что записано, то и читается; с округлением до шага и подведённым краем.
    let r = s.relief(w, &block).unwrap();
    assert!((0..60).all(|y| (0..90).all(|x| (r.at(x, y) - m.at(x, y)).abs() <= 4.0)));
    assert!(r.real.iter().all(|x| *x));
    // Соседняя ячейка не тронута, и по кромке высоты и нормали одинаковы.
    assert_eq!(heights(&s, w, (4, 1)).unwrap(), neighbour);
    let soil = |s: &Session, g: (i32, i32)| s.soil(s.land_of(s.grid_cell(w, g).unwrap()).unwrap()).unwrap();
    for (a, b) in [((3, 1), (4, 1)), ((1, 1), (2, 1)), ((0, 0), (1, 0))] {
        let (x, y) = (soil(&s, a), soil(&s, b));
        for i in 0..SIDE { assert_eq!((x.heights[i * SIDE + 32], x.normals[i * SIDE + 32]), (y.heights[i * SIDE], y.normals[i * SIDE]), "{a:?} {b:?} {i}"); }
    }
    // Нормали те же, какие посчитала бы правка кистью; текстуры целы.
    assert_eq!(s.renew_normals(w, &block.grids().collect::<Vec<_>>()).unwrap(), 0);
    assert_eq!(soil(&s, (0, 0)).quads[0].base, Some(tex));
    // Повторная запись ничего не меняет.
    let rev = s.revision;
    assert_eq!((s.lay_relief(w, &r, None, Lay::default()).unwrap().cells, s.revision), (0, rev));
    s.undo();
    assert_eq!(s.build().unwrap(), before);
    // Без создания меняется только та земля, что есть.
    let l = s.lay_relief(w, &m, None, Lay { create: false, ..Default::default() }).unwrap();
    assert_eq!((l.cells, l.new), (1, 0));
    assert_eq!(s.world_block(w), Some(Block::new((0, 0), (4, 1))));
    // Правка другой ячейки, сделанная после чтения карты, не затирается: там карта не менялась.
    let read = s.relief(w, &block).unwrap();
    let mut drawn = read.clone();
    drawn.brush([40.0, 10.0], 3.0, 1.0, |_, _, h, k| h + 400.0 * k);
    slope(&mut s, w, (0, 0), 64.0);
    let kept = heights(&s, w, (0, 0)).unwrap();
    let l = s.lay_relief(w, &drawn, Some(&read), Lay::default()).unwrap();
    assert_eq!((l.cells, l.new, heights(&s, w, (0, 0)).unwrap()), (1, 1, kept));
}

/// Большая карта: 64 × 64 ячейки создаются, пишутся на диск и читаются обратно за секунды.
#[test]
fn a_large_world_is_quick() {
    use fk_core::relief::{Area, Lay, Noise, Relief};
    let t = tempfile::tempdir().unwrap();
    let mut s = mine(t.path());
    let w = s.create_world("Island").unwrap();
    let n = if cfg!(debug_assertions) { 24 } else { 64 };
    let mut m = Relief::flat(Block::new((-n / 2, -n / 2), (n / 2 - 1, n / 2 - 1)), 0.0);
    m.add_noise(Area::of(&m), &Noise::default(), 1.0, true);
    let at = std::time::Instant::now();
    let l = s.lay_relief(w, &m, None, Lay::default()).unwrap();
    let write = at.elapsed().as_secs_f32();
    assert_eq!(l.new, (n * n) as usize);
    let cells: Vec<_> = s.touched_cells(w);
    let tops = s.bare_tops(w, &cells);
    assert_eq!(s.set_tops(w, &tops).unwrap(), cells.len());
    // Перенос четверти мира тоже не должен зависеть от его размера в квадрате.
    let q = Block::new((-n / 2, -n / 2), (-1, -1));
    s.shift_cells(&Shift { world: w, from: q, by: (n, 0), z: 0.0, what: Parts::default(), seam: false }).unwrap();
    let all = at.elapsed().as_secs_f32();
    eprintln!("карта {n}×{n}: запись {write:.2} с, всё вместе {all:.2} с");
    assert!(all < 30.0, "{all}");
    s.save(&t.path().join("bak"), false).unwrap();
    let r = Session::load(t.path(), &["My.esp".into()], ActiveSpec::Existing("My.esp".into()), "english").unwrap();
    assert_eq!(r.map().world(w).unwrap().grid.len(), (n * n) as usize);
}
