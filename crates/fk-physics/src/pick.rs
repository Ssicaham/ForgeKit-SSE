//! Что под указателем и на что опустится предмет: лучи по видимой форме моделей.
use fk_model::nif::Transform;
use fk_model::particles::inverse;
use fk_model::scene::{Material, Scene, REFRACTION};
use rapier3d::parry::partitioning::BvhNode;
use rapier3d::parry::query::{Ray, RayCast};
use rapier3d::parry::shape::TriMesh;
use rapier3d::prelude::Vector;
use std::sync::OnceLock;

type V3 = [f32; 3];
type Tris = (Vec<V3>, Vec<[u32; 3]>);

/// Форма модели для лучей. Дерево поиска строится, только когда луч впервые прошёл рядом.
#[derive(Default)]
pub struct Shape {
    pub lo: V3,
    pub hi: V3,
    /// Поверхности, на которые можно поставить предмет; свечения и вода лежат отдельно.
    firm: Tris,
    soft: Tris,
    /// Какие из треугольников видны только спереди; пусто — видны все с обеих сторон.
    single: [Vec<bool>; 2],
    trees: OnceLock<[Option<TriMesh>; 2]>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub far: f32,
    pub normal: V3,
}

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
/// Отрезать от многоугольника всё, что за плоскостью `s·p[axis] = far`.
fn cut(p: &[V3], axis: usize, s: f32, far: f32) -> Vec<V3> {
    let d = |q: &V3| far - q[axis] * s;
    let mut out = Vec::with_capacity(p.len() + 1);
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (x, y) = (d(&a), d(&b));
        if x >= 0.0 {
            out.push(a);
        }
        if (x < 0.0) != (y < 0.0) {
            let k = x / (x - y);
            out.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k));
        }
    }
    out
}
fn tree((v, t): &Tris) -> Option<TriMesh> {
    if t.is_empty() {
        return None;
    }
    TriMesh::new(v.iter().map(|p| Vector::new(p[0], p[1], p[2])).collect(), t.clone()).ok()
}

