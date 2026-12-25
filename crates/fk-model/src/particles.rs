//! Частицы: рождение, силы, размер, цвет и кадр текстуры.
//!
//! Устройство блоков прочитано из файлов. Поведение внутри них — предположение, пока оно не сверено с игрой:
//! разброс скорости, жизни и размера берётся в пределах ±половины, угла — ±целого; торможение задано долей за 1/30 секунды;
//! без указаний о кадрах каждая частица получает случайный кусок текстуры.
use crate::nif::anim::{Emitter, From, Mod, ModKind, PData, Var};
use crate::nif::{Block, Nif, Ref, Transform};
use std::collections::HashMap;

type V3 = [f32; 3];
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-6 { a.map(|x| x / l) } else { [0.0; 3] }
}
fn along(a: V3, b: V3, k: f32) -> V3 {
    std::array::from_fn(|i| a[i] + b[i] * k)
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Обратное преобразование.
pub fn inverse(t: &Transform) -> Transform {
    let r: [V3; 3] = std::array::from_fn(|i| std::array::from_fn(|j| t.r[j][i]));
    let s = if t.s.abs() > 1e-9 { 1.0 / t.s } else { 0.0 };
    let back = Transform { t: [0.0; 3], r, s };
    Transform { t: back.point(t.t).map(|x| -x), r, s }
}

/// Прямоугольник, готовый к рисованию: углы, координаты текстуры, цвет.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub p: [V3; 4],
    pub uv: [[f32; 2]; 4],
    pub c: [[f32; 4]; 4],
}

#[derive(Clone, Debug)]
struct Speck {
    p: V3,
    v: V3,
    age: f32,
    life: f32,
    size: f32,
    angle: f32,
    spin: f32,
    color: [f32; 4],
    /// Первый кадр текстуры и кадров в секунду.
    cell: [f32; 2],
}

/// Случайные числа, одинаковые при каждом запуске: одно и то же время даёт один и тот же кадр.
#[derive(Clone, Debug)]
struct Dice(u64);
impl Dice {
    fn one(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn both(&mut self) -> f32 {
        self.one() * 2.0 - 1.0
    }
    /// Значение с разбросом в пределах половины.
    fn vary(&mut self, v: [f32; 2]) -> f32 {
        v[0] + v[1] * (self.one() - 0.5)
    }
}

/// То, что в этот момент задают контроллеры.
#[derive(Default, Debug, Clone)]
pub struct Drive {
    /// Излучатель → частиц в секунду.
    pub birth: HashMap<String, f32>,
    pub vars: HashMap<(String, Var), f32>,
}

/// Одна система частиц.
#[derive(Debug, Clone)]
pub struct Cloud {
    pub block: usize,
    data: PData,
    mods: Vec<Mod>,
    world: bool,
    strip: bool,
    specks: Vec<Speck>,
    dice: Dice,
    /// Недорождённая доля частицы каждого излучателя.
    rest: HashMap<String, f32>,
    /// Точки на формах-источниках: место и нормаль в пространстве формы.
    spots: HashMap<Ref, Vec<(V3, V3)>>,
}

/// Больше за раз не показываем: в файлах игры столько не бывает.
const MOST: usize = 4096;

impl Cloud {
    pub fn new(nif: &Nif, block: usize) -> Option<Cloud> {
        let Block::Particles(p) = &nif.blocks[block] else { return None };
        let Some(Block::PData(d)) = nif.get(p.data) else { return None };
        let mut mods: Vec<Mod> = p.mods.iter().filter_map(|r| if let Some(Block::Mod(m)) = nif.get(*r) { Some((**m).clone()) } else { None }).collect();
        mods.sort_by_key(|m| m.order);
        let mut spots = HashMap::new();
        for m in &mods {
            if let ModKind::Emitter(e) = &m.kind {
                if let From::Mesh { shapes, spot, .. } = &e.from {
                    shapes.iter().for_each(|r| drop(spots.insert(*r, surface(nif, *r, *spot))));
                }
            }
        }
        let mut c = Cloud { block, data: (**d).clone(), mods, world: p.world, strip: p.strip, specks: vec![], dice: Dice(0), rest: HashMap::new(), spots };
        c.restart();
        Some(c)
    }
    pub fn restart(&mut self) {
        self.specks.clear();
        self.rest.clear();
        self.dice = Dice(0x9E37_79B9_7F4A_7C15 ^ (self.block as u64 + 1) << 20);
    }
    pub fn most(&self) -> usize {
        self.data.most.clamp(1, MOST)
    }

