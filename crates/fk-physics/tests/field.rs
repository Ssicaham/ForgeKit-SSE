//! Навмеш и наибольшие высоты сразу многих ячеек на маленьком мире.
use fk_core::grow::Recipe;
use fk_core::nav::{Draft, Home};
use fk_core::place::Site;
use fk_core::relief::{Area, Lay, Noise};
use fk_core::reports::Scope;
use fk_core::session::*;
use fk_core::shift::Block;
use fk_core::world::Spot;
use fk_model::assets::Assets;
use fk_model::making::Course;
use fk_physics::field::{Site as Yard, Store};
use std::path::Path;

fn mine(d: &Path) -> (Session, Key, Vec<((i32, i32), Key)>) {
    let mut s = Session::load(d, &[], ActiveSpec::New { name: "My.esp".into(), light: false, version: 1.7 }, "english").unwrap();
    let w = s.create_world("Island").unwrap();
    // Суша выше воды: мир стоит на нуле.
    let mut m = s.relief(w, &Block::new((0, 0), (2, 1))).unwrap();
    m.add_noise(Area::of(&m), &Noise { amplitude: 500.0, base: 900.0, size: 9000.0, ..Default::default() }, 1.0, true);
    s.lay_relief(w, &m, None, Lay::default()).unwrap();
    let cells = s.touched_cells(w);
    assert_eq!(cells.len(), 6);
    (s, w, cells)
}

#[test]
fn a_whole_world_gets_a_joined_navmesh() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, w, cells) = mine(t.path());
    let keys: Vec<Key> = cells.iter().map(|c| c.1).collect();
    let (a, store, course) = (Assets::open(t.path(), &[]), Store::default(), Course::default());
    // Навмеш, сделанный вручную, перестройка мира не трогает.
    let mut hand = Draft::new(Home::Cell(None));
    for p in [[100.0, 100.0], [900.0, 100.0], [100.0, 900.0]] { hand.add_vertex([p[0], p[1], 900.0]).unwrap(); }
    hand.add_face([0, 1, 2]).unwrap();
    let own = s.create_nav(Site::World(w), &hand).unwrap();
    let todo = s.to_grow(&keys, true, false);
    assert_eq!((todo.len(), todo.contains(&keys[0])), (5, false));
    let work: Vec<_> = cells.iter().copied().filter(|c| todo.contains(&c.1)).collect();
    let recipe = Recipe { cell: 24.0, ..Default::default() };
    let grown = Yard { s: &s, assets: &a, store: &store, course: &course }.grow_world(w, &work, &recipe, true);
    assert_eq!(course.done.load(std::sync::atomic::Ordering::Relaxed), 5);
    let new: Vec<(Key, Draft)> = grown.into_iter().map(|(k, r)| (k, r.unwrap().draft)).collect();
    let (before, steps) = (s.build().unwrap(), s.history().count());
    let j = s.lay_navs(&new, &mut |_| true).unwrap();
    assert_eq!(s.history().count(), steps + 1, "одна отмена на весь мир");
    assert!(j.links > 10, "{j:?}");
    // У каждой пары соседей есть переходы, и ничего не осталось несвязанным.
    let nav = |s: &Session, g: (i32, i32)| s.navs_in(s.grid_cell(w, g).unwrap());
    for (a, b) in [((1, 0), (2, 0)), ((1, 0), (1, 1)), ((0, 1), (1, 1)), ((2, 0), (2, 1))] {
        let far = nav(&s, b);
        assert!(nav(&s, a).iter().any(|k| s.nav(*k).unwrap().neighbours().iter().any(|n| far.contains(n))), "{a:?} и {b:?}");
    }
    for k in &todo { assert!(!s.loose(*k).any(), "{:?}", s.loose(*k)); assert!(s.navs_in(*k).iter().all(|n| s.nav_auto(*n))); }
    assert!(!s.nav_auto(own) && s.nav(own).unwrap().tris.len() == 1);
    // Склон покрыт почти весь: ходить можно везде.
    let area: f32 = todo.iter().flat_map(|c| s.navs_in(*c)).map(|k| { let d = s.draft(k).unwrap(); (0..d.faces.len()).map(|f| fk_core::grow::area(&d, f)).sum::<f32>() }).sum();
    assert!(area > 5.0 * 4096.0 * 4096.0 * 0.95, "{}", area / 4096.0 / 4096.0);
    let audit = s.nav_audit(Scope::Mine);
    assert!(audit.lines.len() >= 6 && audit.lines.iter().filter(|l| l.cells[8] == "да").count() == audit.lines.len() - 1, "{audit:?}");

    // Перестроить можно только то, что построено автоматически; повторно связывать нечего.
    assert_eq!(s.to_grow(&keys, true, false).len(), 5);
    assert_eq!(s.to_grow(&keys, false, false).len(), 0);
    let rev = s.revision;
    assert_eq!((s.finalize(&keys, false, &mut |_| true).unwrap().0, s.revision), (0, rev));
    assert_eq!(s.finalize(&keys, true, &mut |_| true).unwrap().0, 6);
    while s.history().count() > steps { s.undo(); }
    assert_eq!(s.build().unwrap(), before);
    // Остановка не оставляет половины работы.
    assert!(s.lay_navs(&new, &mut |_| false).is_err());
    // Навмеши уже записаны, остановили на связывании.
    let mut n = 0;
    assert!(s.lay_navs(&new, &mut |_| { n += 1; n < 2 }).is_err() && n == 2);
    assert_eq!(s.build().unwrap(), before);
}

