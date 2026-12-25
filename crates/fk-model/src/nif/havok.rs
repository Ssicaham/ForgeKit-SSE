//! Столкновения: тела, их формы и сочленения. Единица Havok — 69,99 единицы игры.
use super::*;

/// Сколько единиц игры в единице Havok.
pub const UNIT: f32 = 69.991_25;

#[derive(Debug, Clone)]
pub struct Rigid {
    pub shape: Ref,
    /// Слой столкновений: 1 — неподвижное, 4 — мелкие предметы и так далее.
    pub layer: u8,
    /// Место тела относительно узла; у обычного `bhkRigidBody` игра его не использует.
    pub place: Transform,
    pub mass: f32,
    /// Торможение движения и вращения.
    pub damping: [f32; 2],
    pub friction: f32,
    pub restitution: f32,
    pub gravity: f32,
    /// Вид движения: 1–5 и 8 — свободное, 6 — ведомое, 7 — неподвижное.
    pub motion: u8,
    pub joints: Vec<Ref>,
}
impl Rigid {
    pub fn free(&self) -> bool {
        self.mass > 0.0 && matches!(self.motion, 1..=5 | 8)
    }
}

/// Форма в единицах игры.
#[derive(Debug, Clone)]
pub enum Form {
    Ball(f32),
    /// Половины сторон.
    Box(V3),
    Capsule(V3, V3, f32),
    Cylinder(V3, V3, f32),
    /// Выпуклая оболочка точек.
    Hull(Vec<V3>),
    Mesh(Vec<V3>, Vec<[u32; 3]>),
    List(Vec<Ref>),
    Placed(Ref, Transform),
    /// Обёртка: настоящая форма внутри.
    Inside(Ref),
    /// Данные сетки отдельным блоком.
    Strips(Vec<Ref>),
}

/// Место сочленения и его оси в пространстве одного тела.
#[derive(Debug, Clone, Copy, Default)]
pub struct End {
    pub pivot: V3,
    pub axis: V3,
    /// Перпендикуляр к оси.
    pub side: V3,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    Ball,
    /// Углы от и до.
    Hinge(Option<[f32; 2]>),
    /// Конус, затем отклонение от плоскости и закручивание: от и до.
    Ragdoll { cone: f32, plane: [f32; 2], twist: [f32; 2] },
    /// Держит расстояние.
    Rod(f32),
}
#[derive(Debug, Clone)]
pub struct Joint {
    pub bodies: [Ref; 2],
    pub ends: [End; 2],
    pub kind: JointKind,
}