    /// Прошло `dt` секунд. `at` — места узлов в мире.
    pub fn step(&mut self, dt: f32, at: &[Option<Transform>], drive: &Drive) {
        let own = at[self.block].unwrap_or_default();
        // Частицы, живущие вместе с узлом, считаются в его пространстве.
        let back = if self.world { Transform::default() } else { inverse(&own) };
        let place = |r: Ref| usize::try_from(r).ok().and_then(|i| at.get(i).copied().flatten()).map(|t| back.then(&t)).unwrap_or_else(|| back.then(&own));
        let var = |m: &Mod, v: Var| drive.vars.get(&(m.name.clone(), v)).copied();
        let mods: Vec<Mod> = self.mods.iter().filter(|m| var(m, Var::Active).map_or(m.active, |x| x > 0.5)).cloned().collect();
        self.specks.iter_mut().for_each(|s| s.age += dt);
        self.specks.retain(|s| s.age < s.life);
        for m in &mods {
            match &m.kind {
                ModKind::Emitter(e) => {
                    let rate = drive.birth.get(&m.name).copied().filter(|r| *r > 0.0).unwrap_or(0.0).min(1e5);
                    let rest = self.rest.entry(m.name.clone()).or_default();
                    *rest += rate * dt;
                    let n = rest.floor();
                    *rest -= n;
                    let mut e = (**e).clone();
                    for (v, x) in [(Var::Speed, &mut e.speed[0]), (Var::Radius, &mut e.radius[0]), (Var::Life, &mut e.life[0]), (Var::Declination, &mut e.declination[0]), (Var::Planar, &mut e.planar[0])] {
                        if let Some(k) = var(m, v) {
                            *x = k;
                        }
                    }
                    for i in 0..n as usize {
                        if self.specks.len() >= self.most() {
                            break;
                        }
                        let s = self.birth(&e, &mods, &place, dt * (i as f32 + 0.5) / n);
                        self.specks.extend(s);
                    }
                }
                ModKind::Gravity { node, axis, decay, strength, point, turbulence } => {
                    let t = place(*node);
                    let axis = unit(t.rot(*axis));
                    let g = var(m, Var::Gravity).unwrap_or(*strength);
                    for s in &mut self.specks {
                        let to = along(t.t, s.p, -1.0);
                        let far = if *point { dot(to, to).sqrt() } else { dot(to, axis).abs() };
                        let k = g * (-decay * far).exp() * dt;
                        s.v = along(s.v, if *point { unit(to) } else { axis }, k);
                        if *turbulence != 0.0 {
                            let d = &mut self.dice;
                            s.v = along(s.v, [d.both(), d.both(), d.both()], turbulence * dt);
                        }
                    }
                }
                ModKind::Drag { node, axis, part, range, falloff } => {
                    let t = place(*node);
                    let axis = unit(t.rot(*axis));
                    for s in &mut self.specks {
                        let to = along(t.t, s.p, -1.0);
                        let far = dot(to, to).sqrt();
                        let near = if far <= *range { 1.0 } else if far < *falloff { (falloff - far) / (falloff - range) } else { 0.0 };
                        let lose = 1.0 - (1.0 - (part * near).clamp(0.0, 1.0)).powf(dt * 30.0);
                        s.v = along(s.v, axis, -dot(s.v, axis) * lose);
                    }
                }
                ModKind::Bomb { node, axis, decay, delta, fade, shape } => {
                    let t = place(*node);
                    let axis = unit(t.rot(*axis));
                    for s in &mut self.specks {
                        let from = along(s.p, t.t, -1.0);
                        let h = dot(from, axis);
                        let dir = match shape {
                            1 => along(from, axis, -h),
                            2 => axis.map(|x| x * h),
                            _ => from,
                        };
                        let far = dot(dir, dir).sqrt();
                        let k = match fade {
                            1 => (1.0 - far / decay.max(1e-3)).max(0.0),
                            2 => (-far / decay.max(1e-3)).exp(),
                            _ => 1.0,
                        };
                        s.v = along(s.v, unit(dir), delta * k * dt);
                    }
                }
                _ => {}
            }
        }
        for s in &mut self.specks {
            s.p = along(s.p, s.v, dt);
            s.angle += s.spin * dt;
        }
        self.specks.retain(|s| s.p.iter().all(|x| x.abs() < 1e6));
    }

