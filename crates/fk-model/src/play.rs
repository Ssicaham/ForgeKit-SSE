//! Модель во времени: движение узлов, видимость, материалы, последовательности и частицы.
use crate::nif::anim::{cycle, Ctl, Interp, ModKind, Turns, What};
use crate::nif::{Block, Nif, Ref, Transform};
use crate::particles::{Cloud, Drive, Quad};
use crate::scene::{walk, At, Billboard, Material, Scene, Spot};
use std::collections::HashMap;

type V3 = [f32; 3];

/// Как форма выглядит сейчас.
#[derive(Clone, Debug)]
pub struct State {
    pub world: Transform,
    pub seen: bool,
    pub billboard: Option<Billboard>,
    /// Материал, если он изменился.
    pub material: Option<Material>,
    /// Порог прозрачности, если он изменился.
    pub cut: Option<f32>,
    pub quads: Option<Vec<Quad>>,
}
#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// По одному на форму сцены.
    pub states: Vec<State>,
    /// Места всех узлов по именам: по ним двигаются кости.
    pub nodes: HashMap<String, Transform>,
    /// По этому времени течёт вода.
    pub time: f32,
}

pub struct Player {
    nif: Nif,
    /// Формы сцены и их материалы из файла.
    shapes: Vec<(At, Material)>,
    clouds: Vec<Cloud>,
    /// Контроллеры, которые работают сами, без последовательности.
    free: Vec<usize>,
    sequence: Option<usize>,
    /// Одноразовая вспышка: сколько секунд она длится. Игра запускает такие в момент события.
    once: Option<f32>,
    /// До какого времени досчитаны частицы.
    now: f32,
    /// Узлы, которые держит физика.
    held: HashMap<usize, Transform>,
}

/// Модель показывается уже «разгоревшейся»: дым и искры успели вылететь.
const WARM: f32 = 2.0;
const STEP: f32 = 1.0 / 30.0;

#[derive(Default)]
struct Now {
    moved: HashMap<usize, Transform>,
    shown: HashMap<usize, bool>,
    material: HashMap<Ref, Vec<(What, V3)>>,
    cut: HashMap<Ref, f32>,
    drive: HashMap<Ref, Drive>,
}

fn real(x: f32) -> Option<f32> {
    // Так файл отмечает значение, которого нет.
    (x.is_finite() && x > -3e38).then_some(x)
}

