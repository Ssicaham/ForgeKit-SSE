//! Физика в сцене: выбранные предметы падают и сталкиваются с соседями и землёй. Это «Run Havok Sim» из CK.
use crate::{back, body, empty, populate, vec, V3};
use fk_model::nif::Transform;
use fk_model::particles::inverse;
use fk_model::solid::Solids;
use rapier3d::prelude::*;

/// Предмет сцены: его тела и место.
pub type Thing<'a> = (&'a Solids, Transform);

/// Медленнее этого — не удар, а дрожание лежащего предмета: 20 сантиметров в секунду.
const HIT: f32 = 0.2;

pub struct Yard {
    world: PhysicsWorld,
    /// Главное тело каждого падающего предмета и место предмета относительно него.
    movers: Vec<Option<(Vec<RigidBodyHandle>, Transform, Transform)>>,
    /// Начало отсчёта: вдали от начала мира у чисел мало знаков.
    origin: V3,
    /// Тела тех, кто ещё не проснулся.
    asleep: Vec<Vec<RigidBodyHandle>>,
}
impl Yard {
    /// `free` падают, `fixed` стоят; `ground` — готовые сетки в мире.
    pub fn new(free: &[Thing], fixed: &[Thing], ground: &[(Vec<V3>, Vec<[u32; 3]>)]) -> Yard {
        let n = free.len().max(1) as f32;
        let origin: V3 = std::array::from_fn(|i| free.iter().map(|f| f.1.t[i]).sum::<f32>() / n);
        let near = |t: &Transform| Transform { t: std::array::from_fn(|i| t.t[i] - origin[i]), ..*t };
        let mut world = empty();
        let rest = InteractionGroups::new(Group::GROUP_2, Group::ALL, InteractionTestMode::And);
        for (s, at) in fixed {
            populate(&mut world, s, &near(at), false, rest);
        }
        for (v, t) in ground.iter().filter(|g| !g.1.is_empty()) {
            let v = v.iter().map(|p| vec(std::array::from_fn(|i| p[i] - origin[i]))).collect();
            if let Ok(c) = ColliderBuilder::trimesh(v, t.clone()) {
                world.insert_collider(c.collision_groups(rest), None);
            }
        }
        let movers = free.iter().enumerate().map(|(i, (s, at))| {
            let at = near(at);
            // Части одного предмета друг с другом не сталкиваются, а разные предметы — сталкиваются.
            let own = Group::from_bits_truncate(1 << (2 + i % 30));
            let groups = if s.joints.is_empty() { rest } else { InteractionGroups::new(own, Group::ALL & !own, InteractionTestMode::And) };
            let main = s.all.iter().position(|x| x.rigid.free())?;
            let all = populate(&mut world, s, &at, true, groups);
            let mut first = s.all[main].clone();
            first.home = at.then(&first.home);
            let first = body(&first);
            let handles = std::iter::once(all[main]).chain(all.iter().copied().filter(|h| *h != all[main])).collect();
            Some((handles, inverse(&first).then(&at), at))
        }).collect();
        Yard { world, movers, origin, asleep: vec![] }
    }
    /// Эти предметы спят, пока их не заденет другой.
    /// Сон самой физики не годится: она будит предмет, едва он коснётся полки, на которой стоит.
    pub fn lull(&mut self, asleep: &[usize]) {
        for i in asleep {
            let Some(Some(m)) = self.movers.get(*i) else { continue };
            // Неподвижные части предмета так и останутся неподвижными.
            let free: Vec<RigidBodyHandle> = m.0.iter().copied().filter(|h| self.world.bodies[*h].is_dynamic()).collect();
            for h in &free {
                self.world.bodies[*h].set_body_type(RigidBodyType::Fixed, false);
            }
            self.asleep.push(free);
        }
    }
    /// Разбудить тех, кого коснулось движущееся.
    fn rouse(&mut self, fast: &[RigidBodyHandle]) {
        let w = &mut self.world;
        self.asleep.retain(|bodies| {
            let hit = bodies.iter().flat_map(|h| w.bodies[*h].colliders()).any(|c| w.narrow_phase.contact_pairs_with(*c).any(|p| {
                let other = if p.collider1 == *c { p.collider2 } else { p.collider1 };
                p.has_any_active_contact() && w.colliders.get(other).and_then(|o| o.parent()).is_some_and(|b| fast.contains(&b))
            }));
            if hit {
                bodies.iter().for_each(|h| w.bodies[*h].set_body_type(RigidBodyType::Dynamic, true));
            }
            !hit
        });
    }
    /// Есть ли чему падать.
    pub fn any(&self) -> bool {
        self.movers.iter().any(|m| m.is_some())
    }
    /// Шаг в шестидесятую секунды.
    pub fn step(&mut self) {
        // Скорость смотрим до шага: ударившись о спящего, предмет останавливается в том же шаге.
        let fast: Vec<RigidBodyHandle> = if self.asleep.is_empty() { vec![] } else {
            self.movers.iter().flatten().flat_map(|m| m.0.iter().copied()).filter(|h| { let b = &self.world.bodies[*h]; b.is_dynamic() && b.linvel().length() > HIT }).collect()
        };
        self.world.step();
        if !fast.is_empty() {
            self.rouse(&fast);
        }
    }
    /// Места предметов сейчас; `None` — у предмета нет подвижных тел.
    pub fn places(&self) -> Vec<Option<Transform>> {
        self.movers.iter().map(|m| {
            let (h, local, was) = m.as_ref()?;
            let mut t = back(self.world.bodies[h[0]].position()).then(local);
            (0..3).for_each(|i| t.t[i] += self.origin[i]);
            t.s = was.s;
            Some(t)
        }).collect()
    }
    /// Всё легло.
    pub fn still(&self) -> bool {
        self.movers.iter().flatten().all(|m| m.0.iter().all(|h| { let b = &self.world.bodies[*h]; b.is_fixed() || b.is_sleeping() }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use fk_model::nif::havok::{Form, Rigid};
    use fk_model::solid::Solid;

    fn solids(mass: f32, shift: V3, half: V3) -> Solids {
        let rigid = Rigid { shape: -1, layer: 4, place: Transform { t: shift, ..Default::default() }, mass, damping: [0.1, 0.05], friction: 0.5, restitution: 0.0, gravity: 1.0, motion: if mass > 0.0 { 4 } else { 7 }, joints: vec![] };
        Solids { all: vec![Solid { node: 0, name: "тело".into(), home: Transform::default(), rigid, forms: vec![(Transform::default(), Form::Box(half))] }], joints: vec![] }
    }
    fn at(t: V3, s: f32) -> Transform {
        Transform { t, s, ..Default::default() }
    }
    fn run(y: &mut Yard) -> Vec<Transform> {
        for _ in 0..600 {
            y.step();
            if y.still() { break }
        }
        assert!(y.still(), "не легло за десять секунд");
        y.places().into_iter().map(|p| p.unwrap()).collect()
    }

    #[test]
    fn things_fall_on_their_neighbours_and_on_the_ground() {
        // Ось кубка у дна, тело — на 8 выше. Стол вдали от начала мира, масштаб кубка — 2.
        let (cup, table) = (solids(2.0, [0.0, 0.0, 8.0], [4.0, 4.0, 8.0]), solids(0.0, [0.0, 0.0, 20.0], [40.0, 40.0, 20.0]));
        let far = [90_000.0, -70_000.0, 300.0];
        let p = |x: f32, y: f32, z: f32| [far[0] + x, far[1] + y, far[2] + z];
        let ground = vec![(vec![p(-900.0, -900.0, 0.0), p(900.0, -900.0, 0.0), p(900.0, 900.0, 0.0), p(-900.0, 900.0, 0.0)], vec![[0, 1, 2], [0, 2, 3]])];
        let mut y = Yard::new(&[(&cup, at(p(0.0, 0.0, 90.0), 2.0)), (&cup, at(p(300.0, 0.0, 90.0), 1.0))], &[(&table, at(p(0.0, 0.0, 0.0), 1.0))], &ground);
        assert!(y.any());
        let start = y.places();
        assert!((0..3).all(|i| (start[0].unwrap().t[i] - p(0.0, 0.0, 90.0)[i]).abs() < 0.02));
        let v = run(&mut y);
        // Первый — на столе высотой 40, второй — на земле.
        assert!((v[0].t[2] - far[2] - 40.0).abs() < 1.5 && v[0].s == 2.0, "{:?}", v[0]);
        assert!((v[1].t[2] - far[2]).abs() < 1.5 && (v[1].t[0] - far[0] - 300.0).abs() < 3.0, "{:?}", v[1]);
    }
    #[test]
    fn sleepers_wait_until_they_are_hit() {
        let a = solids(5.0, [0.0; 3], [10.0; 3]);
        let ground = vec![(vec![[-900.0, -900.0, 0.0], [900.0, -900.0, 0.0], [900.0, 900.0, 0.0], [-900.0, 900.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]])];
        // Оба висят в воздухе: один спит в стороне, на второй сверху падает третий.
        let things = [(&a, at([300.0, 0.0, 60.0], 1.0)), (&a, at([0.0, 0.0, 60.0], 1.0)), (&a, at([2.0, 0.0, 120.0], 1.0))];
        let mut y = Yard::new(&things, &[], &ground);
        y.lull(&[0, 1]);
        for _ in 0..600 { y.step(); }
        let v: Vec<f32> = y.places().into_iter().map(|p| p.unwrap().t[2]).collect();
        assert!((v[0] - 60.0).abs() < 1e-3 && v[1] < 32.0 && v[2] < 60.0, "{v:?}");
    }
    #[test]
    fn a_leaning_row_stands_until_it_is_hit() {
        // Наклонённая «книга» касается пола и соседки: сама по себе упала бы, но её никто не трогал.
        let book = solids(1.0, [0.0; 3], [2.0, 10.0, 14.0]);
        let ground = vec![(vec![[-900.0, -900.0, 0.0], [900.0, -900.0, 0.0], [900.0, 900.0, 0.0], [-900.0, 900.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]])];
        let (s, c) = 0.5f32.sin_cos();
        let lean = Transform { t: [0.0, 0.0, 13.0], r: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]], s: 1.0 };
        let things = [(&book, lean), (&book, at([12.0, 0.0, 14.0], 1.0))];
        let fall = |lull: bool| {
            let mut y = Yard::new(&things, &[], &ground);
            if lull { y.lull(&[0, 1]) }
            for _ in 0..300 { y.step(); }
            y.places()[0].unwrap()
        };
        assert_eq!(fall(true).t, lean.t);
        assert!((0..3).any(|i| (fall(false).t[i] - lean.t[i]).abs() > 2.0));
    }
    #[test]
    fn things_pile_up_and_fixed_ones_stay() {
        let (a, wall) = (solids(5.0, [0.0; 3], [10.0; 3]), solids(0.0, [0.0; 3], [10.0; 3]));
        let ground = vec![(vec![[-900.0, -900.0, 0.0], [900.0, -900.0, 0.0], [900.0, 900.0, 0.0], [-900.0, 900.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]])];
        let mut y = Yard::new(&[(&a, at([0.0, 0.0, 12.0], 1.0)), (&a, at([1.0, 1.0, 40.0], 1.0))], &[], &ground);
        let v = run(&mut y);
        assert!((v[0].t[2] - 10.0).abs() < 1.0 && (v[1].t[2] - 30.0).abs() < 1.5, "второй лежит на первом: {:?}", v.iter().map(|t| t.t).collect::<Vec<_>>());
        assert!(!Yard::new(&[(&wall, at([0.0; 3], 1.0))], &[], &[]).any());
    }
}
