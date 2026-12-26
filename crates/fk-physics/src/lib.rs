//! Падение и столкновения моделей по их собственным формам (Rapier).
//!
//! Точной копией Havok это не будет: его расчёт закрыт. Формы, массы, трение и сочленения берутся из модели, движение
//! считает Rapier. Предположения: части одной связанной фигуры друг с другом не сталкиваются; конус сочленения
//! заменён отклонением по двум осям; ускорение тяжести — 9,81 единицы Havok в секунду за секунду.
#[macro_use]
extern crate fk_lang;
pub mod field;
pub mod pick;
pub mod survey;
pub mod yard;

use fk_model::nif::havok::{End, Form, JointKind, UNIT};
use fk_model::nif::Transform;
use fk_model::particles::inverse;
use fk_model::solid::{Solid, Solids};
use rapier3d::prelude::*;

type V3 = [f32; 3];
type Mat3 = rapier3d::math::Matrix;

fn vec(v: V3) -> Vector {
    Vector::new(v[0] / UNIT, v[1] / UNIT, v[2] / UNIT)
}
fn pose(t: &Transform) -> Pose {
    let col = |i: usize| Vector::new(t.r[0][i], t.r[1][i], t.r[2][i]);
    Pose::from_parts(vec(t.t), Rotation::from_mat3(&Mat3::from_cols(col(0), col(1), col(2))).normalize())
}
fn back(p: &Pose) -> Transform {
    let m = Mat3::from_quat(p.rotation);
    let c = [m.x_axis, m.y_axis, m.z_axis];
    Transform { t: [p.translation.x, p.translation.y, p.translation.z].map(|x| x * UNIT), r: std::array::from_fn(|i| std::array::from_fn(|j| c[j][i])), s: 1.0 }
}
/// Смещение тела от узла: растёт вместе с узлом.
fn offset(s: &Solid) -> Transform {
    let p = &s.rigid.place;
    Transform { t: p.t.map(|x| x * s.home.s), ..*p }
}
/// Место тела: масштаб узла уходит в формы и смещение.
fn body(s: &Solid) -> Transform {
    Transform { s: 1.0, ..s.home }.then(&offset(s))
}

/// Простая форма на своём месте в пространстве тела; `solid` — нужен сплошной предмет, а не поверхность.
fn shape(t: &Transform, f: &Form, scale: f32, solid: bool) -> Option<(Pose, SharedShape)> {
    let at = Transform { t: t.t.map(|x| x * scale), ..*t };
    let k = scale * t.s;
    let v = |p: &V3| vec(p.map(|x| x * k));
    let s = match f {
        Form::Ball(r) => SharedShape::ball((r * k / UNIT).max(1e-4)),
        Form::Box(h) => {
            let h = h.map(|x| (x * k / UNIT).abs().max(1e-4));
            SharedShape::cuboid(h[0], h[1], h[2])
        }
        Form::Capsule(a, b, r) => SharedShape::capsule(v(a), v(b), (r * k / UNIT).max(1e-4)),
        Form::Cylinder(a, b, r) => {
            // Цилиндр библиотеки стоит вдоль Y.
            let (a, b) = (v(a), v(b));
            let axis = b - a;
            let turn = Rotation::from_rotation_arc(Vector::Y, axis.normalize_or(Vector::Y));
            return Some((pose(&at) * Pose::from_parts((a + b) / 2.0, turn), SharedShape::cylinder((axis.length() / 2.0).max(1e-4), (r * k / UNIT).max(1e-4))));
        }
        Form::Hull(p) => return hull(&p.iter().map(v).collect::<Vec<_>>()).map(|(q, s)| (pose(&at) * q, s)),
        Form::Mesh(p, _) if solid => return hull(&p.iter().map(v).collect::<Vec<_>>()).map(|(q, s)| (pose(&at) * q, s)),
        Form::Mesh(p, t) => {
            let ok: Vec<[u32; 3]> = t.iter().copied().filter(|t| t.iter().all(|i| (*i as usize) < p.len())).collect();
            SharedShape::trimesh(p.iter().map(v).collect(), ok).ok()?
        }
        _ => return None,
    };
    Some((pose(&at), s))
}