impl Player {
    /// `None`, если в модели нечему меняться.
    pub fn new(nif: Nif, s: &mut Scene) -> Option<Player> {
        let p = Player::any(nif, s);
        (p.free() || !p.sequences().is_empty()).then_some(p)
    }
    /// Для любой модели, даже неподвижной. Частицам сцены сразу даётся начальный вид, чтобы был виден их размер.
    pub fn any(nif: Nif, s: &mut Scene) -> Player {
        let own: Vec<(usize, &Ctl)> = nif.blocks.iter().enumerate().filter_map(|(i, b)| if let Block::Ctl(c) = b { Some((i, &**c)) } else { None })
            .filter(|(_, c)| !matches!(c.what, What::Other | What::Manager(_)) && !matches!(nif.get(c.interp), None | Some(Block::Interp(Interp::Blend)))).collect();
        // Выключенные контроллеры ждут, пока их запустит игра. Если кроме них частицы рождать некому, это вспышка.
        let birth = |on: bool| own.iter().any(|(_, c)| c.time.active() == on && matches!(c.what, What::Birth { .. }));
        let flash = birth(false) && !birth(true);
        let free: Vec<usize> = own.iter().filter(|x| flash || x.1.time.active()).map(|x| x.0).collect();
        let once = flash.then(|| {
            let long = own.iter().filter(|x| matches!(x.1.what, What::Birth { .. })).map(|x| (x.1.time.stop - x.1.time.start) / x.1.time.freq.max(1e-3)).fold(0.0, f32::max);
            let life = nif.blocks.iter().filter_map(|b| if let Block::Mod(m) = b { Some(&m.kind) } else { None }).filter_map(|k| if let ModKind::Emitter(e) = k { Some(e.life[0] + e.life[1] / 2.0) } else { None }).fold(0.0, f32::max);
            (long + life).clamp(0.2, 30.0)
        });
        let clouds: Vec<Cloud> = s.meshes.iter().filter(|m| m.at.cloud).filter_map(|m| Cloud::new(&nif, m.at.block)).collect();
        let mut p = Player { shapes: s.meshes.iter().map(|m| (m.at, m.material.clone())).collect(), clouds, free, sequence: None, once, now: f32::MAX, held: HashMap::new(), nif };
        // Размер вспышки виден в середине.
        let f = p.at(once.unwrap_or(0.0) * 0.4, ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]));
        for (m, x) in s.meshes.iter_mut().zip(&f.states).filter(|x| x.0.at.cloud) {
            let most = p.clouds.iter().find(|c| c.block == m.at.block).map_or(0, |c| c.most());
            fill(m, x.quads.as_deref().unwrap_or(&[]), most);
        }
        p
    }
    pub fn nif(&self) -> &Nif {
        &self.nif
    }
    /// Поставить узлы на эти места, что бы ни говорили контроллеры.
    pub fn hold(&mut self, held: HashMap<usize, Transform>) {
        self.held = held;
    }
    /// Есть ли что показывать без выбора последовательности.
    pub fn free(&self) -> bool {
        !self.free.is_empty() || !self.clouds.is_empty() || self.shapes.iter().any(|x| matches!(x.1, Material::Water { .. }))
    }
    /// Сколько длится одноразовая вспышка.
    pub fn once(&self) -> Option<f32> {
        self.once
    }
    /// Имена последовательностей по порядку файла.
    pub fn sequences(&self) -> Vec<(usize, &str)> {
        self.nif.blocks.iter().enumerate().filter_map(|(i, b)| if let Block::Sequence(s) = b { Some((i, s.name.as_str())) } else { None }).collect()
    }
    /// Включить последовательность и узнать, сколько она длится.
    pub fn choose(&mut self, name: Option<&str>) -> Option<f32> {
        self.sequence = name.and_then(|n| self.sequences().into_iter().find(|x| x.1 == n)).map(|x| x.0);
        self.now = f32::MAX;
        let Block::Sequence(s) = &self.nif.blocks[self.sequence?] else { return None };
        Some(((s.stop - s.start) / s.freq.max(1e-3)).max(0.0))
    }

    /// Состояние модели в этот момент. `eye` — оси камеры: вправо, вверх, вперёд.
    pub fn at(&mut self, time: f32, eye: (V3, V3, V3)) -> Frame {
        // Последовательность и вспышка показываются с самого начала.
        let to = if self.sequence.is_some() || self.once.is_some() { time } else { time + WARM };
        if !self.clouds.is_empty() {
            if to < self.now - 1e-4 {
                self.clouds.iter_mut().for_each(|c| c.restart());
                self.now = 0.0;
            }
            // Далеко вперёд частицы досчитываются только за последние секунды: старые всё равно погасли.
            self.now = self.now.max(to - 20.0);
            while self.now < to - 1e-4 {
                let dt = (to - self.now).min(STEP);
                self.now += dt;
                let n = self.controllers(self.now);
                let (at, _) = walk(&self.nif, &n.moved, &n.shown, &self.held);
                for c in &mut self.clouds {
                    c.step(dt, &at, n.drive.get(&(c.block as Ref)).unwrap_or(&Drive::default()));
                }
            }
        }
        let n = self.controllers(to);
        let (at, spots) = walk(&self.nif, &n.moved, &n.shown, &self.held);
        let spots: HashMap<usize, &Spot> = spots.iter().map(|s| (s.block, s)).collect();
        let states = self.shapes.iter().map(|(a, m)| {
            let s = spots.get(&a.block);
            if a.wire {
                let w = at.get(a.block).copied().flatten();
                return State { world: w.unwrap_or_default(), seen: w.is_some(), billboard: None, material: None, cut: None, quads: None };
            }
            State {
                world: if a.cloud { Transform::default() } else { s.map_or_else(Default::default, |s| s.world) },
                seen: s.is_some_and(|s| s.seen),
                billboard: s.and_then(|s| s.billboard),
                material: n.material.get(&a.shader).map(|v| changed(m, v)),
                cut: n.cut.get(&a.alpha).copied(),
                quads: self.clouds.iter().find(|c| a.cloud && c.block == a.block).map(|c| c.quads(&at, eye)),
            }
        }).collect();
        let mut nodes = HashMap::new();
        for (b, t) in self.nif.blocks.iter().zip(&at) {
            if let (Block::Node { av, .. }, Some(t)) = (b, t) {
                nodes.entry(av.o.name.to_lowercase()).or_insert(*t);
            }
        }
        Frame { states, nodes, time }
    }

    fn controllers(&self, t: f32) -> Now {
        let mut n = Now::default();
        for i in &self.free {
            let Block::Ctl(c) = &self.nif.blocks[*i] else { continue };
            self.apply(&mut n, c, c.target, c.interp, c.time.at(t), None);
        }
        if let Some(Block::Sequence(s)) = self.sequence.map(|i| &self.nif.blocks[i]) {
            let t = cycle(t * s.freq + s.start, s.start, s.stop, s.cycle);
            for i in &s.items {
                let Some(Block::Ctl(c)) = self.nif.get(i.ctl) else { continue };
                // Общий контроллер мест двигает узлы, названные в самой последовательности.
                let target = if c.what == What::Move { self.node(&i.node).unwrap_or(-1) } else { c.target };
                self.apply(&mut n, c, target, i.interp, t, Some(&i.id));
            }
        }
        n
    }
    fn node(&self, name: &str) -> Option<Ref> {
        self.nif.blocks.iter().position(|b| match b {
            Block::Node { av, .. } => av.o.name == name,
            Block::Shape(x) => x.av.o.name == name,
            Block::Particles(x) => x.av.o.name == name,
            _ => false,
        }).map(|i| i as Ref)
    }
    fn number(&self, r: Ref, t: f32) -> Option<f32> {
        let Some(Block::Interp(i)) = self.nif.get(r) else { return None };
        match i {
            Interp::Float(v, d) => if let Some(Block::Floats(k)) = self.nif.get(*d) { k.at(t).or(real(*v)) } else { real(*v) },
            Interp::Bool(v, d) => if let Some(Block::Bools(k)) = self.nif.get(*d) { k.at(t).map(|x| (x > 0.5) as u8 as f32) } else { None }.or(Some(*v as u8 as f32)),
            _ => None,
        }
    }
    fn apply(&self, n: &mut Now, c: &Ctl, target: Ref, interp: Ref, t: f32, id: Option<&str>) {
        let Ok(k) = usize::try_from(target) else { return };
        match &c.what {
            What::Move => {
                let Some(Block::Interp(Interp::Move(p, q, s, data))) = self.nif.get(interp) else { return };
                let base = match self.nif.get(target) {
                    Some(Block::Node { av, .. }) => av.tr,
                    Some(Block::Shape(x)) => x.av.tr,
                    Some(Block::Particles(x)) => x.av.tr,
                    _ => return,
                };
                let none = Default::default();
                let d = if let Some(Block::Moves(d)) = self.nif.get(*data) { d } else { &none };
                let turn = if let Turns::None = d.turn { None } else { d.turn.at(t) };
                n.moved.insert(k, Transform {
                    t: d.pos.at(t).or(real(p[0]).map(|_| *p)).unwrap_or(base.t),
                    r: turn.or(real(q[0]).map(|_| crate::nif::anim::quat(*q))).unwrap_or(base.r),
                    s: d.scale.at(t).or(real(*s)).unwrap_or(base.s),
                });
            }
            What::Show => if let Some(v) = self.number(interp, t) { n.shown.insert(k, v > 0.5); },
            What::Cut => if let Some(v) = self.number(interp, t) { n.cut.insert(target, v / 255.0); },
            What::Effect(_) | What::Light(_) => if let Some(v) = self.number(interp, t) { n.material.entry(target).or_default().push((c.what.clone(), [v; 3])); },
            What::EffectColor(_) | What::LightColor(_) => {
                let Some(Block::Interp(Interp::Point(v, d))) = self.nif.get(interp) else { return };
                let v = if let Some(Block::Points(k)) = self.nif.get(*d) { k.at(t) } else { None }.or(real(v[0]).map(|_| *v));
                if let Some(v) = v {
                    n.material.entry(target).or_default().push((c.what.clone(), v));
                }
            }
            What::Birth { name, on } => {
                let d = n.drive.entry(target).or_default();
                let Some(v) = self.number(interp, t) else { return };
                // В последовательности частота и включённость идут отдельными назначениями.
                if id.is_some_and(|i| i.contains("Active")) {
                    let r = d.birth.entry(name.clone()).or_insert(f32::NAN);
                    if v < 0.5 { *r = 0.0 }
                } else if self.number(*on, t).unwrap_or(1.0) > 0.5 {
                    let r = d.birth.entry(name.clone()).or_insert(v);
                    if r.is_nan() || *r != 0.0 { *r = v }
                } else {
                    d.birth.insert(name.clone(), 0.0);
                }
            }
            What::Part { name, var } => if let Some(v) = self.number(interp, t) { n.drive.entry(target).or_default().vars.insert((name.clone(), *var), v); },
            What::Manager(_) | What::Other => {}
        }
    }
}

