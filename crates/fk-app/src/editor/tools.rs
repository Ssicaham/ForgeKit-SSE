//! Сдвиг, поворот и масштаб мышью: только вычисления, без окна и без плагина.
use fk_core::place::{angles, matrix};
use fk_core::session::Key;
use fk_core::world::Spot;
use fk_render::camera::Camera;
use fk_render::strokes::{arrow, circle, Strokes};

type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];

/// Какая ручка на экране: клавиши E, W и 2, как в CK.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gizmo {
    #[default]
    None,
    Move,
    Turn,
    Scale,
}
/// Вдоль чего идёт правка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
    /// Плоскость без этой оси: 0 — YZ, 1 — XZ, 2 — XY.
    Plane(usize),
}
impl Axis {
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
            Axis::Plane(i) => i,
        }
    }
}
const COLORS: [[f32; 4]; 3] = [[0.95, 0.25, 0.2, 1.0], [0.35, 0.85, 0.25, 1.0], [0.3, 0.5, 1.0, 1.0]];

/// Привязка: шаг сетки и угла; ноль — выключена. Сетка может быть привязана к объекту.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snap {
    pub grid: f32,
    /// В градусах.
    pub angle: f32,
    pub to: Option<Spot>,
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn add(a: V3, b: V3, k: f32) -> V3 {
    std::array::from_fn(|i| a[i] + b[i] * k)
}
fn sub(a: V3, b: V3) -> V3 {
    add(a, b, -1.0)
}
fn mul(a: M3, b: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
fn turn(m: M3, v: V3) -> V3 {
    std::array::from_fn(|i| dot(m[i], v))
}
fn back(m: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}
/// Поворот вокруг оси мира на угол в радианах, по часовой стрелке, как считает игра.
fn about(axis: usize, a: f32) -> M3 {
    let mut r = [0.0; 3];
    r[axis] = a;
    matrix(r)
}
/// Оси ручки: мира или самого объекта.
pub fn axes(s: &Spot, local: bool) -> [V3; 3] {
    let m = if local { matrix(s.rot) } else { matrix([0.0; 3]) };
    std::array::from_fn(|i| [m[0][i], m[1][i], m[2][i]])
}

/// Точка плоскости под точкой кадра; `None` — луч идёт мимо.
pub fn on_plane(cam: &Camera, aspect: f32, at: [f32; 2], p: V3, normal: V3) -> Option<V3> {
    let (o, d) = cam.ray(at[0], at[1], aspect);
    let k = dot(d, normal);
    let t = dot(sub(p, o), normal) / k;
    // Почти вдоль плоскости место улетает к горизонту.
    (k.abs() > 0.03 && t > 0.0).then(|| add(o, d, t))
}
/// Ближайшая к лучу точка прямой.
fn on_line(cam: &Camera, aspect: f32, at: [f32; 2], p: V3, axis: V3) -> Option<V3> {
    let (o, d) = cam.ray(at[0], at[1], aspect);
    let (w, b) = (sub(p, o), dot(axis, d));
    let k = 1.0 - b * b;
    (k > 1e-3).then(|| add(p, axis, (b * dot(d, w) - dot(axis, w)) / k))
}
/// На сколько сдвинулась точка `pivot`, если мышь прошла от `from` до `to` (доли кадра).
pub fn drag(cam: &Camera, aspect: f32, from: [f32; 2], to: [f32; 2], pivot: V3, axis: Axis, frame: &[V3; 3]) -> V3 {
    let point = |at: [f32; 2]| match axis {
        Axis::Plane(i) => on_plane(cam, aspect, at, pivot, frame[i]),
        a => on_line(cam, aspect, at, pivot, frame[a.index()]),
    };
    let v = match (point(from), point(to)) {
        (Some(a), Some(b)) => sub(b, a),
        // Плоскость видна с ребра: двигаем в плоскости экрана, сохраняя только разрешённые оси.
        _ => {
            let (r, u, _) = cam.axes();
            let far = dot(sub(pivot, cam.eye()), cam.forward()).max(1.0) / cam.distance.max(1.0);
            let k = cam.span() * if cam.fov > 0.0 { far } else { 1.0 };
            let v = add(r.map(|x| x * (to[0] - from[0]) * aspect * k), u, (from[1] - to[1]) * k);
            match axis {
                Axis::Plane(i) => add(v, frame[i], -dot(v, frame[i])),
                a => frame[a.index()].map(|x| x * dot(v, frame[a.index()])),
            }
        }
    };
    // Вдоль осей мира лишние стороны не меняются совсем: иначе высота дрожала бы в последних знаках.
    let level = (0..3).all(|i| frame[i][i] == 1.0);
    std::array::from_fn(|i| if level && (if let Axis::Plane(p) = axis { p == i } else { axis.index() != i }) { 0.0 } else { v[i] })
}

fn step(x: f32, by: f32) -> f32 {
    if by > 0.0 { (x / by).round() * by } else { x }
}
/// Сдвинуть выбранное на `by`. К сетке встаёт главный объект, остальные идут за ним.
pub fn shift(start: &[(Key, Spot)], main: usize, by: V3, axis: Axis, frame: &[V3; 3], snap: &Snap) -> Vec<(Key, Spot)> {
    let Some((_, m)) = start.get(main) else { return vec![] };
    let mut by = by;
    if snap.grid > 0.0 {
        let to = snap.to.unwrap_or_default();
        let grid = matrix(to.rot);
        // Место в осях сетки: там округляются только те стороны, вдоль которых тащат.
        let want = turn(back(grid), sub(add(m.pos, by, 1.0), to.pos));
        let was = turn(back(grid), sub(m.pos, to.pos));
        let near: V3 = std::array::from_fn(|i| {
            let d = turn(back(grid), frame[axis.index()])[i].abs();
            let free = if matches!(axis, Axis::Plane(_)) { d < 0.99 } else { d > 0.01 };
            if free { step(want[i], snap.grid) } else { was[i] }
        });
        by = sub(add(to.pos, turn(grid, near), 1.0), m.pos);
    }
    start.iter().map(|(k, s)| (*k, Spot { pos: add(s.pos, by, 1.0), ..*s })).collect()
}
/// Повернуть выбранное вокруг главного объекта; `by` — в градусах по часовой стрелке.
pub fn rotate(start: &[(Key, Spot)], main: usize, by: f32, axis: usize, local: bool, snap: &Snap) -> Vec<(Key, Spot)> {
    let Some((_, m)) = start.get(main) else { return vec![] };
    let was = matrix(m.rot);
    let own = m.rot[axis].to_degrees();
    // Вокруг оси мира угол виден прямо в записи, если другие две оси не наклонены: округляем его.
    let flat = axis == 2 && m.rot[0].abs() < 1e-4 && m.rot[1].abs() < 1e-4;
    let by = if snap.angle > 0.0 { if flat { step(own + by, snap.angle) - own } else { step(by, snap.angle) } } else { by };
    let r = about(axis, by.to_radians());
    let r = if local { mul(mul(was, r), back(was)) } else { r };
    start.iter().map(|(k, s)| {
        let pos = add(m.pos, turn(r, sub(s.pos, m.pos)), 1.0);
        let level = s.rot[0].abs() < 1e-4 && s.rot[1].abs() < 1e-4;
        // Стоящий прямо предмет меняет один угол: остальные числа не дрожат от вычислений.
        let rot = if axis == 2 && level { [s.rot[0], s.rot[1], (s.rot[2] + by.to_radians()).rem_euclid(std::f32::consts::TAU)] } else { angles(mul(r, matrix(s.rot))) };
        (*k, Spot { pos: if *k == start[main].0 { s.pos } else { pos }, rot, ..*s })
    }).collect()
}
/// Изменить размер: каждый объект растёт на месте.
pub fn scale(start: &[(Key, Spot)], by: f32) -> Vec<(Key, Spot)> {
    start.iter().map(|(k, s)| (*k, Spot { scale: ((s.scale * by).clamp(0.01, 10.0) * 100.0).round() / 100.0, ..*s })).collect()
}
/// Сколько единиц мира в одной точке экрана на этом месте.
pub fn per_point(cam: &Camera, p: V3, height: f32) -> f32 {
    let far = if cam.fov > 0.0 { dot(sub(p, cam.eye()), cam.forward()).max(1.0) / cam.distance } else { 1.0 };
    cam.span() * far / height.max(1.0)
}
/// Ручка: стрелки, кольца или кубики. `hot` — та, на которую навели.
pub fn gizmo(g: Gizmo, at: V3, frame: &[V3; 3], size: f32, hot: Option<Axis>, out: &mut Strokes) {
    let color = |a: Axis| if hot == Some(a) { [1.0, 0.95, 0.3, 1.0] } else { COLORS[a.index()] };
    let line = [Axis::X, Axis::Y, Axis::Z];
    match g {
        Gizmo::None => {}
        Gizmo::Move | Gizmo::Scale => {
            for a in line {
                let i = a.index();
                out.top_faces.extend(arrow(at, frame[i], frame[(i + 1) % 3], size, size * 0.018, g == Gizmo::Move, color(a)));
            }
            if g == Gizmo::Move {
                for i in 0..3 {
                    let (u, v) = (frame[(i + 1) % 3], frame[(i + 2) % 3]);
                    let p = |a: f32, b: f32| add(add(at, u, size * a), v, size * b);
                    let c = color(Axis::Plane(i));
                    let c = [c[0], c[1], c[2], if hot == Some(Axis::Plane(i)) { 0.7 } else { 0.35 }];
                    let q = [p(0.0, 0.0), p(0.28, 0.0), p(0.28, 0.28), p(0.0, 0.28)];
                    out.top_faces.extend([([q[0], q[1], q[2]], c), ([q[0], q[2], q[3]], c)]);
                }
            }
        }
        Gizmo::Turn => {
            for a in line {
                let i = a.index();
                // Три близкие окружности вместо толстой линии.
                for k in [0.985, 1.0, 1.015] {
                    out.top_lines.extend(circle(at, frame[(i + 1) % 3], frame[(i + 2) % 3], size * 0.8 * k, color(a)));
                }
            }
        }
    }
}
/// Какая часть ручки под указателем. `near` — точность в долях высоты кадра.
pub fn hot(g: Gizmo, cam: &Camera, aspect: f32, mouse: [f32; 2], at: V3, frame: &[V3; 3], size: f32, near: f32) -> Option<Axis> {
    let flat = |p: V3| cam.project(p, aspect).map(|q| [q.0[0] * aspect, q.0[1]]);
    let m = [mouse[0] * aspect, mouse[1]];
    let far = |a: [f32; 2], b: [f32; 2]| {
        let (v, w) = ([b[0] - a[0], b[1] - a[1]], [m[0] - a[0], m[1] - a[1]]);
        let k = ((v[0] * w[0] + v[1] * w[1]) / (v[0] * v[0] + v[1] * v[1]).max(1e-12)).clamp(0.0, 1.0);
        ((w[0] - v[0] * k).powi(2) + (w[1] - v[1] * k).powi(2)).sqrt()
    };
    let line = [Axis::X, Axis::Y, Axis::Z];
    let best = |d: [Option<f32>; 3]| line.into_iter().zip(d).filter_map(|(a, d)| Some((a, d?))).filter(|x| x.1 < near).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
    match g {
        Gizmo::None => None,
        Gizmo::Move | Gizmo::Scale => {
            let arrow = best(std::array::from_fn(|i| Some(far(flat(add(at, frame[i], size * 0.3))?, flat(add(at, frame[i], size))?))));
            if arrow.is_some() || g == Gizmo::Scale {
                return arrow;
            }
            // Уголки плоскостей: ближайший к камере.
            (0..3).filter_map(|i| {
                let p = on_plane(cam, aspect, mouse, at, frame[i])?;
                let v = sub(p, at);
                let inside = [(i + 1) % 3, (i + 2) % 3].iter().all(|k| (0.0..=size * 0.28).contains(&dot(v, frame[*k])));
                inside.then(|| (Axis::Plane(i), dot(sub(p, cam.eye()), cam.forward())))
            }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
        }
        Gizmo::Turn => best(std::array::from_fn(|i| {
            circle(at, frame[(i + 1) % 3], frame[(i + 2) % 3], size * 0.8, [0.0; 4]).filter_map(|(l, _)| Some(far(flat(l[0])?, flat(l[1])?))).min_by(f32::total_cmp)
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORLD: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    fn cam() -> Camera {
        Camera { yaw: 0.0, pitch: 0.8, ..Camera::world([1000.0, 2000.0, 100.0], 800.0) }
    }
    fn at(p: V3) -> Spot {
        Spot { pos: p, ..Default::default() }
    }
    fn near(a: V3, b: V3, by: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < by)
    }

    #[test]
    fn point_under_the_mouse_stays_under_it() {
        let (c, p) = (cam(), [1050.0, 1980.0, 100.0]);
        let from = c.project(p, 1.5).unwrap().0;
        for axis in [Axis::Plane(2), Axis::X, Axis::Y, Axis::Z] {
            let to = [from[0] + 0.1, from[1] - 0.07];
            let d = drag(&c, 1.5, from, to, p, axis, &WORLD);
            let q = add(p, d, 1.0);
            let now = c.project(q, 1.5).unwrap().0;
            match axis {
                Axis::Plane(_) => assert!((now[0] - to[0]).abs() < 1e-3 && (now[1] - to[1]).abs() < 1e-3 && d[2].abs() < 1e-2, "{d:?}"),
                a => assert!((0..3).all(|i| i == a.index() || d[i].abs() < 1e-2) && d[a.index()].abs() > 1.0, "{axis:?} {d:?}"),
            }
        }
        // Камера смотрит вдоль пола: предмет всё равно едет за мышью и остаётся на своей высоте.
        let low = Camera { pitch: 0.0, ..c };
        let d = drag(&low, 1.5, [0.5, 0.5], [0.6, 0.5], low.target, Axis::Plane(2), &WORLD);
        assert!(d[0] > 50.0 && d[2].abs() < 1e-3, "{d:?}");
    }
    #[test]
    fn the_grid_takes_the_main_object_and_the_rest_follow() {
        let start = [(1, at([10.0, 20.0, 5.0])), (2, at([110.0, 25.0, 7.0]))];
        let snap = Snap { grid: 64.0, ..Default::default() };
        let v = shift(&start, 0, [50.0, 30.0, 0.0], Axis::Plane(2), &WORLD, &snap);
        // 60 → 64, 50 → 64; высота не меняется, хотя на сетке не стоит.
        assert_eq!((v[0].1.pos, v[1].1.pos), ([64.0, 64.0, 5.0], [164.0, 69.0, 7.0]));
        assert_eq!(shift(&start, 1, [0.0, 0.0, 30.0], Axis::Z, &WORLD, &snap)[1].1.pos, [110.0, 25.0, 64.0]);
        assert_eq!(shift(&start, 0, [1.0, 2.0, 0.0], Axis::Plane(2), &WORLD, &Snap::default())[0].1.pos, [11.0, 22.0, 5.0]);
        // Сетка повёрнута вместе с объектом, к которому привязана.
        let to = Spot { pos: [1.0, 1.0, 0.0], rot: [0.0, 0.0, 45f32.to_radians()], scale: 1.0 };
        let p = shift(&start[..1], 0, [30.0, 0.0, 0.0], Axis::Plane(2), &WORLD, &Snap { grid: 64.0, to: Some(to), ..Default::default() })[0].1.pos;
        let k = turn(back(matrix(to.rot)), sub(p, to.pos));
        assert!((0..2).all(|i| (k[i] / 64.0 - (k[i] / 64.0).round()).abs() < 1e-4) && (p[2] - 5.0).abs() < 1e-3, "{k:?}");
    }
    #[test]
    fn turning_goes_clockwise_and_carries_the_rest() {
        let start = [(1, at([100.0, 100.0, 0.0])), (2, at([100.0, 150.0, 0.0]))];
        let v = rotate(&start, 0, 90.0, 2, false, &Snap::default());
        // Сосед с севера переходит на восток.
        assert!(v[0].1.pos == start[0].1.pos && near(v[1].1.pos, [150.0, 100.0, 0.0], 1e-3), "{v:?}");
        assert!((v[1].1.rot[2].to_degrees() - 90.0).abs() < 1e-3 && v[1].1.rot[0] == 0.0);
        let bent = [(1, Spot { rot: [0.0, 0.0, 50f32.to_radians()], ..at([0.0; 3]) })];
        let snap = Snap { angle: 45.0, ..Default::default() };
        assert!((rotate(&bent, 0, 5.0, 2, false, &snap)[0].1.rot[2].to_degrees() - 45.0).abs() < 1e-3, "угол встаёт на сетку, а не прибавляет шаг");
        // Вокруг своей оси X: нос предмета (его Y) поднимается, а ось X остаётся на месте.
        let v = rotate(&bent, 0, 30.0, 0, true, &Snap::default())[0].1;
        let (a, b) = (axes(&bent[0].1, true), axes(&v, true));
        assert!(near(a[0], b[0], 1e-4) && !near(a[1], b[1], 0.1), "{b:?}");
        // Полный круг возвращает на место.
        let mut s = bent.to_vec();
        for _ in 0..12 { s = rotate(&s, 0, 30.0, 1, false, &Snap::default()) }
        assert!(axes(&s[0].1, true).iter().zip(axes(&bent[0].1, true)).all(|(a, b)| near(*a, b, 1e-3)));
        assert_eq!(scale(&[(1, Spot { scale: 1.5, ..Default::default() })], 2.0)[0].1.scale, 3.0);
        assert_eq!(scale(&[(1, Spot { scale: 8.0, ..Default::default() })], 2.0)[0].1.scale, 10.0);
    }
    #[test]
    fn handles_are_found_under_the_mouse() {
        // Чуть сбоку: прямо с юга стрелки Y и Z на экране лежат друг на друге.
        let (c, p) = (Camera { yaw: 0.5, ..cam() }, [1000.0, 2000.0, 100.0]);
        let size = per_point(&c, p, 800.0) * 125.0;
        let on = |g, q: V3| hot(g, &c, 1.5, c.project(q, 1.5).unwrap().0, p, &WORLD, size, 0.012);
        assert_eq!(on(Gizmo::Move, add(p, WORLD[0], size * 0.8)), Some(Axis::X));
        assert_eq!(on(Gizmo::Move, add(p, WORLD[2], size * 0.8)), Some(Axis::Z));
        // Уголок пола за стоячим уголком не виден: берётся ближний. Сверху его уже ничто не закрывает.
        let corner = add(add(p, WORLD[0], size * 0.15), WORLD[1], size * 0.15);
        assert_eq!(on(Gizmo::Move, corner), Some(Axis::Plane(1)));
        let above = Camera { pitch: 1.4, ..c };
        let corner = add(add(p, WORLD[0], size * 0.22), WORLD[1], size * 0.1);
        assert_eq!(hot(Gizmo::Move, &above, 1.5, above.project(corner, 1.5).unwrap().0, p, &WORLD, size, 0.012), Some(Axis::Plane(2)));
        assert_eq!(on(Gizmo::Move, add(p, WORLD[0], size * 2.0)), None);
        // Под углом 45° кольца Y и Z на экране совпадают, поэтому смотрим круче.
        let (steep, q) = (Camera { pitch: 1.2, ..c }, add(p, [0.7, -0.714, 0.0], size * 0.8));
        assert_eq!(hot(Gizmo::Turn, &steep, 1.5, steep.project(q, 1.5).unwrap().0, p, &WORLD, size, 0.012), Some(Axis::Z));
        assert_eq!(on(Gizmo::None, p), None);
        // На экране ручка занимает столько точек, сколько просили, на любом расстоянии.
        for far in [200.0, 5000.0] {
            let c = Camera { distance: far, pitch: 0.0, yaw: 0.0, ..c };
            let s = per_point(&c, p, 800.0) * 125.0;
            let (a, b) = (c.project(p, 1.0).unwrap().0, c.project(add(p, WORLD[0], s), 1.0).unwrap().0);
            assert!(((b[0] - a[0]) * 800.0 - 125.0).abs() < 1.0);
        }
        let mut out = Strokes::default();
        gizmo(Gizmo::Move, p, &WORLD, size, Some(Axis::X), &mut out);
        assert!(!out.top_faces.is_empty() && out.top_faces.iter().any(|f| f.1 == [1.0 * 0.75 + 0.25, 0.95, 0.3, 1.0]));
    }
}