/// Выпуклая оболочка. Плоская или тоньше сантиметра проваливается сквозь пол: вместо неё берётся ящик по границам точек,
/// не тоньше сантиметра.
fn hull(p: &[Vector]) -> Option<(Pose, SharedShape)> {
    let first = *p.first()?;
    let (lo, hi) = p.iter().fold((first, first), |(a, b), q| (a.min(*q), b.max(*q)));
    if (hi - lo).min_element() >= 0.01 {
        if let Some(s) = SharedShape::convex_hull(p).filter(|s| s.mass_properties(1.0).mass() > 1e-9) {
            return Some((Pose::IDENTITY, s));
        }
    }
    let half = ((hi - lo) / 2.0).max(Vector::splat(0.005));
    Some((Pose::from_parts((lo + hi) / 2.0, Rotation::IDENTITY), SharedShape::cuboid(half.x, half.y, half.z)))
}

/// Каркас форм тела в пространстве его узла: вершины и треугольники.
pub fn wire(s: &Solid) -> (Vec<V3>, Vec<[u32; 3]>) {
    let (mut v, mut tris) = (vec![], vec![]);
    let node = inverse(&s.home).then(&body(s));
    for (t, f) in &s.forms {
        let Some((p, x)) = shape(t, f, s.home.s, false) else { continue };
        let (a, i) = match x.as_typed_shape() {
            TypedShape::Ball(b) => b.to_trimesh(12, 8),
            TypedShape::Cuboid(b) => b.to_trimesh(),
            TypedShape::Capsule(b) => b.to_trimesh(12, 6),
            TypedShape::Cylinder(b) => b.to_trimesh(16),
            TypedShape::ConvexPolyhedron(b) => b.to_trimesh(),
            TypedShape::TriMesh(b) => (b.vertices().to_vec(), b.indices().to_vec()),
            _ => continue,
        };
        let first = v.len() as u32;
        v.extend(a.iter().map(|q| {
            let q = p * *q;
            node.point([q.x, q.y, q.z].map(|x| x * UNIT))
        }));
        tris.extend(i.iter().map(|t| t.map(|i| i + first)));
    }
    (v, tris)
}

/// Поставить тела модели на место `at`. `moves` — свободные тела падают; иначе вся модель стоит.
fn populate(w: &mut PhysicsWorld, solids: &Solids, at: &Transform, moves: bool, own: InteractionGroups) -> Vec<RigidBodyHandle> {
    let placed: Vec<Solid> = solids.all.iter().map(|s| Solid { home: at.then(&s.home), ..s.clone() }).collect();
    let bodies: Vec<RigidBodyHandle> = placed.iter().map(|s| {
        let free = moves && s.rigid.free();
        let b = if free { RigidBodyBuilder::dynamic() } else { RigidBodyBuilder::fixed() };
        let k = |x: f32, or: f32| if x.is_finite() { x.clamp(0.0, 100.0) } else { or };
        let h = w.insert_body(b.pose(pose(&body(s))).linear_damping(k(s.rigid.damping[0], 0.1)).angular_damping(k(s.rigid.damping[1], 0.05)).gravity_scale(if s.rigid.gravity.is_finite() { s.rigid.gravity } else { 1.0 }).ccd_enabled(free).can_sleep(true));
        let shapes: Vec<_> = s.forms.iter().filter_map(|(t, f)| shape(t, f, s.home.s, free)).collect();
        // Масса делится между формами по их объёму.
        let volume: Vec<f32> = shapes.iter().map(|x| x.1.mass_properties(1.0).mass().max(1e-9)).collect();
        let all: f32 = volume.iter().sum();
        for ((p, x), part) in shapes.into_iter().zip(volume) {
            w.insert_collider(ColliderBuilder::new(x).position(p).mass(if free { s.rigid.mass * part / all } else { 0.0 }).friction(k(s.rigid.friction, 0.5)).restitution(k(s.rigid.restitution, 0.0).min(1.0)).collision_groups(own), Some(h));
        }
        h
    }).collect();
    for (a, b, j) in &solids.joints {
        let frame = |e: &End, s: &Solid| {
            let v = |x: V3| Vector::new(x[0], x[1], x[2]);
            let x = v(e.axis).normalize_or(Vector::X);
            let y = (v(e.side) - x * v(e.side).dot(x)).normalize_or(x.any_orthonormal_vector());
            Pose::from_parts(vec(e.pivot.map(|p| p * s.home.s)), Rotation::from_mat3(&Mat3::from_cols(x, y, x.cross(y))))
        };
        let (fa, fb) = (frame(&j.ends[0], &placed[*a]), frame(&j.ends[1], &placed[*b]));
        let order = |v: [f32; 2]| [v[0].min(v[1]), v[0].max(v[1])];
        let ball = || SphericalJointBuilder::new().contacts_enabled(false).local_frame1(fa).local_frame2(fb);
        let g: GenericJoint = match j.kind {
            JointKind::Ragdoll { cone, twist, .. } => ball().limits(JointAxis::AngX, order(twist)).limits(JointAxis::AngY, [-cone, cone]).limits(JointAxis::AngZ, [-cone, cone]).build().into(),
            JointKind::Ball => ball().build().into(),
            JointKind::Hinge(limits) => {
                let mut g = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES).contacts_enabled(false).local_frame1(fa).local_frame2(fb);
                if let Some(l) = limits {
                    g = g.limits(JointAxis::AngX, order(l));
                }
                g.build()
            }
            JointKind::Rod(long) => RopeJointBuilder::new((long / UNIT).max(1e-3)).contacts_enabled(false).local_anchor1(fa.translation).local_anchor2(fb.translation).build().into(),
        };
        w.insert_impulse_joint(bodies[*a], bodies[*b], g);
    }
    bodies
}
/// Новый мир с тяжестью вниз и шагом в шестидесятую секунды.
fn empty() -> PhysicsWorld {
    let mut w = PhysicsWorld::new();
    w.gravity = Vector::new(0.0, 0.0, -9.81);
    w.integration_parameters.dt = STEP;
    // Фигура из многих сочленённых частей без этого растягивается.
    w.integration_parameters.num_solver_iterations = 8;
    w
}