impl Cx<'_> {
    fn v4(&self, r: &mut R) -> Result<V3> {
        let v = r.fs::<4>()?;
        Ok([v[0], v[1], v[2]])
    }
    fn far(&self, r: &mut R) -> Result<V3> {
        Ok(self.v4(r)?.map(|x| x * UNIT))
    }
    /// Поворот (x, y, z, w).
    fn spin(&self, r: &mut R) -> Result<[V3; 3]> {
        let [x, y, z, w] = r.fs::<4>()?;
        Ok(anim::quat([w, x, y, z]))
    }

    pub(super) fn havok(&self, kind: &str, r: &mut R) -> Result<Option<Block>> {
        let form = |f: Form| Block::Form(Box::new(f));
        // Материал и радиус скругления стоят в начале почти каждой формы.
        let head = |r: &mut R| -> Result<f32> {
            r.u32()?;
            Ok(r.f()? * UNIT)
        };
        Ok(Some(match kind {
            "bhkCollisionObject" | "bhkSPCollisionObject" | "bhkBlendCollisionObject" => {
                let (target, _, body) = (r.i32()?, r.u16()?, r.i32()?);
                if kind == "bhkBlendCollisionObject" {
                    r.take(8)?;
                }
                Block::Hit { target, body }
            }
            "bhkRigidBody" | "bhkRigidBodyT" => {
                let shape = r.i32()?;
                let layer = r.u8()?;
                r.take(47)?;
                let place = Transform { t: self.far(r)?, r: self.spin(r)?, s: 1.0 };
                // Скорости, моменты инерции и центр масс.
                r.take(96)?;
                let mass = r.f()?;
                let damping = r.fs()?;
                r.f()?;
                let gravity = r.f()?;
                let friction = r.f()?;
                r.f()?;
                let restitution = r.f()?;
                r.take(12)?;
                let motion = r.u8()?;
                r.take(19)?;
                let joints = r.refs()?;
                r.u16()?;
                Block::Rigid(Box::new(Rigid { shape, layer, place: if kind == "bhkRigidBodyT" { place } else { Transform::default() }, mass, damping, friction, restitution, gravity, motion, joints }))
            }
            "bhkSphereShape" => form(Form::Ball(head(r)?)),
            "bhkBoxShape" => {
                let round = head(r)?;
                r.take(8)?;
                let half = self.far(r)?;
                form(Form::Box(half.map(|x| x + round)))
            }
            "bhkCapsuleShape" => {
                let round = head(r)?;
                r.take(8)?;
                let (a, b) = (self.far(r)?, self.far(r)?);
                form(Form::Capsule(a, b, round))
            }
            "bhkCylinderShape" => {
                let round = head(r)?;
                r.take(8)?;
                let (a, b, radius) = (self.far(r)?, self.far(r)?, r.f()? * UNIT);
                r.take(12)?;
                form(Form::Cylinder(a, b, radius + round))
            }
            "bhkConvexVerticesShape" => {
                head(r)?;
                r.take(24)?;
                let n = r.u32()? as usize;
                let v = r.many(n, 16, |r| self.far(r))?;
                let n = r.u32()? as usize;
                r.many(n, 16, |r| r.take(16).map(|_| ()))?;
                form(Form::Hull(v))
            }
            "bhkListShape" => {
                let all = r.refs()?;
                r.take(28)?;
                let n = r.u32()? as usize;
                r.many(n, 4, |r| r.u32())?;
                form(Form::List(all))
            }
            "bhkTransformShape" | "bhkConvexTransformShape" => {
                let inside = r.i32()?;
                r.take(16)?;
                // Матрица по столбцам: три оси и место.
                let c = [r.fs::<4>()?, r.fs::<4>()?, r.fs::<4>()?, r.fs::<4>()?];
                let t = Transform { t: [c[3][0], c[3][1], c[3][2]].map(|x| x * UNIT), r: std::array::from_fn(|i| std::array::from_fn(|j| c[j][i])), s: 1.0 };
                form(Form::Placed(inside, t))
            }
            "bhkMoppBvTreeShape" => {
                let inside = r.i32()?;
                // Дальше — дерево поиска: для показа и падения оно не нужно.
                r.o = r.b.len();
                form(Form::Inside(inside))
            }
            "bhkCompressedMeshShape" => {
                r.take(52)?;
                form(Form::Inside(r.i32()?))
            }
            "bhkCompressedMeshShapeData" => form(self.packed_mesh(r)?),
            "bhkNiTriStripsShape" => {
                r.take(48)?;
                let all = r.refs()?;
                let n = r.u32()? as usize;
                r.many(n, 4, |r| r.u32())?;
                form(Form::Strips(all))
            }
            "bhkRagdollConstraint" | "bhkLimitedHingeConstraint" | "bhkHingeConstraint" | "bhkBallAndSocketConstraint" | "bhkStiffSpringConstraint" => {
                r.u32()?;
                let bodies = [r.i32()?, r.i32()?];
                r.u32()?;
                let mut ends = [End::default(); 2];
                let kind = match kind {
                    "bhkRagdollConstraint" => {
                        for e in &mut ends {
                            (e.axis, e.side) = (self.v4(r)?, self.v4(r)?);
                            r.take(16)?;
                            e.pivot = self.far(r)?;
                        }
                        let v = r.fs::<6>()?;
                        r.u8()?;
                        JointKind::Ragdoll { cone: v[0], plane: [v[1], v[2]], twist: [v[3], v[4]] }
                    }
                    "bhkLimitedHingeConstraint" | "bhkHingeConstraint" => {
                        for e in &mut ends {
                            (e.axis, e.side) = (self.v4(r)?, self.v4(r)?);
                            r.take(16)?;
                            e.pivot = self.far(r)?;
                        }
                        JointKind::Hinge(if kind == "bhkLimitedHingeConstraint" {
                            let v = r.fs::<3>()?;
                            r.u8()?;
                            Some([v[0], v[1]])
                        } else {
                            None
                        })
                    }
                    _ => {
                        ends[0].pivot = self.far(r)?;
                        ends[1].pivot = self.far(r)?;
                        if kind == "bhkStiffSpringConstraint" { JointKind::Rod(r.f()? * UNIT) } else { JointKind::Ball }
                    }
                };
                Block::Joint(Box::new(Joint { bodies, ends, kind }))
            }
            _ => return Ok(None),
        }))
    }

    /// Сжатая сетка: крупные треугольники как есть, мелкие — кусками со своим началом и поворотом.
    fn packed_mesh(&self, r: &mut R) -> Result<Form> {
        r.take(20)?;
        let (lo, hi) = (self.v4(r)?, self.v4(r)?);
        r.take(2)?;
        for w in [4, 2, 1] {
            let n = r.u32()? as usize;
            r.take(n.checked_mul(w).context(t!("слишком много материалов"))?)?;
        }
        let n = r.u32()? as usize;
        r.take(n.checked_mul(8).context(t!("слишком много материалов"))?)?;
        r.u32()?;
        let n = r.u32()? as usize;
        let turns = r.many(n, 32, |r| Ok(Transform { t: self.v4(r)?, r: self.spin(r)?, s: 1.0 }))?;
        let n = r.u32()? as usize;
        let mut v = r.many(n, 16, |r| self.v4(r))?;
        let n = r.u32()? as usize;
        let mut tris = r.many(n, 12, |r| {
            let t = [r.u16()? as u32, r.u16()? as u32, r.u16()? as u32];
            r.take(6)?;
            Ok(t)
        })?;
        let n = r.u32()? as usize;
        for _ in 0..n {
            let from = self.v4(r)?;
            r.take(6)?;
            let turn = turns.get(r.u16()? as usize).copied().unwrap_or_default();
            let list = |r: &mut R| -> Result<Vec<u16>> {
                let n = r.u32()? as usize;
                r.many(n, 2, |r| r.u16())
            };
            let (at, index, strips) = (list(r)?, list(r)?, list(r)?);
            list(r)?;
            let first = v.len() as u32;
            v.extend(at.chunks_exact(3).map(|p| turn.point(std::array::from_fn(|i| from[i] + p[i] as f32 / 1000.0))));
            let mut rest = index.as_slice();
            for n in strips {
                let (s, tail) = rest.split_at_checked(n as usize).context(t!("полоса длиннее списка"))?;
                let mut t = vec![];
                strip(s, &mut t);
                tris.extend(t.iter().map(|t| t.map(|i| first + i as u32)));
                rest = tail;
            }
            tris.extend(rest.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|i| first + i as u32)));
        }
        r.u32()?;
        let all = v.len() as u32;
        tris.retain(|t| t.iter().all(|i| *i < all));
        // Границы записаны рядом: по ним видно, верно ли собраны куски.
        let near = |p: &V3| (0..3).all(|i| p[i] >= lo[i] - 0.05 && p[i] <= hi[i] + 0.05);
        let out = v.iter().filter(|p| !near(p)).count();
        ensure!(out * 100 <= v.len(), tf!("сетка столкновений вышла за свои границы: {out} точек из {}", v.len()));
        Ok(Form::Mesh(v.into_iter().map(|p| p.map(|x| x * UNIT)).collect(), tris))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(kind: &str, b: &[u8]) -> Block {
        let c = Cx { bs: 100, strings: &[] };
        let mut r = R { b, o: 0 };
        let v = c.havok(kind, &mut r).unwrap().unwrap();
        assert_eq!(r.o, b.len(), "{kind}");
        v
    }
    fn f(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn u(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn h(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn near(a: V3, b: V3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.01)
    }

    #[test]
    fn shapes_are_in_game_units() {
        let Block::Form(b) = read("bhkBoxShape", &[u(&[7]), f(&[0.1]), u(&[0; 2]), f(&[1.0, 2.0, 3.0, 0.0])].concat()) else { panic!() };
        assert!(matches!(*b, Form::Box(x) if near(x, [76.99, 146.98, 216.97])), "{b:?}");
        // Матрица лежит по столбцам: поворот на четверть вокруг Z и сдвиг.
        let m = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        let Block::Form(b) = read("bhkConvexTransformShape", &[u(&[5, 0, 0, 0, 0]), f(&m)].concat()) else { panic!() };
        let Form::Placed(5, t) = *b else { panic!() };
        assert!(near(t.point([10.0, 0.0, 0.0]), [UNIT, 10.0, 0.0]));
    }
    #[test]
    fn chunks_of_a_mesh_are_turned_and_moved() {
        // Кусок повёрнут на четверть вокруг Z и сдвинут; его точки заданы тысячными долями от начала.
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let mesh = |hi: f32| [
            u(&[17, 18, 0, 0]), f(&[0.001]), f(&[0.0, 0.0, 0.0, 0.0]), f(&[hi, 6.0, 1.0, 0.0]), vec![0, 1], u(&[0, 0, 0]), u(&[1, 3, 1]), u(&[0]),
            u(&[1]), f(&[4.0, 5.0, 0.0, 0.0, 0.0, 0.0, q, q]), u(&[3]), f(&[0.0; 4]), f(&[1.0, 0.0, 0.0, 0.0]), f(&[0.0, 1.0, 0.0, 0.0]), u(&[1]), h(&[0, 1, 2]), u(&[0]), h(&[0]),
            u(&[1]), f(&[0.5, 0.0, 0.0, 0.0]), u(&[0]), h(&[0xFFFF, 0]), u(&[12]), h(&[0, 0, 0, 500, 0, 0, 500, 500, 0, 0, 500, 0]), u(&[7]), h(&[0, 1, 2, 3, 0, 2, 3]), u(&[1]), h(&[4]), u(&[0]), u(&[0]),
        ].concat();
        let Block::Form(b) = read("bhkCompressedMeshShapeData", &mesh(4.0)) else { panic!() };
        let Form::Mesh(v, t) = &*b else { panic!() };
        assert_eq!((v.len(), t.as_slice()), (7, &[[0, 1, 2], [3, 4, 5], [5, 4, 6], [3, 5, 6]][..]));
        assert!(near(v[3].map(|x| x / UNIT), [4.0, 5.5, 0.0]) && near(v[4].map(|x| x / UNIT), [4.0, 6.0, 0.0]), "{v:?}");
        // Точки за границами, записанными в самом блоке, означают неверную сборку.
        let c = Cx { bs: 100, strings: &[] };
        assert!(c.havok("bhkCompressedMeshShapeData", &mut R { b: &mesh(2.0), o: 0 }).is_err());
    }
}
