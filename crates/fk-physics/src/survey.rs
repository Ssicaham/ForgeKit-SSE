//! Из чего строится навмеш: столкновения сцены, земля и вода — готовыми треугольниками.
use fk_core::grow::Terrain;
use fk_core::land::SIDE;
use fk_core::rivals::{self, Fate};
use fk_core::session::Key;
use fk_core::stage::{Class, Look, Rule, Stage, Thing};
use fk_core::place::matrix;
use fk_core::world::{Spot, CELL};
use fk_model::nif::Transform;
use fk_model::solid::{Solid, Solids};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

type V3 = [f32; 3];

/// Место объекта в мире. NPC стоят прямо, как бы их ни наклонили в записи.
pub fn stand(s: &Spot, class: Class) -> Transform {
    let r = if class == Class::Actor { [0.0, 0.0, s.rot[2]] } else { s.rot };
    Transform { t: s.pos, r: matrix(r), s: s.scale }
}
/// Половины сторон объёма: у портала и плоскости записаны ширина и высота.
pub fn volume_half(v: &fk_core::world::Volume) -> [f32; 3] {
    match v.kind {
        3 => [v.half[0], v.half[1].min(1.0), v.half[2]],
        2 => [v.half[0]; 3],
        _ => v.half,
    }
}
/// Всё, из чего строится навмеш сцены, и нашёлся ли пол у входов. `solids` читает столкновения моделей.
pub fn whole(s: &Stage, square: Option<(i32, i32)>, layers: &FxHashSet<u32>, seeds: &[V3], start: bool, solids: &mut dyn FnMut(&[Arc<Look>]) -> FxHashMap<u64, Arc<Solids>>) -> (Terrain, bool) {
    let mut take = |start: bool| {
        let things = solid_things(s, square, start);
        let known = solids(&looks(&things));
        terrain(s, square, &things, &known, layers, seeds.to_vec(), start)
    };
    let t = take(start);
    // Дом, который игрок ещё не построил: в начале игры у входа нет даже пола. Тогда берём всё, что не выключено само.
    if start && !floored(&t, seeds) { (take(false), true) } else { (t, false) }
}