/// Материал с новыми значениями.
fn changed(m: &Material, v: &[(What, V3)]) -> Material {
    let mut m = m.clone();
    for (what, x) in v {
        match (&mut m, what) {
            (Material::Effect(e), What::Effect(k)) => match k {
                0 => e.color_mult = x[0],
                1..=4 => e.falloff[*k as usize - 1] = x[0],
                5 => e.color[3] = x[0],
                6 => e.uv_offset[0] = x[0],
                7 => e.uv_scale[0] = x[0],
                8 => e.uv_offset[1] = x[0],
                9 => e.uv_scale[1] = x[0],
                _ => {}
            },
            (Material::Effect(e), What::EffectColor(0)) => e.color[..3].copy_from_slice(x),
            (Material::Lighting { p, .. }, What::Light(k)) => match k {
                0 => p.refraction = x[0],
                8 => if let (1, Some(e)) = (p.kind, p.extra.first_mut()) { *e = x[0] },
                9 => p.glossiness = x[0],
                10 => p.specular_mult = x[0],
                11 => p.emissive_mult = x[0],
                12 => p.alpha = x[0],
                20 => p.uv_offset[0] = x[0],
                21 => p.uv_scale[0] = x[0],
                22 => p.uv_offset[1] = x[0],
                23 => p.uv_scale[1] = x[0],
                _ => {}
            },
            (Material::Lighting { p, .. }, What::LightColor(0)) => p.specular = *x,
            (Material::Lighting { p, .. }, What::LightColor(1)) => p.emissive = *x,
            _ => {}
        }
    }
    m
}