/// Падение модели на пол.
pub struct Fall {
    solids: Solids,
    floor: f32,
    lift: f32,
    world: PhysicsWorld,
    bodies: Vec<RigidBodyHandle>,
    steps: usize,
}
const STEP: f32 = 1.0 / 60.0;
/// Дольше минуты ничего уже не падает.
const MOST: usize = 60 * 60;

impl Fall {
    /// Модель поднимается на `lift` и падает на пол высоты `floor`. `None` — все тела неподвижны.
    pub fn new(solids: Solids, floor: f32, lift: f32) -> Option<Fall> {
        if !solids.free() {
            return None;
        }
        // Если что-то закреплено, поднимать нельзя: сочленения порвутся.
        let lift = if solids.all.iter().all(|s| s.rigid.free()) { lift } else { 0.0 };
        let mut f = Fall { solids, floor, lift, world: PhysicsWorld::new(), bodies: vec![], steps: 0 };
        f.restart();
        Some(f)
    }
    fn restart(&mut self) {
        let mut w = empty();
        let linked = !self.solids.joints.is_empty();
        let own = InteractionGroups::new(Group::GROUP_1, if linked { Group::GROUP_2 } else { Group::ALL }, InteractionTestMode::And);
        let ground = InteractionGroups::new(Group::GROUP_2, Group::ALL, InteractionTestMode::And);
        w.insert(RigidBodyBuilder::fixed().pose(Pose::from_parts(Vector::new(0.0, 0.0, self.floor / UNIT - 0.5), Rotation::IDENTITY)), ColliderBuilder::cuboid(200.0, 200.0, 0.5).collision_groups(ground));
        let up = Transform { t: [0.0, 0.0, self.lift], ..Default::default() };
        self.bodies = populate(&mut w, &self.solids, &up, true, own);
        self.world = w;
        self.steps = 0;
    }
    pub fn solids(&self) -> &Solids {
        &self.solids
    }
    /// Места узлов в этот момент: блок узла, его имя и место.
    pub fn at(&mut self, time: f32) -> Vec<(usize, &str, Transform)> {
        // Малая добавка — от ошибки округления: 0,25 с — это ровно 15 шагов.
        let want = ((time.max(0.0) / STEP + 1e-3) as usize).min(MOST);
        if want < self.steps {
            self.restart();
        }
        while self.steps < want {
            self.world.step();
            self.steps += 1;
        }
        self.solids.all.iter().zip(&self.bodies).map(|(s, h)| {
            // Тело обратно в узел: своё смещение тела и масштаб узла.
            let t = back(self.world.bodies[*h].position()).then(&inverse(&offset(s)));
            (s.node, s.name.as_str(), Transform { s: s.home.s, ..t })
        }).collect()
    }
    /// Всё легло и больше не движется.
    pub fn still(&self) -> bool {
        self.bodies.iter().all(|h| { let b = &self.world.bodies[*h]; b.is_fixed() || b.is_sleeping() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fk_model::nif::havok::{Joint, Rigid};

    fn rigid(mass: f32) -> Rigid {
        Rigid { shape: -1, layer: 4, place: Transform::default(), mass, damping: [0.1, 0.05], friction: 0.5, restitution: 0.0, gravity: 1.0, motion: if mass > 0.0 { 4 } else { 7 }, joints: vec![] }
    }
    fn solid(name: &str, at: V3, mass: f32, f: Form) -> Solid {
        Solid { node: name.len(), name: name.into(), home: Transform { t: at, ..Default::default() }, rigid: rigid(mass), forms: vec![(Transform::default(), f)] }
    }
    fn one(s: Solid) -> Solids {
        Solids { all: vec![s], joints: vec![] }
    }
    fn far(a: V3, b: V3) -> f32 {
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    #[test]
    fn a_box_lands_on_the_floor() {
        // Полый узел вдвое крупнее своей формы: половина стороны 10, в мире — 20.
        let mut s = solid("ящик", [5.0, 6.0, 30.0], 9.0, Form::Box([10.0; 3]));
        s.home.s = 2.0;
        let mut f = Fall::new(one(s), 10.0, 100.0).unwrap();
        let z = |f: &mut Fall, t: f32| { let p = f.at(t)[0].2; assert_eq!(p.s, 2.0); p.t };
        assert_eq!(z(&mut f, 0.0), [5.0, 6.0, 130.0]);
        // За четверть секунды без опоры — g·t²/2 = 0,307 единицы Havok, то есть около 21 единицы игры.
        let quarter = 130.0 - z(&mut f, 0.25)[2];
        assert!((19.0..23.0).contains(&quarter), "{quarter}");
        let end = z(&mut f, 5.0);
        assert!((end[2] - 30.0).abs() < 1.0 && (end[0] - 5.0).abs() < 1.0 && f.still(), "лежит на полу, центр на половину стороны выше: {end:?}");
        // Время можно отмотать, и всё повторится в точности.
        assert_eq!(z(&mut f, 0.25), z(&mut Fall::new(f.solids().clone(), 10.0, 100.0).unwrap(), 0.25));
    }
    #[test]
    fn a_flat_thing_does_not_fall_through() {
        // Все точки в одной плоскости: оболочки из них не выходит.
        let flat = Form::Hull(vec![[0.0; 3], [20.0, 0.0, 0.0], [20.0, 10.0, 0.0], [0.0, 10.0, 0.0]]);
        let mut f = Fall::new(one(solid("клинок", [0.0, 0.0, 40.0], 3.0, flat)), 0.0, 0.0).unwrap();
        let end = f.at(5.0)[0].2.t;
        assert!(end[2].abs() < 2.0 && f.still(), "{end:?}");
        // Объём есть, но толщина меньше миллиметра: таков обломок топорища в игре.
        let corners = (0..8).map(|i| [0.07 * (i & 1) as f32, 11.0 * (i >> 1 & 1) as f32, 0.4 * (i >> 2) as f32]).collect();
        let mut f = Fall::new(one(solid("щепка", [0.0, 0.0, 10.0], 9.0, Form::Hull(corners))), 0.0, 0.0).unwrap();
        let end = f.at(8.0)[0].2.t;
        assert!(end[2].abs() < 2.0 && f.still(), "{end:?}");
    }
    #[test]
    fn a_fixed_thing_does_not_fall() {
        assert!(Fall::new(one(solid("стена", [0.0; 3], 0.0, Form::Box([10.0; 3]))), 0.0, 50.0).is_none());
    }
    #[test]
    fn a_sign_swings_on_its_hinge() {
        // Вывеска торчит вбок от неподвижного столба и висит на шарнире вдоль Y.
        let mut post = solid("столб", [0.0, 0.0, 200.0], 0.0, Form::Ball(1.0));
        let mut sign = solid("вывеска", [50.0, 0.0, 200.0], 2.0, Form::Box([20.0, 2.0, 5.0]));
        (post.node, sign.node) = (1, 2);
        let end = |x: f32| End { pivot: [x, 0.0, 0.0], axis: [0.0, 1.0, 0.0], side: [1.0, 0.0, 0.0] };
        let j = Joint { bodies: [0, 0], ends: [end(0.0), end(-50.0)], kind: JointKind::Hinge(None) };
        let mut f = Fall::new(Solids { all: vec![post, sign], joints: vec![(0, 1, j)] }, 0.0, 70.0).unwrap();
        assert_eq!(f.at(0.0)[1].2.t[2], 200.0, "закреплённое не поднимается");
        let mut low = f32::MAX;
        for i in 0..240 {
            let p = f.at(i as f32 / 60.0)[1].2.t;
            assert!((far(p, [0.0, 0.0, 200.0]) - 50.0).abs() < 2.0 && p[1].abs() < 1.0, "держится на шарнире: {p:?}");
            low = low.min(p[2]);
        }
        assert!((149.0..153.0).contains(&low), "качнулась вниз: {low}");
        assert_eq!(f.at(1.0)[0].2.t, [0.0, 0.0, 200.0]);
    }
    #[test]
    fn a_chain_of_limbs_stays_together() {
        let limb = |i: usize| { let mut s = solid("кость", [0.0, 0.0, 100.0 + 30.0 * i as f32], 5.0, Form::Capsule([0.0, 0.0, -10.0], [0.0, 0.0, 10.0], 4.0)); s.node = i; s };
        let joint = |a: usize| {
            let end = |z: f32| End { pivot: [0.0, 0.0, z], axis: [0.0, 0.0, 1.0], side: [1.0, 0.0, 0.0] };
            (a, a + 1, Joint { bodies: [0, 0], ends: [end(15.0), end(-15.0)], kind: JointKind::Ragdoll { cone: 0.8, plane: [-0.5, 0.5], twist: [-0.3, 0.3] } })
        };
        let mut f = Fall::new(Solids { all: (0..5).map(limb).collect(), joints: (0..4).map(joint).collect() }, 0.0, 20.0).unwrap();
        for t in [0.2, 0.6, 1.0, 2.0, 6.0] {
            let p: Vec<Transform> = f.at(t).iter().map(|x| x.2).collect();
            for w in p.windows(2) {
                assert!(far(w[0].point([0.0, 0.0, 15.0]), w[1].point([0.0, 0.0, -15.0])) < 3.0, "сустав разошёлся в {t} с");
            }
            assert!(p.iter().all(|p| p.t[2] > 2.0), "не проваливается сквозь пол");
        }
    }
    #[test]
    fn wire_follows_the_body_offset() {
        // У тела своё смещение и поворот относительно узла; каркас возвращается в пространство узла.
        let mut s = solid("кубок", [100.0, 0.0, 0.0], 1.0, Form::Box([1.0, 2.0, 3.0]));
        s.rigid.place = Transform { t: [0.0, 0.0, 10.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 1.0 };
        let (v, t) = wire(&s);
        assert_eq!((v.len(), t.len()), (8, 12));
        let hi: V3 = std::array::from_fn(|i| v.iter().map(|p| p[i]).fold(f32::MIN, f32::max));
        assert!(far(hi, [2.0, 1.0, 13.0]) < 1e-3, "{hi:?}");
        // И падающее тело возвращает место узла, а не своё.
        let mut f = Fall::new(one(s), -100.0, 0.0).unwrap();
        assert!(far(f.at(0.0)[0].2.t, [100.0, 0.0, 0.0]) < 1e-3);
        // Вдвое больший узел: и форма, и её смещение вдвое больше, поэтому в пространстве узла каркас прежний.
        let mut big = solid("большой", [0.0; 3], 1.0, Form::Box([1.0, 2.0, 3.0]));
        big.rigid.place.t = [0.0, 0.0, 10.0];
        big.home.s = 2.0;
        let top = wire(&big).0.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!((top - 13.0).abs() < 1e-3, "{top}");
        assert!(far(Fall::new(one(big), -100.0, 0.0).unwrap().at(0.0)[0].2.t, [0.0; 3]) < 1e-3);
        let hull = solid("камень", [0.0; 3], 1.0, Form::Hull(vec![[0.0; 3], [9.0, 0.0, 0.0], [0.0, 9.0, 0.0], [0.0, 0.0, 9.0], [1.0, 1.0, 1.0]]));
        assert_eq!(wire(&hull).0.len(), 4, "точка внутри в оболочку не входит");
    }
}