    fn birth(&mut self, e: &Emitter, mods: &[Mod], place: &dyn Fn(Ref) -> Transform, age: f32) -> Option<Speck> {
        let d = &mut self.dice;
        let life = d.vary(e.life);
        if life <= 0.0 {
            return None;
        }
        let tilt = e.declination[0] + e.declination[1] * d.both();
        let round = e.planar[0] + e.planar[1] * d.both();
        let cone = [tilt.sin() * round.cos(), tilt.sin() * round.sin(), tilt.cos()];
        let (t, p, dir) = match &e.from {
            From::Box(n, size) => (place(*n), size.map(|x| x * (d.one() - 0.5)), cone),
            From::Cylinder(n, r, h) => {
                let (a, k) = (d.one() * std::f32::consts::TAU, r * d.one().sqrt());
                (place(*n), [a.cos() * k, a.sin() * k, h * (d.one() - 0.5)], cone)
            }
            From::Sphere(n, r) => {
                let k = r * d.one().cbrt();
                let v = unit([d.both(), d.both(), d.both()]);
                (place(*n), v.map(|x| x * k), cone)
            }
            From::Mesh { shapes, look, axis, .. } => {
                let n = *shapes.get((d.one() * shapes.len() as f32) as usize)?;
                let all = self.spots.get(&n)?;
                let (p, normal) = *all.get((d.one() * all.len() as f32) as usize)?;
                let main = match look {
                    0 => normal,
                    1 => unit([d.both(), d.both(), d.both()]),
                    _ => unit(*axis),
                };
                // Наклон отсчитывается от главного направления.
                let side = unit(cross(main, if main[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }));
                let up = cross(side, main);
                (place(n), p, std::array::from_fn(|i| side[i] * cone[0] + up[i] * cone[1] + main[i] * cone[2]))
            }
        };
        let mut s = Speck { p: t.point(p), v: unit(t.rot(dir)).map(|x| x * d.vary(e.speed)), age, life, size: d.vary(e.radius).max(0.0), angle: 0.0, spin: 0.0, color: e.color, cell: [0.0; 2] };
        s.cell[0] = (d.one() * self.data.cells.len() as f32).floor();
        for m in mods {
            match &m.kind {
                ModKind::Rotation { speed, angle, sign } => {
                    s.angle = angle[0] + angle[1] * d.both();
                    s.spin = d.vary(*speed) * if *sign && d.one() < 0.5 { -1.0 } else { 1.0 };
                }
                ModKind::Cells([first, vary, _, _, _, fps, fps_vary]) => s.cell = [(first + vary * d.one()).floor(), fps + fps_vary * (d.one() - 0.5)],
                _ => {}
            }
        }
        Some(s)
    }