/// Дать форме частиц вершины: сколько бы частиц ни было, места хватит на `most`.
fn fill(m: &mut crate::scene::Mesh, q: &[Quad], most: usize) {
    // Номера вершин двухбайтовые.
    let n = most.min(16_000);
    let first = q.first().map_or([0.0; 3], |q| q.p[0]);
    let v = &mut m.verts;
    v.pos = (0..n * 4).map(|i| q.get(i / 4).map_or(first, |q| q.p[i % 4])).collect();
    v.uv = vec![[0.0; 2]; n * 4];
    v.normal = vec![[0.0, 0.0, 1.0]; n * 4];
    v.tangent = vec![[1.0, 0.0, 0.0]; n * 4];
    v.bitangent = vec![[0.0, 1.0, 0.0]; n * 4];
    v.color = vec![[1.0; 4]; n * 4];
    m.tris = (0..n as u16).flat_map(|i| [[i * 4, i * 4 + 1, i * 4 + 2], [i * 4, i * 4 + 2, i * 4 + 3]]).collect();
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::nif::anim::{Item, Keys, Moves, Sequence, Time};
    use crate::nif::{Av, Effect, Object, Shape, Verts};

    const EYE: (V3, V3, V3) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    fn named(n: &str) -> Av {
        Av { o: Object { name: n.into(), ..Default::default() }, tr: Transform { t: [0.0, 0.0, 5.0], ..Default::default() }, ..Default::default() }
    }
    fn line(a: f32, b: f32) -> Keys<f32> {
        Keys { kind: 1, k: vec![(0.0, a, 0.0, 0.0), (2.0, b, 0.0, 0.0)] }
    }
    /// Корень, узел с формой, у которой плывёт текстура, и последовательность «Open», которая поднимает узел.
    fn model() -> Nif {
        let time = Time { flags: 8, freq: 1.0, phase: 0.0, start: 0.0, stop: 2.0 };
        let ctl = |target, interp, what| Block::Ctl(Box::new(Ctl { next: -1, time, target, interp, what }));
        let shape = Shape { av: Av { tr: Transform::default(), ..named("Дым") }, skin: -1, shader: 3, alpha: -1, data: -1, verts: Verts { pos: vec![[0.0; 3]; 3], ..Default::default() }, tris: vec![[0, 1, 2]], ..Default::default() };
        let up = Moves { pos: Keys { kind: 1, k: vec![(0.0, [0.0, 0.0, 5.0], [0.0; 3], [0.0; 3]), (1.0, [0.0, 0.0, 9.0], [0.0; 3], [0.0; 3])] }, ..Default::default() };
        let no = -f32::MAX;
        let blocks = vec![
            Block::Node { av: Av { tr: Transform::default(), ..named("Корень") }, children: vec![1], billboard: None, only: None },
            Block::Node { av: named("Крышка"), children: vec![2], billboard: None, only: None },
            Block::Shape(Box::new(shape)),
            Block::Effect(Box::new(Effect { source: "дым.dds".into(), ..Default::default() })),
            ctl(3, 5, What::Effect(8)),
            Block::Interp(Interp::Float(no, 6)),
            Block::Floats(line(0.0, 1.0)),
            ctl(1, 8, What::Move),
            Block::Interp(Interp::Blend),
            Block::Sequence(Box::new(Sequence { name: "Open".into(), items: vec![Item { interp: 10, ctl: 7, node: "Крышка".into(), id: String::new() }], cycle: 2, freq: 2.0, start: 0.0, stop: 1.0 })),
            Block::Interp(Interp::Move([no; 3], [no; 4], no, 11)),
            Block::Moves(Box::new(up)),
        ];
        Nif { bs: 100, kinds: vec![String::new(); blocks.len()], blocks, roots: vec![0], names: vec![], unread: vec![], broken: vec![] }
    }

    #[test]
    fn textures_flow_and_sequences_move_nodes() {
        let n = model();
        let mut s = Scene::new(&n);
        let mut p = Player::new(n, &mut s).unwrap();
        assert!(p.free());
        assert_eq!(p.sequences().iter().map(|x| x.1).collect::<Vec<_>>(), ["Open"]);
        let shift = |f: &Frame| if let Some(Material::Effect(e)) = &f.states[0].material { e.uv_offset[1] } else { panic!() };
        let f = p.at(0.5, EYE);
        assert_eq!((shift(&f), f.states[0].world.t, f.states[0].seen), (0.25, [0.0, 0.0, 5.0], true));
        // Последовательность идёт вдвое быстрее и останавливается в конце; текстура продолжает плыть сама.
        assert_eq!(p.choose(Some("Open")), Some(0.5));
        assert_eq!([0.0, 0.25, 3.0].map(|t| p.at(t, EYE).states[0].world.t[2]), [5.0, 7.0, 9.0]);
        assert_eq!((shift(&p.at(0.5, EYE)), p.at(0.25, EYE).nodes["крышка"].t[2]), (0.25, 7.0));
        assert_eq!(p.choose(None), None);
        assert_eq!(p.at(0.0, EYE).states[0].world.t[2], 5.0);
    }
    #[test]
    fn sleeping_emitters_make_a_flash() {
        use crate::nif::anim::{Emitter, From, Mod, PData, Particles};
        let model = |flags: u16| {
            let mut n = model();
            let e = Emitter { speed: [10.0, 0.0], declination: [0.0; 2], planar: [0.0; 2], color: [1.0; 4], radius: [1.0, 0.0], life: [1.0, 0.0], from: From::Box(1, [0.0; 3]) };
            let time = Time { flags, freq: 1.0, phase: 0.0, start: 0.0, stop: 0.5 };
            let k = n.blocks.len() as Ref;
            n.blocks.push(Block::Particles(Box::new(Particles { av: named("Искры"), shader: 3, alpha: -1, data: k + 1, world: false, mods: vec![k + 2], strip: false })));
            n.blocks.push(Block::PData(Box::new(PData { most: 50, aspect: 1.0, ..Default::default() })));
            n.blocks.push(Block::Mod(Box::new(Mod { name: "e".into(), order: 0, active: true, kind: ModKind::Emitter(Box::new(e)) })));
            n.blocks.push(Block::Ctl(Box::new(Ctl { next: -1, time, target: k, interp: k + 4, what: What::Birth { name: "e".into(), on: -1 } })));
            n.blocks.push(Block::Interp(Interp::Float(20.0, -1)));
            n.kinds.resize(n.blocks.len(), String::new());
            if let Block::Node { children, .. } = &mut n.blocks[1] { children.push(k) }
            n
        };
        let count = |p: &mut Player, t: f32| p.at(t, EYE).states[1].quads.as_ref().unwrap().len();
        // Включённый по кругу излучатель работает всегда, и модель сразу разгоревшаяся.
        let n = model(8);
        let mut s = Scene::new(&n);
        let mut p = Player::new(n, &mut s).unwrap();
        assert!(p.once().is_none() && count(&mut p, 0.0) > 15);
        // Частицы стоят у своего узла, а не вдвое дальше: узел на высоте 5, сама система — ещё 5, излучатель — у узла.
        let z: Vec<f32> = s.meshes[1].placed().iter().take(4).map(|p| p[2]).collect();
        assert!(z.iter().all(|z| (3.5..17.0).contains(z)), "{z:?}");
        // Выключенный «до края» — вспышка: сначала пусто, потом частицы, в конце снова пусто.
        let n = model(4);
        let mut s = Scene::new(&n);
        let mut p = Player::new(n, &mut s).unwrap();
        assert_eq!(p.once(), Some(1.5));
        assert_eq!(count(&mut p, 0.0), 0);
        assert!(count(&mut p, 0.4) > 5);
        assert!(s.meshes[1].verts.pos.len() == 200 && count(&mut p, 0.2) < count(&mut p, 0.4), "время можно отматывать назад");
    }
    #[test]
    fn a_still_model_needs_no_player() {
        let mut n = model();
        n.blocks.truncate(4);
        let mut s = Scene::new(&n);
        assert!(Player::new(n, &mut s).is_none());
    }
}