impl Shape {
    pub fn new(s: &Scene) -> Shape {
        let mut out = Shape::default();
        let mut ends: Option<(V3, V3)> = None;
        for m in s.meshes.iter().filter(|m| !m.at.cloud && !m.at.wire) {
            let firm = matches!(&m.material, Material::Lighting { p, .. } if p.flags[0] & REFRACTION == 0) || matches!(m.material, Material::None(_));
            let (v, t) = if firm { &mut out.firm } else { &mut out.soft };
            let first = v.len() as u32;
            let placed = m.placed();
            for p in placed.iter().filter(|p| p.iter().all(|x| x.is_finite())) {
                let (lo, hi) = ends.get_or_insert((*p, *p));
                (0..3).for_each(|i| (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i])));
            }
            // Точка, испорченная в файле, не должна портить всё дерево.
            v.extend(placed.into_iter().map(|p| p.map(|x| if x.is_finite() { x } else { 0.0 })));
            let n = v.len() as u32;
            t.extend(m.tris.iter().map(|t| t.map(|i| i as u32 + first)).filter(|t| t.iter().all(|i| *i < n)));
            let (all, single) = (t.len(), !m.material.two_sided());
            out.single[!firm as usize].resize(all, single);
        }
        (out.lo, out.hi) = ends.unwrap_or_default();
        out
    }
    /// Ящик с такими границами: вместо модели, которая ещё не прочитана или которой нет.
    pub fn block(lo: V3, hi: V3) -> Shape {
        let c = |i: usize| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] });
        let faces = [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
        Shape { lo, hi, firm: ((0..8).map(c).collect(), faces.to_vec()), ..Default::default() }
    }
    /// Земля и другие готовые сетки: точки сразу на своих местах.
    pub fn mesh(v: Vec<V3>, t: Vec<[u32; 3]>) -> Shape {
        let (lo, hi) = v.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), p| (std::array::from_fn(|i| a[i].min(p[i])), std::array::from_fn(|i| b[i].max(p[i]))));
        Shape { lo, hi, firm: (v, t), ..Default::default() }
    }
    /// Части твёрдых поверхностей внутри ящика: многоугольники в осях ящика. `at` — место предмета, `back` переводит
    /// из мира в оси ящика, `half` — половины его сторон.
    pub fn within(&self, at: &Transform, back: &Transform, half: V3) -> Vec<Vec<V3>> {
        let t = back.then(at);
        // Быстрая проверка по границам.
        let c = self.corners(&t);
        if (0..3).any(|i| c.iter().all(|p| p[i] < -half[i]) || c.iter().all(|p| p[i] > half[i])) {
            return vec![];
        }
        let v: Vec<V3> = self.firm.0.iter().map(|p| t.point(*p)).collect();
        self.firm.1.iter().filter_map(|k| {
            let mut poly: Vec<V3> = k.iter().map(|i| v[*i as usize]).collect();
            if (0..3).any(|i| poly.iter().all(|p| p[i] < -half[i]) || poly.iter().all(|p| p[i] > half[i])) {
                return None;
            }
            for i in 0..3 {
                for s in [1.0f32, -1.0] {
                    poly = cut(&poly, i, s, half[i]);
                }
            }
            (poly.len() > 2).then_some(poly)
        }).collect()
    }
    pub fn is_empty(&self) -> bool {
        self.firm.1.is_empty() && self.soft.1.is_empty()
    }
    /// Восемь углов границ на месте предмета.
    pub fn corners(&self, at: &Transform) -> [V3; 8] {
        std::array::from_fn(|i| at.point(std::array::from_fn(|k| if i >> k & 1 == 0 { self.lo[k] } else { self.hi[k] })))
    }
    /// Луч в мире: `d` единичной длины. `firm` — только твёрдые поверхности.
    pub fn ray(&self, at: &Transform, o: V3, d: V3, firm: bool) -> Option<Hit> {
        self.cast(at, o, d, firm, true)
    }
    /// То же, но `backs` говорит, видна ли изнанка: потолок комнаты снаружи не нарисован, и щелчок должен пройти сквозь.
    pub fn cast(&self, at: &Transform, o: V3, d: V3, firm: bool, backs: bool) -> Option<Hit> {
        if self.is_empty() || at.s <= 0.0 {
            return None;
        }
        let back = inverse(at);
        let (a, b) = (back.point(o), back.rot(d).map(|x| x / at.s));
        // Сначала границы: большинство предметов луч не задевает.
        let (mut from, mut to) = (0.0f32, f32::MAX);
        for i in 0..3 {
            let (lo, hi) = (self.lo[i] - 0.01, self.hi[i] + 0.01);
            if b[i].abs() < 1e-12 {
                if a[i] < lo || a[i] > hi {
                    return None;
                }
                continue;
            }
            let (x, y) = ((lo - a[i]) / b[i], (hi - a[i]) / b[i]);
            (from, to) = (from.max(x.min(y)), to.min(x.max(y)));
        }
        if from > to {
            return None;
        }
        let trees = self.trees.get_or_init(|| [tree(&self.firm), tree(&self.soft)]);
        let ray = Ray::new(Vector::new(a[0], a[1], a[2]), Vector::new(b[0], b[1], b[2]));
        let look = |k: usize, t: &TriMesh| {
            let single = &self.single[k];
            if backs || single.is_empty() { return t.cast_local_ray_and_get_normal(&ray, f32::MAX, false) }
            t.bvh().find_best(f32::MAX, |n: &BvhNode, best| n.cast_ray(&ray, best), |i, best| {
                let f = t.triangle(i);
                let back = (f.b - f.a).cross(f.c - f.a).dot(ray.dir) > 0.0;
                if back && single.get(i as usize).is_some_and(|x| *x) { None } else { f.cast_local_ray_and_get_normal(&ray, best, false) }
            }).map(|x| x.1)
        };
        trees[..if firm { 1 } else { 2 }].iter().enumerate().filter_map(|(k, t)| look(k, t.as_ref()?)).min_by(|a, b| a.time_of_impact.total_cmp(&b.time_of_impact)).map(|h| {
            let n = at.rot([h.normal.x, h.normal.y, h.normal.z]);
            // Нормаль всегда смотрит навстречу лучу: стену видно с обеих сторон.
            let k = if n[0] * d[0] + n[1] * d[1] + n[2] * d[2] > 0.0 { -1.0 } else { 1.0 };
            Hit { far: h.time_of_impact, normal: n.map(|x| x * k) }
        })
    }
    /// Самые важные точки низа: по ним предмет ложится на поверхность.
    fn feet(&self, at: &Transform) -> Vec<V3> {
        let v = if self.firm.0.is_empty() { &self.soft.0 } else { &self.firm.0 };
        let mut p: Vec<V3> = v.iter().map(|p| at.point(*p)).collect();
        // Верхняя половина на касание снизу не влияет, а точек бывает десятки тысяч.
        let low = p.iter().map(|p| p[2]).fold(f32::MAX, f32::min);
        let high = p.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        p.retain(|p| p[2] <= low + (high - low) * 0.5 + 0.01);
        p.sort_by(|a, b| a[2].total_cmp(&b[2]));
        let step = p.len().div_ceil(300).max(1);
        // Все самые низкие точки и равномерная выборка остальных.
        p.iter().take(100).chain(p.iter().skip(100).step_by(step)).copied().collect()
    }
}