/// Три куска в одной ячейке: главный, связанный с соседом и настоящий остров.
#[test]
fn islands_covers_marks_and_parts() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, w, cells) = mine(t.path());
    let square = |x: f32, y: f32, n: f32, z: f32| {
        let mut d = Draft::new(Home::Cell(None));
        for p in [[x, y], [x + n, y], [x + n, y + n], [x, y + n]] { d.add_vertex([p[0], p[1], z]).unwrap(); }
        d.add_face([0, 1, 2]).unwrap();
        d.add_face([0, 2, 3]).unwrap();
        d
    };
    let mut put = |d: &Draft| s.create_nav(Site::World(w), d).unwrap();
    let (main, edge, lone, other) = (put(&square(100.0, 100.0, 2000.0, 900.0)), put(&square(3596.0, 3000.0, 500.0, 900.0)), put(&square(100.0, 3000.0, 300.0, 900.0)), put(&square(4096.0, 3000.0, 500.0, 900.0)));
    let keys: Vec<Key> = cells.iter().map(|c| c.1).collect();
    let here = vec![s.grid_cell(w, (0, 0)).unwrap()];
    assert_eq!(s.loose(here[0]).seams, 1, "{:?}", s.loose(here[0]));
    let r = s.loose_report(&keys);
    assert_eq!(r.lines.len(), 2, "обе стороны границы: {r:?}");
    let (n, j) = s.finalize(&keys, false, &mut |_| true).unwrap();
    assert_eq!((n, j.links), (2, 1));
    assert!(s.nav(edge).unwrap().neighbours() == [other] && s.loose_report(&keys).lines.is_empty());
    // Пометка: без неё «только автоматические» ничего не тронет.
    assert_eq!(s.drop_islands(&here, true).unwrap(), (0, 0));
    assert_eq!((s.mark_auto(&here, true).unwrap(), s.mark_auto(&here, true).unwrap()), (3, 0));
    assert_eq!(s.drop_islands(&here, true).unwrap(), (1, 1));
    assert!(s.nav(lone).is_err() && s.nav(main).is_ok() && s.nav(edge).is_ok());
    // Укрытия.
    s.edit_navs(&[main], "укрытие", |_, d| { fk_core::cover::set(&mut d.faces[0], 0, 8, 0); Ok(()) }).unwrap();
    assert_eq!((s.clear_covers(&keys, false).unwrap(), s.clear_covers(&keys, false).unwrap()), (1, 0));
    assert!(s.nav(main).unwrap().cover.is_empty());
    // Выбранный треугольник становится отдельным навмешем, а переход по разрезу остаётся.
    let new = s.part_nav(main, &[1]).unwrap();
    assert_eq!((s.nav(main).unwrap().tris.len(), s.nav(new).unwrap().tris.len()), (1, 1));
    assert!(s.nav(main).unwrap().neighbours() == [new] && s.nav(new).unwrap().neighbours() == [main]);
    assert!(s.part_nav(new, &[0]).is_err() && s.part_nav(main, &[]).is_err());
    assert_eq!(s.clear_navs(&keys, true).unwrap(), 2, "у отделённого пометки нет");
    assert_eq!(s.clear_navs(&keys, false).unwrap(), 2);
    assert!(s.navs_over(&keys, false).is_empty());
}

#[test]
fn max_heights_follow_the_land() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, w, cells) = mine(t.path());
    let rock = s.create(*b"STAT", "Rock").unwrap();
    s.place(rock, Site::World(w), Spot { pos: [100.0, 100.0, 5000.0], ..Default::default() }).unwrap();
    let (a, store, course) = (Assets::open(t.path(), &[]), Store::default(), Course::default());
    let tops = Yard { s: &s, assets: &a, store: &store, course: &course }.tops(w, &cells);
    // У камня нет модели: остаётся земля.
    assert_eq!(tops, s.bare_tops(w, &cells));
    course.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(Yard { s: &s, assets: &a, store: &store, course: &course }.tops(w, &cells).is_empty());
}