/// Предмет, его место и тот, вместе с кем он включается.
pub type Stand = (Arc<Look>, Transform, Option<Key>);
/// Есть ли объект в мире: `start` — как в начале игры, иначе смотрим только на его собственный флажок.
fn here(t: &Thing, start: bool) -> bool {
    !t.at.deleted() && if start { t.on } else { !t.at.disabled() }
}
/// Предметы, об которые можно споткнуться: без NPC, значков, того, что лежит и сдвигается, и того, что разобьют:
/// паутины и хрупких стен.
pub fn solid_things(s: &Stage, square: Option<(i32, i32)>, start: bool) -> Vec<Stand> {
    let near = |p: V3| square.is_none_or(|g| {
        // Скала из соседней ячейки может нависать и над этой.
        let reach = CELL * 0.75;
        p[0] > g.0 as f32 * CELL - reach && p[0] < (g.0 + 1) as f32 * CELL + reach && p[1] > g.1 as f32 * CELL - reach && p[1] < (g.1 + 1) as f32 * CELL + reach
    });
    s.things.iter().filter(|t| {
        let l = &t.look;
        l.actor.is_none() && !l.sign && !l.path.is_empty() && !matches!(l.class, Class::Item | Class::Actor) && !(l.breaks && l.class == Class::Activator) && here(t, start) && near(t.at.spot.pos)
    }).map(|t| (t.look.clone(), stand(&t.at.spot, t.look.class), t.at.enable.map(|e| e.0))).collect()
}
/// Модели, у которых нужно спросить столкновения.
pub fn looks(v: &[Stand]) -> Vec<Arc<Look>> {
    let mut l: Vec<Arc<Look>> = v.iter().map(|x| x.0.clone()).collect();
    l.sort_by_key(|l| l.id);
    l.dedup_by_key(|l| l.id);
    l
}
/// Слой того, что движется: решётки, разводные мосты, плиты.
const MOVING: u32 = 2;
/// Поверхности одного предмета в мире. `loose` — и те, что можно сдвинуть.
pub fn body(s: &Solids, at: &Transform, layers: &FxHashSet<u32>, loose: bool) -> (Vec<V3>, Vec<[u32; 3]>) {
    parts(s, at, layers, |x| loose || !x.rigid.free())
}
fn parts(s: &Solids, at: &Transform, layers: &FxHashSet<u32>, want: impl Fn(&Solid) -> bool) -> (Vec<V3>, Vec<[u32; 3]>) {
    let (mut v, mut t) = (vec![], vec![]);
    for x in s.all.iter().filter(|x| layers.contains(&(x.rigid.layer as u32)) && want(x)) {
        let place = at.then(&x.home);
        let (p, k) = crate::wire(x);
        let n = v.len() as u32;
        v.extend(p.iter().map(|p| place.point(*p)));
        t.extend(k.iter().map(|k| k.map(|i| i + n)));
    }
    (v, t)
}
/// Настил это или створка: подвижная часть модели лежит, если её самая тонкая сторона смотрит вверх. Мост и крышка люка
/// останутся под ногами, а дверь, решётка и поворотный круг откроются, что бы ни показывала модель сейчас. Смотрим на
/// всю часть сразу: каждый прут решётки по отдельности тоже «лежит».
fn lies(all: &[&Solid], at: &Transform) -> bool {
    let p: Vec<V3> = all.iter().flat_map(|x| crate::wire(x).0.into_iter().map(|p| x.home.point(p))).collect();
    let size: V3 = std::array::from_fn(|i| p.iter().map(|v| v[i]).fold(f32::MIN, f32::max) - p.iter().map(|v| v[i]).fold(f32::MAX, f32::min));
    let thin = (0..3).min_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap();
    !p.is_empty() && at.r[2][thin].abs() > 0.7
}
/// Есть ли пол хотя бы у половины входов. Если входов нет, спрашивать не о чем.
pub fn floored(t: &Terrain, doors: &[V3]) -> bool {
    doors.iter().filter(|s| t.tris.iter().any(|k| fk_core::nav::height(k.map(|i| t.verts[i as usize]), **s).is_some_and(|z| (z - s[2]).abs() < 64.0))).count() * 2 >= doors.len()
}
/// Двенадцать треугольников ящика.
pub fn block(at: &Transform, half: V3) -> (Vec<V3>, Vec<[u32; 3]>) {
    let v = (0..8).map(|i| at.point(std::array::from_fn(|k| if i >> k & 1 == 0 { -half[k] } else { half[k] }))).collect();
    (v, vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]])
}
/// Собрать всё вместе. `seeds` — места, где появляются вошедшие.
pub fn terrain(s: &Stage, square: Option<(i32, i32)>, things: &[Stand], solids: &FxHashMap<u64, Arc<Solids>>, layers: &FxHashSet<u32>, seeds: Vec<V3>, start: bool) -> Terrain {
    let mut t = Terrain { seeds, ..Default::default() };
    // В начале игры варианты уже разведены; иначе в сцене стоят все сразу, и сравнивать нужно зависимое со всем, что
    // стоит на том же месте.
    let place = |t: &Transform| t.t.map(|x| (x / 4.0).round() as i32);
    let shared: FxHashSet<[i32; 3]> = things.iter().filter(|x| !start && x.2.is_some() && x.0.class == Class::Static).map(|x| place(&x.1)).collect();
    let mut led: Vec<(Option<u64>, V3, Vec<V3>, Vec<[u32; 3]>)> = vec![];
    for (l, at, parent) in things {
        if let Some(b) = solids.get(&l.id) {
            // У двери подвижно всё, даже если файл говорит иначе; у остальных — только слой того, что движется.
            let moves = |x: &Solid| l.class == Class::Door || l.class == Class::Activator && x.rigid.layer as u32 == MOVING;
            let stays = lies(&b.all.iter().filter(|x| moves(x)).collect::<Vec<_>>(), at);
            let (v, k) = parts(b, at, layers, |x| !x.rigid.free() && (stays || !moves(x)));
            // Правило из записи предмета: вместо сложной мебели навмеш обходит простой ящик.
            let (v, k) = match l.rule {
                Rule::Skip => continue,
                Rule::Box if !k.is_empty() && (0..3).all(|i| l.bounds[1][i] > l.bounds[0][i]) => {
                    let mid = Transform { t: std::array::from_fn(|i| (l.bounds[0][i] + l.bounds[1][i]) / 2.0), ..Default::default() };
                    block(&at.then(&mid), std::array::from_fn(|i| (l.bounds[1][i] - l.bounds[0][i]) / 2.0))
                }
                _ => (v, k),
            };
            match parent {
                p if !start && (p.is_some() || l.class == Class::Static && shared.contains(&place(at))) => led.push((*p, at.t, v, k)),
                // Доски поперёк прохода стоят в начале игры, а потом исчезнут. Навмеш в игре уже не перестроить, поэтому он
                // нужен под ними сразу; в навмешах игры так и сделано. То, по чему ходят, остаётся.
                Some(_) if l.class == Class::Static && !rivals::holds(&rivals::Body { parent: *parent, spot: at.t, verts: &v, tris: &k }) => {}
                _ => t.add(&v, &k),
            }
        }
    }
    let fates = rivals::fates(&led.iter().map(|(p, at, v, k)| rivals::Body { parent: *p, spot: *at, verts: v, tris: k }).collect::<Vec<_>>());
    for ((_, _, v, k), f) in led.iter().zip(fates).filter(|x| x.1 != Fate::Drop) {
        let from = t.tris.len();
        t.add(v, k);
        if let Fate::Only(n) = f { t.only.push((from..t.tris.len(), n)) }
    }
    for x in s.things.iter().filter(|x| x.look.class == Class::Collision && here(x, start) && x.at.layer.is_none_or(|l| layers.contains(&l))) {
        if let Some(v) = &x.at.volume {
            let (v, k) = block(&stand(&x.at.spot, Class::Collision), volume_half(v));
            t.add(&v, &k);
        }
    }
    for l in s.land.iter().filter(|l| square.is_none_or(|g| (l.grid.0 - g.0).abs() <= 1 && (l.grid.1 - g.1).abs() <= 1)) {
        let v: Vec<V3> = (0..SIDE * SIDE).map(|i| l.point(i % SIDE, i / SIDE)).collect();
        t.add(&v, &l.triangles(false));
    }
    for (g, z, _) in &s.water {
        t.water.push(match g {
            Some((x, y)) => ([*x as f32 * CELL, *y as f32 * CELL], [(*x + 1) as f32 * CELL, (*y + 1) as f32 * CELL], *z),
            None => ([f32::MIN; 2], [f32::MAX; 2], *z),
        });
    }
    for x in s.things.iter().filter(|x| here(x, start)) {
        if x.look.water.is_some() {
            let (at, [lo, hi]) = (stand(&x.at.spot, x.look.class), x.look.bounds);
            let c: Vec<V3> = (0..4).map(|i| at.point([if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, hi[2]])).collect();
            let end = |k: usize, f: fn(f32, f32) -> f32| c.iter().map(|p| p[k]).reduce(f).unwrap();
            t.water.push(([end(0, f32::min), end(1, f32::min)], [end(0, f32::max), end(1, f32::max)], c[0][2]));
        }
        if square.is_none_or(|g| x.at.spot.grid() == g) {
            match x.look.class {
                Class::Door | Class::Actor => t.seeds.push(x.at.spot.pos),
                Class::Furniture => t.seats.push(x.at.spot.pos),
                _ => {}
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use fk_core::world::Placed;
    use fk_model::nif::havok::{Form, Rigid};
    fn solid(layer: u8, half: V3, at: V3) -> Solid {
        let rigid = Rigid { shape: -1, layer, place: Default::default(), mass: 0.0, damping: [0.0; 2], friction: 0.5, restitution: 0.0, gravity: 1.0, motion: 7, joints: vec![] };
        Solid { node: 0, name: String::new(), home: Transform { t: at, ..Default::default() }, rigid, forms: vec![(Transform::default(), Form::Box(half))] }
    }
    fn blank() -> Stage {
        Stage { area: fk_core::stage::Area::Inside(1), around: 0, revision: 0, things: vec![], cells: vec![], light: None, water: vec![], land: vec![], grass: vec![], far: None, weather: None, grade: None }
    }
    struct Yard { s: Stage, solids: FxHashMap<u64, Arc<Solids>> }
    impl Yard {
        fn new() -> Yard { Yard { s: blank(), solids: Default::default() } }
        fn put(&mut self, class: Class, all: Vec<Solid>, f: impl FnOnce(&mut Look, &mut Thing)) {
            let id = self.s.things.len() as u64 + 1;
            let mut look = Look { id, key: id as Key, sig: *b"STAT", name: String::new(), path: "a.nif".into(), swaps: vec![], actor: None, water: None, bulb: None, class, decal: None, sign: false, bounds: [[0.0; 3]; 2], breaks: false, rule: Rule::Shape };
            let at = Placed { key: id as Key, spot: Spot { scale: 1.0, ..Default::default() }, ..Default::default() };
            let mut t = Thing { at, on: true, look: Arc::new(look.clone()) };
            f(&mut look, &mut t);
            t.look = Arc::new(look);
            self.solids.insert(id, Arc::new(Solids { all, joints: vec![] }));
            self.s.things.push(t);
        }
        fn tris(&self, start: bool) -> usize {
            let layers = (0..64).collect();
            let v = solid_things(&self.s, None, start);
            terrain(&self.s, None, &v, &self.solids, &layers, vec![], start).tris.len()
        }
    }
    const BOX: usize = 12;
    #[test]
    fn gates_open_but_bridges_stay() {
        // Решётка: стоит поперёк прохода, прутья и сверху, и снизу. Ни одного её треугольника в навмеше быть не должно.
        let mut y = Yard::new();
        y.put(Class::Activator, vec![solid(2, [64.0, 5.0, 4.0], [0.0, 0.0, 30.0]), solid(2, [64.0, 5.0, 100.0], [0.0; 3])], |_, _| {});
        assert_eq!(y.tris(true), 0);
        // Мост.
        let mut y = Yard::new();
        y.put(Class::Activator, vec![solid(2, [64.0, 200.0, 8.0], [0.0; 3])], |_, _| {});
        assert_eq!(y.tris(true), BOX);
        // Дверь открывается, крышка люка остаётся полом.
        let mut y = Yard::new();
        y.put(Class::Door, vec![solid(1, [50.0, 4.0, 90.0], [0.0; 3])], |_, _| {});
        assert_eq!(y.tris(true), 0);
        y.put(Class::Door, vec![solid(1, [100.0, 100.0, 6.0], [0.0; 3])], |_, _| {});
        assert_eq!(y.tris(true), BOX);
        // Та же крышка, поставленная на ребро, — уже створка.
        let mut y = Yard::new();
        y.put(Class::Door, vec![solid(1, [100.0, 100.0, 6.0], [0.0; 3])], |_, t| t.at.spot.rot = [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        assert_eq!(y.tris(true), 0);
        // Неподвижный рычаг у стены — обычная преграда.
        let mut y = Yard::new();
        y.put(Class::Activator, vec![solid(1, [5.0, 5.0, 60.0], [0.0; 3])], |_, _| {});
        assert_eq!(y.tris(true), BOX);
    }
    #[test]
    fn webs_break_and_dependent_objects_follow_their_parent() {
        let wall = || vec![solid(20, [100.0, 4.0, 90.0], [0.0; 3])];
        let mut y = Yard::new();
        y.put(Class::Activator, wall(), |l, _| l.breaks = true);
        assert_eq!(y.tris(true), 0);
        // Объект включён сам, но появится только вместе с другим.
        let mut y = Yard::new();
        y.put(Class::Static, wall(), |_, t| t.on = false);
        assert_eq!((y.tris(true), y.tris(false)), (0, BOX));
        // Наоборот: сам выключен, но в начале игры уже стоит.
        let mut y = Yard::new();
        y.put(Class::Static, wall(), |_, t| t.at.flags |= 0x800);
        assert_eq!((y.tris(true), y.tris(false)), (BOX, 0));
    }
    #[test]
    fn of_two_walls_in_one_place_the_open_one_stays() {
        let whole = || vec![solid(1, [100.0, 5.0, 100.0], [0.0, 0.0, 100.0])];
        // Та же стена с проёмом: два куска по бокам.
        let open = || vec![solid(1, [30.0, 5.0, 100.0], [-70.0, 0.0, 100.0]), solid(1, [30.0, 5.0, 100.0], [70.0, 0.0, 100.0])];
        let led = |k: Key| move |_: &mut Look, t: &mut Thing| t.at.enable = Some((k, 0));
        let mut y = Yard::new();
        y.put(Class::Static, whole(), led(71));
        y.put(Class::Static, open(), led(72));
        assert_eq!((y.tris(false), y.tris(true)), (2 * BOX, 0), "в начале игры стоят обе, но любая может исчезнуть");
        // Помост, который появляется и исчезает так же, — пол: он остаётся.
        y.put(Class::Static, vec![solid(1, [100.0, 100.0, 5.0], [0.0; 3])], led(73));
        assert_eq!(y.tris(true), BOX);
        // Общий родитель: детали появляются вместе, это не варианты.
        let mut y = Yard::new();
        y.put(Class::Static, whole(), led(71));
        y.put(Class::Static, open(), led(71));
        assert_eq!(y.tris(false), 3 * BOX);
        // Глухая стоит всегда, а та, что с проёмом, появится: скрипт заменит одну другой.
        let mut y = Yard::new();
        y.put(Class::Static, whole(), |_, _| {});
        y.put(Class::Static, open(), led(72));
        assert_eq!(y.tris(false), 2 * BOX);
        // Обе стоят всегда — это не варианты.
        let mut y = Yard::new();
        y.put(Class::Static, whole(), |_, _| {});
        y.put(Class::Static, open(), |_, _| {});
        assert_eq!(y.tris(false), 3 * BOX);
        // Другое место, другой размер — тоже.
        let mut y = Yard::new();
        y.put(Class::Static, whole(), led(71));
        y.put(Class::Static, open(), |_, t| { t.at.enable = Some((72, 0)); t.at.spot.pos = [0.0, 200.0, 0.0] });
        y.put(Class::Static, vec![solid(1, [100.0, 5.0, 20.0], [0.0, 0.0, 20.0])], led(73));
        y.put(Class::Static, whole(), |_, t| t.at.spot.pos = [0.0, 400.0, 0.0]);
        assert_eq!(y.tris(false), 5 * BOX);
        // Точный повтор той же стены ничего не добавляет.
        y.put(Class::Static, whole(), |_, _| {});
        assert_eq!(y.tris(false), 5 * BOX);
    }
    #[test]
    fn the_record_says_how_an_object_counts() {
        // Стол: тонкая столешница. Ящиком он становится до самого пола.
        let table = || vec![solid(1, [50.0, 50.0, 2.0], [0.0, 0.0, 60.0])];
        let low = |rule: Rule| {
            let mut y = Yard::new();
            y.put(Class::Furniture, table(), |l, t| { l.rule = rule; l.bounds = [[-55.0, -55.0, 0.0], [55.0, 55.0, 62.0]]; t.at.spot.pos = [1000.0, 0.0, 10.0] });
            let layers = (0..64).collect();
            let v = solid_things(&y.s, None, true);
            let t = terrain(&y.s, None, &v, &y.solids, &layers, vec![], true);
            (t.tris.len(), t.verts.iter().map(|p| p[2]).fold(f32::MAX, f32::min), t.verts.iter().map(|p| p[0]).fold(f32::MIN, f32::max))
        };
        assert_eq!(low(Rule::Skip).0, 0);
        assert_eq!(low(Rule::Shape), (BOX, 68.0, 1050.0));
        assert_eq!(low(Rule::Box), (BOX, 10.0, 1055.0));
    }
    #[test]
    fn half_of_the_doors_need_a_floor() {
        let mut t = Terrain::default();
        t.add(&[[0.0; 3], [100.0, 0.0, 0.0], [0.0, 100.0, 0.0]], &[[0, 1, 2]]);
        let (on, off) = ([20.0, 20.0, 10.0], [500.0, 20.0, 0.0]);
        assert!(floored(&t, &[]) && floored(&t, &[on]) && floored(&t, &[on, off]));
        assert!(!floored(&t, &[on, off, off]) && !floored(&t, &[[20.0, 20.0, 90.0]]));
    }
}