/// Предмет сцены: его форма и место.
pub type Body<'a> = (&'a Shape, &'a Transform);

/// Ближайшее попадание: номер предмета в списке и само попадание.
pub fn nearest<'a>(all: impl Iterator<Item = (usize, Body<'a>)>, o: V3, d: V3, firm: bool) -> Option<(usize, Hit)> {
    all.filter_map(|(i, (s, t))| Some((i, s.ray(t, o, d, firm)?))).min_by(|a, b| a.1.far.total_cmp(&b.1.far))
}

/// То же, но попадает только в то, что видно на экране: `backs` — показана ли изнанка.
pub fn seen<'a>(all: impl Iterator<Item = (usize, Body<'a>)>, o: V3, d: V3, firm: bool, backs: bool) -> Option<(usize, Hit)> {
    all.filter_map(|(i, (s, t))| Some((i, s.cast(t, o, d, firm, backs)?))).min_by(|a, b| a.1.far.total_cmp(&b.1.far))
}

/// На сколько опустить предмет, чтобы он лёг на то, что под ним. Меньше нуля — он уже утонул, и его нужно поднять.
/// `None` — под ним ничего нет.
pub fn fall(what: Body, others: &[Body]) -> Option<f32> {
    let feet = what.0.feet(what.1);
    let top = what.0.corners(what.1).iter().map(|c| c[2]).fold(f32::MIN, f32::max);
    // Лучи идут с верха предмета: так находится и пол, в который он немного вдавлен.
    feet.iter().filter_map(|p| {
        let o = [p[0], p[1], top];
        nearest(others.iter().copied().enumerate(), o, [0.0, 0.0, -1.0], true).map(|h| h.1.far - (top - p[2]))
    }).min_by(f32::total_cmp)
}