    /// Прямоугольники, повёрнутые к камере: `right`, `up` и `forward` — её оси.
    pub fn quads(&self, at: &[Option<Transform>], (right, up, forward): (V3, V3, V3)) -> Vec<Quad> {
        let own = if self.world { Transform::default() } else { at[self.block].unwrap_or_default() };
        let scale = at[self.block].map_or(1.0, |t| t.s);
        let looks: Vec<(V3, f32, [f32; 4])> = self.specks.iter().map(|s| {
            let x = (s.age / s.life).clamp(0.0, 1.0);
            let (mut size, mut c) = (s.size * scale, s.color);
            for m in &self.mods {
                match &m.kind {
                    ModKind::Scale(v) if !v.is_empty() => {
                        let k = x * (v.len() - 1) as f32;
                        let (a, b) = (v[k as usize], v[(k as usize + 1).min(v.len() - 1)]);
                        size *= a + (b - a) * k.fract();
                    }
                    ModKind::Color { at, colors } => c = tint(x, at, colors),
                    _ => {}
                }
            }
            (own.point(s.p), size, c)
        }).collect();
        if self.strip {
            return self.ribbon(&looks, forward);
        }
        let cells = &self.data.cells;
        self.specks.iter().zip(looks).map(|(s, (p, size, c))| {
            let v = own.rot(s.v);
            let speed = dot(v, v).sqrt();
            let [thin, slow, fast] = self.data.fast;
            let mut aspect = self.data.aspect;
            if self.data.aspect_flags & 0x100 != 0 && fast > slow {
                aspect += (thin - aspect) * ((speed - slow) / (fast - slow)).clamp(0.0, 1.0);
            }
            let (mut x, mut y) = (right, up);
            // Вытянутые частицы ложатся вдоль своего движения.
            let flat = along(v, forward, -dot(v, forward));
            if self.data.aspect_flags & 1 != 0 && dot(flat, flat) > 1e-6 {
                y = unit(flat);
                x = cross(forward, y).map(|x| -x);
            }
            let (sin, cos) = s.angle.sin_cos();
            let (a, b) = (std::array::from_fn(|i| (x[i] * cos + y[i] * sin) * size * aspect), std::array::from_fn(|i| (y[i] * cos - x[i] * sin) * size));
            let corner = |i: f32, j: f32| along(along(p, a, i), b, j);
            let [u, w, t, h] = if cells.is_empty() { [0.0, 1.0, 0.0, 1.0] } else { cells[self.cell(s) % cells.len()] };
            Quad { p: [corner(-1.0, 1.0), corner(1.0, 1.0), corner(1.0, -1.0), corner(-1.0, -1.0)], uv: [[u, t], [u + w, t], [u + w, t + h], [u, t + h]], c: [c; 4] }
        }).collect()
    }
    /// Кадр текстуры с учётом повтора.
    fn cell(&self, s: &Speck) -> usize {
        let k = s.cell[0] + (s.age * s.cell[1]).max(0.0);
        let Some([_, _, last, first, ..]) = self.mods.iter().find_map(|m| if let ModKind::Cells(c) = &m.kind { Some(*c) } else { None }) else { return k.max(0.0) as usize };
        let k = if k > last && last >= first { first + (k - first) % (last - first + 1.0) } else { k };
        k.max(0.0) as usize
    }
    /// Лента через частицы по порядку рождения.
    fn ribbon(&self, looks: &[(V3, f32, [f32; 4])], forward: V3) -> Vec<Quad> {
        let n = looks.len();
        let side = |i: usize| {
            let (a, b) = (looks[i.saturating_sub(1)].0, looks[(i + 1).min(n - 1)].0);
            unit(cross(along(b, a, -1.0), forward)).map(|x| x * looks[i].1)
        };
        (1..n).map(|i| {
            let (a, b) = (&looks[i - 1], &looks[i]);
            let (s, t) = (side(i - 1), side(i));
            let v = |i: usize| i as f32 / (n - 1) as f32;
            Quad { p: [along(a.0, s, 1.0), along(b.0, t, 1.0), along(b.0, t, -1.0), along(a.0, s, -1.0)], uv: [[0.0, v(i - 1)], [0.0, v(i)], [1.0, v(i)], [1.0, v(i - 1)]], c: [a.2, b.2, b.2, a.2] }
        }).collect()
    }
}

/// Цвет в долю жизни `x`: три цвета подряд, прозрачность нарастает в начале и спадает в конце.
fn tint(x: f32, at: &[f32; 6], c: &[[f32; 4]; 3]) -> [f32; 4] {
    let [fade_in, fade_out, one_end, two_start, two_end, three_start] = *at;
    let part = |a: f32, b: f32| if b > a { ((x - a) / (b - a)).clamp(0.0, 1.0) } else { (x >= b) as u8 as f32 };
    let mix = |a: [f32; 4], b: [f32; 4], k: f32| -> [f32; 4] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k) };
    let mut v = if x < two_end { mix(c[0], c[1], part(one_end, two_start)) } else { mix(c[1], c[2], part(two_end, three_start)) };
    if x < fade_in {
        v[3] *= x / fade_in;
    }
    if x > fade_out && fade_out < 1.0 {
        v[3] *= (1.0 - x) / (1.0 - fade_out);
    }
    v
}