/// Направление от одной точки к другой и расстояние.
pub fn between(a: V3, b: V3) -> (V3, f32) {
    let v = sub(b, a);
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (v.map(|x| x / l.max(1e-9)), l)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(t: V3, s: f32) -> Transform {
        Transform { t, s, ..Default::default() }
    }
    /// Потолок комнаты смотрит вниз: сверху его не рисуют, и щелчок должен попасть в то, что под ним.
    #[test]
    fn a_click_goes_through_what_is_not_drawn() {
        use fk_model::nif::{Lighting, Verts};
        use fk_model::scene::Mesh;
        let sheet = |z: f32, down: bool, both: bool, glow: bool| {
            let p = Lighting { flags: [if glow { REFRACTION } else { 0 }, if both { 0x10 } else { 0 }], ..Default::default() };
            let tris = if down { vec![[0, 2, 1], [0, 3, 2]] } else { vec![[0, 1, 2], [0, 2, 3]] };
            Mesh { name: String::new(), world: Transform::default(), verts: Verts { pos: vec![[-50.0, -50.0, z], [50.0, -50.0, z], [50.0, 50.0, z], [-50.0, 50.0, z]], ..Default::default() }, tris, material: Material::Lighting { p, textures: vec![] }, alpha: None, bones: vec![], parts: vec![], billboard: None, hang: None, at: Default::default() }
        };
        let room = |v: Vec<Mesh>| Shape::new(&Scene { meshes: v, ..Default::default() });
        let id = Transform::default();
        let far = |s: &Shape, z: f32, dir: f32, backs: bool| s.cast(&id, [5.0, 3.0, z], [0.0, 0.0, dir], false, backs).map(|h| h.far.round());
        // Пол на нуле, потолок на 100.
        let s = room(vec![sheet(0.0, false, false, false), sheet(100.0, true, false, false)]);
        assert_eq!([far(&s, 300.0, -1.0, false), far(&s, 300.0, -1.0, true)], [Some(300.0), Some(200.0)]);
        // Изнутри потолок виден, а пол снизу — нет.
        assert_eq!([far(&s, 50.0, 1.0, false), far(&s, -50.0, 1.0, false), far(&s, -50.0, 1.0, true)], [Some(50.0), Some(150.0), Some(50.0)]);
        // Двусторонний потолок закрывает; порядок форм и прозрачные формы счёта не сбивают.
        let s = room(vec![sheet(100.0, true, true, false), sheet(0.0, false, false, false)]);
        assert_eq!(far(&s, 300.0, -1.0, false), Some(200.0));
        let s = room(vec![sheet(150.0, true, false, true), sheet(100.0, true, false, false), sheet(40.0, true, true, true), sheet(0.0, false, false, false)]);
        assert_eq!(far(&s, 300.0, -1.0, false), Some(260.0));
        // Земля и заготовки видны с обеих сторон.
        let g = Shape::block([-10.0; 3], [10.0; 3]);
        assert_eq!([far(&g, 60.0, -1.0, false), far(&g, 0.0, 1.0, false)], [Some(50.0), Some(10.0)]);
    }
    #[test]
    fn a_box_cuts_out_a_piece_of_a_surface() {
        // Пол 200×200 и ящик 20×20×20 над его серединой, повёрнутый вокруг вертикали.
        let floor = Shape::mesh(vec![[-100.0, -100.0, 0.0], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]]);
        let (sn, c) = 0.5f32.sin_cos();
        let at = Transform { t: [30.0, 20.0, 5.0], r: [[c, -sn, 0.0], [sn, c, 0.0], [0.0, 0.0, 1.0]], s: 1.0 };
        let v = floor.within(&Transform::default(), &inverse(&at), [10.0; 3]);
        let area: f32 = v.iter().map(|p| (0..p.len()).map(|i| { let (a, b) = (p[i], p[(i + 1) % p.len()]); a[0] * b[1] - b[0] * a[1] }).sum::<f32>() / 2.0).sum();
        assert!((area - 400.0).abs() < 0.1, "{area}");
        assert!(v.iter().flatten().all(|p| (p[2] + 5.0).abs() < 1e-3 && p[0].abs() < 10.001 && p[1].abs() < 10.001));
        assert!(floor.within(&Transform::default(), &inverse(&Transform { t: [0.0, 0.0, 30.0], ..Default::default() }), [10.0; 3]).is_empty());
    }
    #[test]
    fn ray_finds_the_nearest_thing_where_it_stands() {
        let cube = Shape::block([-1.0; 3], [1.0; 3]);
        // Повёрнут на 90° вокруг Z и вытянут в файле по X: в мире он вытянут по Y.
        let long = Shape::block([-10.0, -1.0, -1.0], [10.0, 1.0, 1.0]);
        let turned = Transform { t: [100.0, 0.0, 0.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 2.0 };
        let (a, b) = (at([50.0, 0.0, 0.0], 3.0), turned);
        let all = || [(0, (&cube, &a)), (1, (&long, &b))].into_iter();
        let (i, h) = nearest(all(), [0.0; 3], [1.0, 0.0, 0.0], false).unwrap();
        assert!(i == 0 && (h.far - 47.0).abs() < 1e-3 && h.normal == [-1.0, 0.0, 0.0], "{h:?}");
        // Мимо первого, по второму: он достаёт до ±20 по Y.
        let (i, h) = nearest(all(), [0.0, 19.0, 0.0], [1.0, 0.0, 0.0], false).unwrap();
        assert!(i == 1 && (h.far - 98.0).abs() < 1e-3);
        assert!(nearest(all(), [0.0, 21.0, 0.0], [1.0, 0.0, 0.0], false).is_none() && nearest(all(), [0.0; 3], [-1.0, 0.0, 0.0], false).is_none());
        // Изнутри видна обратная сторона, и нормаль смотрит на того, кто смотрит.
        let h = cube.ray(&a, [50.0, 0.0, 0.0], [0.0, 0.0, 1.0], false).unwrap();
        assert!((h.far - 3.0).abs() < 1e-3 && h.normal == [0.0, 0.0, -1.0]);
        assert!(Shape::default().ray(&a, [0.0; 3], [1.0, 0.0, 0.0], false).is_none());
    }
    #[test]
    fn things_land_on_what_is_below() {
        let (floor, table, cup) = (Shape::block([-500.0, -500.0, -10.0], [500.0, 500.0, 0.0]), Shape::block([-30.0, -30.0, 0.0], [30.0, 30.0, 40.0]), Shape::block([-2.0, -2.0, 0.0], [2.0, 2.0, 8.0]));
        let zero = at([0.0; 3], 1.0);
        let others = [(&floor, &zero), (&table, &zero)];
        let fall = |p: V3| fall((&cup, &at(p, 1.0)), &others);
        assert_eq!(fall([0.0, 0.0, 100.0]), Some(60.0));
        assert_eq!(fall([200.0, 0.0, 100.0]), Some(100.0));
        // Край кубка над столом: он остаётся на столе.
        assert_eq!(fall([31.0, 0.0, 100.0]), Some(60.0));
        assert_eq!(fall([0.0, 0.0, 37.0]), Some(-3.0), "утонувший поднимается");
        assert_eq!(fall([9000.0, 0.0, 0.0]), None);
    }
}