/// Точки формы, откуда вылетают частицы: вершины (0), середины граней (1) и рёбер (2), случайные места на гранях (3) и рёбрах (4).
fn surface(nif: &Nif, r: Ref, spot: u32) -> Vec<(V3, V3)> {
    let Some(Block::Shape(x)) = nif.get(r) else { return vec![([0.0; 3], [0.0, 0.0, 1.0])] };
    let (mut v, mut tris) = (&x.verts, &x.tris);
    if let Some(Block::Geometry { verts, tris: t }) = nif.get(x.data) {
        (v, tris) = (verts, t);
    }
    let normal = |i: u16| v.normal.get(i as usize).copied().unwrap_or([0.0, 0.0, 1.0]);
    if spot == 0 || tris.is_empty() {
        return v.pos.iter().enumerate().map(|(i, p)| (*p, normal(i as u16))).collect();
    }
    let mut d = Dice(0xD1CE_u64 << 16 | 1);
    let mut out = vec![];
    for t in tris.iter().filter(|t| t.iter().all(|i| (*i as usize) < v.pos.len())) {
        let [a, b, c] = t.map(|i| v.pos[i as usize]);
        let n = unit(cross(along(b, a, -1.0), along(c, a, -1.0)));
        // Несколько точек на грань, чтобы частицы не вылетали рядами.
        for _ in 0..if spot == 1 || spot == 2 { 1 } else { 4 } {
            let (x, y) = match spot {
                1 => (1.0 / 3.0, 1.0 / 3.0),
                2 => (0.5, 0.0),
                4 => (d.one(), 0.0),
                _ => {
                    let (x, y) = (d.one(), d.one());
                    if x + y > 1.0 { (1.0 - x, 1.0 - y) } else { (x, y) }
                }
            };
            out.push((std::array::from_fn(|i| a[i] + (b[i] - a[i]) * x + (c[i] - a[i]) * y), n));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud(kinds: Vec<ModKind>) -> Cloud {
        let mods = kinds.into_iter().enumerate().map(|(i, kind)| Mod { name: format!("m{i}"), order: i as u32, active: true, kind }).collect();
        Cloud { block: 0, data: PData { most: 100, aspect: 1.0, ..Default::default() }, mods, world: false, strip: false, specks: vec![], dice: Dice(7), rest: HashMap::new(), spots: HashMap::new() }
    }
    fn emitter() -> ModKind {
        ModKind::Emitter(Box::new(Emitter { speed: [10.0, 0.0], declination: [0.0, 0.0], planar: [0.0, 0.0], color: [1.0; 4], radius: [2.0, 0.0], life: [1.0, 0.0], from: From::Box(0, [0.0; 3]) }))
    }
    fn drive(rate: f32) -> Drive {
        Drive { birth: [("m0".to_string(), rate)].into(), vars: HashMap::new() }
    }
    const EYE: (V3, V3, V3) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);

    #[test]
    fn specks_are_born_fly_and_die() {
        let mut c = cloud(vec![emitter()]);
        // Узел стоит в стороне и вдвое крупнее.
        let at = [Some(Transform { t: [5.0, 0.0, 0.0], s: 2.0, ..Default::default() })];
        for _ in 0..30 { c.step(1.0 / 30.0, &at, &drive(30.0)) }
        assert!((28..=30).contains(&c.specks.len()), "{}", c.specks.len());
        let q = c.quads(&at, EYE);
        let mid = |q: &Quad| (q.p[0][2] + q.p[2][2]) / 2.0;
        let top = q.iter().map(mid).fold(f32::MIN, f32::max);
        assert!((18.0..=20.5).contains(&top), "за секунду 10 единиц узла, то есть 20 в мире: {top}");
        assert!(q.iter().all(|q| ((q.p[1][0] - q.p[0][0]) - 8.0).abs() < 1e-3 && (q.p[0][0] - 1.0).abs() < 1e-3), "радиус 2 при масштабе 2");
        for _ in 0..40 { c.step(1.0 / 30.0, &at, &drive(0.0)) }
        assert!(c.specks.is_empty(), "живут одну секунду");
    }
    #[test]
    fn same_time_gives_the_same_picture() {
        let kinds = || vec![emitter(), ModKind::Gravity { node: 0, axis: [0.0, 0.0, -1.0], decay: 0.0, strength: 40.0, point: false, turbulence: 3.0 }, ModKind::Rotation { speed: [1.0, 1.0], angle: [0.0, 3.0], sign: true }];
        let at = [Some(Transform::default())];
        let run = |c: &mut Cloud| { for _ in 0..50 { c.step(1.0 / 30.0, &at, &drive(20.0)) } c.quads(&at, EYE) };
        let (mut a, mut b) = (cloud(kinds()), cloud(kinds()));
        a.restart();
        b.restart();
        let one = run(&mut a);
        assert_eq!(one, run(&mut b));
        a.restart();
        assert_eq!(one, run(&mut a));
        // Тяжесть успела развернуть старые частицы вниз.
        assert!(a.specks.iter().any(|s| s.v[2] < 0.0));
    }
    #[test]
    fn colour_size_and_cells_follow_age() {
        let at = [0.1, 0.9, 0.2, 0.4, 0.6, 1.0];
        let c = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(tint(0.05, &at, &c), [1.0, 0.0, 0.0, 0.5]) && near(tint(0.3, &at, &c), [0.5, 0.5, 0.0, 1.0]) && near(tint(0.5, &at, &c), c[1]) && near(tint(0.95, &at, &c), [0.0, 0.125, 0.875, 0.5]));
        let mut k = cloud(vec![emitter(), ModKind::Scale(vec![0.0, 1.0, 0.5]), ModKind::Cells([0.0, 0.0, 3.0, 1.0, 0.0, 10.0, 0.0])]);
        k.data.cells = (0..4).map(|i| [i as f32 / 4.0, 0.25, 0.0, 1.0]).collect();
        let here = [Some(Transform::default())];
        k.step(0.01, &here, &drive(100.0));
        k.specks.truncate(1);
        let see = |k: &mut Cloud, age: f32| { k.specks[0].age = age; let q = k.quads(&here, EYE)[0]; (q.p[1][0] - q.p[0][0], q.uv[0][0]) };
        assert_eq!((see(&mut k, 0.25), see(&mut k, 0.5).0), ((2.0, 0.5), 4.0));
        // Кадры 0, 1, 2, 3, затем повтор с первого: 1, 2, 3, 1…
        assert_eq!([0.05, 0.15, 0.35, 0.45, 0.75].map(|t| see(&mut k, t).1), [0.0, 0.25, 0.75, 0.25, 0.25]);
    }
    #[test]
    fn inverse_returns_to_the_start() {
        let t = Transform { t: [1.0, 2.0, 3.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 2.0 };
        let p = inverse(&t).point(t.point([4.0, 5.0, 6.0]));
        assert!(p.iter().zip([4.0, 5.0, 6.0]).all(|(a, b)| (a - b).abs() < 1e-5));
    }
}
