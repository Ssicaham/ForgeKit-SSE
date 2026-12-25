//! Всё, что в модели меняется со временем: контроллеры, ключи, последовательности и частицы.
use super::*;

/// Время контроллера.
#[derive(Clone, Copy, Debug, Default)]
pub struct Time {
    pub flags: u16,
    pub freq: f32,
    pub phase: f32,
    pub start: f32,
    pub stop: f32,
}
impl Time {
    pub fn active(&self) -> bool {
        self.flags & 8 != 0
    }
    pub fn at(&self, t: f32) -> f32 {
        cycle(t * self.freq + self.phase, self.start, self.stop, (self.flags >> 1 & 3) as u32)
    }
}
/// Время внутри отрезка. `kind`: 0 — по кругу, 1 — туда и обратно, 2 — остановиться на краю.
pub fn cycle(t: f32, start: f32, stop: f32, kind: u32) -> f32 {
    let long = stop - start;
    if long <= 0.0 || !t.is_finite() {
        return start;
    }
    match kind {
        0 | 1 if t < start || t > stop => {
            let x = (t - start) / long;
            let y = (x - x.floor()) * long;
            if kind == 1 && x.floor().rem_euclid(2.0) == 1.0 { stop - y } else { start + y }
        }
        _ => t.clamp(start, stop),
    }
}

/// Что меняет контроллер.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// Место узла.
    Move,
    /// Видимость узла.
    Show,
    /// Число или цвет эффекта, число или цвет обычного материала: номер переменной из файла.
    Effect(u32),
    EffectColor(u32),
    Light(u32),
    LightColor(u32),
    /// Порог прозрачности.
    Cut,
    /// Сколько частиц в секунду рождает излучатель; `on` — работает ли он.
    Birth { name: String, on: Ref },
    /// Свойство модификатора частиц.
    Part { name: String, var: Var },
    Manager(Vec<Ref>),
    Other,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Var {
    Active,
    Gravity,
    Speed,
    Radius,
    Life,
    Declination,
    Planar,
    Spin,
}
#[derive(Debug)]
pub struct Ctl {
    pub next: Ref,
    pub time: Time,
    pub target: Ref,
    pub interp: Ref,
    pub what: What,
}
#[derive(Debug)]
pub enum Interp {
    Float(f32, Ref),
    Bool(bool, Ref),
    Point(V3, Ref),
    /// Место, поворот (w, x, y, z), масштаб; неиспользуемое равно `-f32::MAX`.
    Move(V3, [f32; 4], f32, Ref),
    /// Значением управляет последовательность.
    Blend,
}

/// Ключи: время, значение, касательные на входе и выходе.
#[derive(Clone, Debug, Default)]
pub struct Keys<T> {
    pub kind: u32,
    pub k: Vec<(f32, T, T, T)>,
}
pub trait Mix: Copy + Default {
    fn sum(v: &[(Self, f32)]) -> Self;
}
impl Mix for f32 {
    fn sum(v: &[(f32, f32)]) -> f32 {
        v.iter().map(|x| x.0 * x.1).sum()
    }
}
impl Mix for V3 {
    fn sum(v: &[(V3, f32)]) -> V3 {
        std::array::from_fn(|i| v.iter().map(|x| x.0[i] * x.1).sum())
    }
}
/// Соседние ключи и доля пути между ними.
fn span<T>(k: &[T], time: impl Fn(&T) -> f32, t: f32) -> Option<(usize, usize, f32)> {
    let last = k.len().checked_sub(1)?;
    let j = k.partition_point(|x| time(x) <= t);
    if j == 0 {
        return Some((0, 0, 0.0));
    }
    if j > last {
        return Some((last, last, 0.0));
    }
    let (a, b) = (time(&k[j - 1]), time(&k[j]));
    Some((j - 1, j, if b > a { (t - a) / (b - a) } else { 0.0 }))
}
impl<T: Mix> Keys<T> {
    pub fn at(&self, t: f32) -> Option<T> {
        let (i, j, x) = span(&self.k, |k| k.0, t)?;
        let (a, b) = (&self.k[i], &self.k[j]);
        Some(match self.kind {
            2 | 3 => {
                let (x2, x3) = (x * x, x * x * x);
                T::sum(&[(a.1, 2.0 * x3 - 3.0 * x2 + 1.0), (b.1, 3.0 * x2 - 2.0 * x3), (a.3, x3 - 2.0 * x2 + x), (b.2, x3 - x2)])
            }
            5 => a.1,
            _ => T::sum(&[(a.1, 1.0 - x), (b.1, x)]),
        })
    }
}
#[derive(Debug, Default)]
pub enum Turns {
    #[default]
    None,
    /// Время и поворот (w, x, y, z).
    Quat(Vec<(f32, [f32; 4])>),
    /// Углы вокруг X, Y и Z.
    Axes([Keys<f32>; 3]),
}
impl Turns {
    pub fn at(&self, t: f32) -> Option<[V3; 3]> {
        match self {
            Turns::None => None,
            Turns::Quat(k) => {
                let (i, j, x) = span(k, |k| k.0, t)?;
                let (a, mut b) = (k[i].1, k[j].1);
                let mut d: f32 = (0..4).map(|i| a[i] * b[i]).sum();
                if d < 0.0 {
                    b = b.map(|x| -x);
                    d = -d;
                }
                let (p, q) = if d > 0.9995 { (1.0 - x, x) } else {
                    let w = d.min(1.0).acos();
                    (((1.0 - x) * w).sin() / w.sin(), (x * w).sin() / w.sin())
                };
                Some(quat(std::array::from_fn(|i| a[i] * p + b[i] * q)))
            }
            Turns::Axes(k) => {
                if k.iter().all(|k| k.k.is_empty()) {
                    return None;
                }
                let [x, y, z] = [0, 1, 2].map(|i| k[i].at(t).unwrap_or(0.0));
                Some(axes(x, y, z))
            }
        }
    }
}
/// Поворот вокруг X, затем Y, затем Z.
fn axes(x: f32, y: f32, z: f32) -> [V3; 3] {
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
    // Знаки те же, что у `Matrix::fromEuler` в NifSkope: Z·Y·X.
    let mul = |a: [V3; 3], b: [V3; 3]| -> [V3; 3] { std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum())) };
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mul(mul(rz, ry), rx)
}
/// Поворот из (w, x, y, z).
pub fn quat(q: [f32; 4]) -> [V3; 3] {
    let l = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    let [w, x, y, z] = q.map(|v| v / l);
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}
#[derive(Debug, Default)]
pub struct Moves {
    pub turn: Turns,
    pub pos: Keys<V3>,
    pub scale: Keys<f32>,
}

/// Одно назначение последовательности.
#[derive(Debug)]
pub struct Item {
    pub interp: Ref,
    pub ctl: Ref,
    /// Имя узла, которым управляет назначение.
    pub node: String,
    /// Какое из значений контроллера: у излучателя это частота или включённость.
    pub id: String,
}
#[derive(Debug)]
pub struct Sequence {
    pub name: String,
    pub items: Vec<Item>,
    pub cycle: u32,
    pub freq: f32,
    pub start: f32,
    pub stop: f32,
}

#[derive(Debug, Default)]
pub struct Particles {
    pub av: Av,
    pub shader: Ref,
    pub alpha: Ref,
    pub data: Ref,
    /// Частицы живут в мире, а не вместе с узлом.
    pub world: bool,
    pub mods: Vec<Ref>,
    /// Частицы соединены в ленту.
    pub strip: bool,
}
#[derive(Clone, Debug, Default)]
pub struct PData {
    pub most: usize,
    /// Куски текстуры: начало и ширина по U, начало и высота по V.
    pub cells: Vec<[f32; 4]>,
    pub aspect: f32,
    pub aspect_flags: u16,
    /// Вытянутость на большой скорости и сами скорости.
    pub fast: [f32; 3],
}
#[derive(Clone, Debug)]
pub struct Mod {
    pub name: String,
    pub order: u32,
    pub active: bool,
    pub kind: ModKind,
}
#[derive(Clone, Debug)]
pub struct Emitter {
    /// Скорость, наклон от оси Z и угол вокруг неё — каждое со своим разбросом.
    pub speed: [f32; 2],
    pub declination: [f32; 2],
    pub planar: [f32; 2],
    pub color: V4,
    pub radius: [f32; 2],
    pub life: [f32; 2],
    pub from: From,
}
#[derive(Clone, Debug)]
pub enum From {
    /// Узел и размеры.
    Box(Ref, V3),
    /// Радиус и высота.
    Cylinder(Ref, f32, f32),
    Sphere(Ref, f32),
    /// Формы, откуда смотреть: 0 — по нормали, 1 — куда попало, 2 — по оси; и что на форме: вершины, рёбра, грани.
    Mesh { shapes: Vec<Ref>, look: u32, spot: u32, axis: V3 },
}
#[derive(Clone, Debug)]
pub enum ModKind {
    Emitter(Box<Emitter>),
    AgeDeath,
    /// Узел, ось, затухание, сила, вид (0 — плоскость, 1 — точка), вихри и их размер.
    Gravity { node: Ref, axis: V3, decay: f32, strength: f32, point: bool, turbulence: f32 },
    Drag { node: Ref, axis: V3, part: f32, range: f32, falloff: f32 },
    /// Скорость, её разброс, начальный угол, его разброс, случайный ли знак.
    Rotation { speed: [f32; 2], angle: [f32; 2], sign: bool },
    Bomb { node: Ref, axis: V3, decay: f32, delta: f32, fade: u32, shape: u32 },
    /// Размер в течение жизни.
    Scale(Vec<f32>),
    /// Доли жизни и три цвета.
    Color { at: [f32; 6], colors: [V4; 3] },
    /// Кадры текстуры: первый и разброс, последний, начало повтора и разброс, кадров в секунду и разброс.
    Cells([f32; 7]),
    /// Узел, доля частиц в процентах, множитель и разброс.
    Inherit { node: Ref, chance: f32, mult: f32, vary: f32 },
    Wind(f32),
    Other,
}

impl Cx<'_> {
    fn time(&self, r: &mut R) -> Result<(Ref, Time, Ref)> {
        let next = r.i32()?;
        let t = Time { flags: r.u16()?, freq: r.f()?, phase: r.f()?, start: r.f()?, stop: r.f()? };
        Ok((next, t, r.i32()?))
    }
    fn keys<T: Mix>(&self, r: &mut R, kind: u32, n: usize, mut value: impl FnMut(&mut R) -> Result<T>) -> Result<Keys<T>> {
        let mut tbc = vec![];
        let mut k = r.many(n, 5, |r| {
            let (t, v) = (r.f()?, value(r)?);
            Ok(match kind {
                2 => (t, v, value(r)?, value(r)?),
                3 => {
                    tbc.push(r.fs::<3>()?);
                    (t, v, T::default(), T::default())
                }
                1 | 5 => (t, v, T::default(), T::default()),
                _ => bail!(tf!("вид ключей {kind}")),
            })
        })?;
        // Натяжение, смещение и непрерывность → касательные Кочанека — Бартельса.
        for i in 0..tbc.len() {
            let [t, b, c] = tbc[i];
            let (p, v, q) = (k[i.saturating_sub(1)].1, k[i].1, k[(i + 1).min(k.len() - 1)].1);
            let half = |x: f32, y: f32| T::sum(&[(v, x / 2.0), (p, -x / 2.0), (q, y / 2.0), (v, -y / 2.0)]);
            k[i].2 = half((1.0 - t) * (1.0 + b) * (1.0 - c), (1.0 - t) * (1.0 - b) * (1.0 + c));
            k[i].3 = half((1.0 - t) * (1.0 + b) * (1.0 + c), (1.0 - t) * (1.0 - b) * (1.0 - c));
        }
        Ok(Keys { kind, k })
    }
    /// Число ключей, их вид и сами ключи.
    fn group<T: Mix>(&self, r: &mut R, value: impl FnMut(&mut R) -> Result<T>) -> Result<Keys<T>> {
        let n = r.u32()? as usize;
        // Вид записан, только если ключи есть.
        let kind = if n > 0 { r.u32()? } else { 1 };
        self.keys(r, kind, n, value)
    }
    fn emitter(&self, r: &mut R, from: impl FnOnce(&mut R) -> Result<From>) -> Result<ModKind> {
        let (speed, declination, planar, color, radius, life) = (r.fs()?, r.fs()?, r.fs()?, r.fs()?, r.fs()?, r.fs()?);
        Ok(ModKind::Emitter(Box::new(Emitter { speed, declination, planar, color, radius, life, from: from(r)? })))
    }

    /// Блок, который меняется со временем; `None` — это другой блок.
    pub(super) fn moving(&self, kind: &str, r: &mut R) -> Result<Option<Block>> {
        let ctl = |r: &mut R, what: &dyn Fn(&mut R) -> Result<What>| -> Result<Block> {
            let (next, time, target) = self.time(r)?;
            let interp = r.i32()?;
            Ok(Block::Ctl(Box::new(Ctl { next, time, target, interp, what: what(r)? })))
        };
        let part = |r: &mut R, var: Var| ctl(r, &|r| Ok(What::Part { name: self.name(r)?, var }));
        if let Some(m) = self.modifier(kind, r)? {
            return Ok(Some(m));
        }
        Ok(Some(match kind {
            "NiTransformController" => ctl(r, &|_| Ok(What::Move))?,
            "NiVisController" => ctl(r, &|_| Ok(What::Show))?,
            "BSEffectShaderPropertyFloatController" => ctl(r, &|r| Ok(What::Effect(r.u32()?)))?,
            "BSEffectShaderPropertyColorController" => ctl(r, &|r| Ok(What::EffectColor(r.u32()?)))?,
            "BSLightingShaderPropertyFloatController" => ctl(r, &|r| Ok(What::Light(r.u32()?)))?,
            "BSLightingShaderPropertyColorController" => ctl(r, &|r| Ok(What::LightColor(r.u32()?)))?,
            "BSNiAlphaPropertyTestRefController" => ctl(r, &|_| Ok(What::Cut))?,
            "NiPSysEmitterCtlr" => ctl(r, &|r| Ok(What::Birth { name: self.name(r)?, on: r.i32()? }))?,
            "BSPSysMultiTargetEmitterCtlr" => ctl(r, &|r| {
                let b = What::Birth { name: self.name(r)?, on: r.i32()? };
                r.take(6)?;
                Ok(b)
            })?,
            "NiPSysModifierActiveCtlr" => part(r, Var::Active)?,
            "NiPSysGravityStrengthCtlr" => part(r, Var::Gravity)?,
            "NiPSysEmitterSpeedCtlr" => part(r, Var::Speed)?,
            "NiPSysEmitterInitialRadiusCtlr" => part(r, Var::Radius)?,
            "NiPSysEmitterLifeSpanCtlr" => part(r, Var::Life)?,
            "NiPSysEmitterDeclinationCtlr" => part(r, Var::Declination)?,
            "NiPSysEmitterPlanarAngleCtlr" => part(r, Var::Planar)?,
            "NiPSysInitialRotSpeedCtlr" => part(r, Var::Spin)?,
            "NiFloatExtraDataController" => ctl(r, &|r| self.name(r).map(|_| What::Other))?,
            "NiPSysUpdateCtlr" => {
                let (next, time, target) = self.time(r)?;
                Block::Ctl(Box::new(Ctl { next, time, target, interp: -1, what: What::Other }))
            }
            "NiMultiTargetTransformController" => {
                let (next, time, target) = self.time(r)?;
                let n = r.u16()? as usize;
                r.many(n, 4, |r| r.i32())?;
                Block::Ctl(Box::new(Ctl { next, time, target, interp: -1, what: What::Move }))
            }
            "NiControllerManager" => {
                let (next, time, target) = self.time(r)?;
                r.u8()?;
                let all = r.refs()?;
                r.i32()?;
                Block::Ctl(Box::new(Ctl { next, time, target, interp: -1, what: What::Manager(all) }))
            }
            "NiControllerSequence" => {
                let name = self.name(r)?;
                let n = r.u32()? as usize;
                r.u32()?;
                let items = r.many(n, 29, |r| {
                    let (interp, ctl) = (r.i32()?, r.i32()?);
                    r.u8()?;
                    let node = self.name(r)?;
                    r.take(12)?;
                    Ok(Item { interp, ctl, node, id: self.name(r)? })
                })?;
                r.take(8)?;
                let s = Sequence { name, items, cycle: r.u32()?, freq: r.f()?, start: r.f()?, stop: r.f()? };
                r.take(8)?;
                let n = r.u16()? as usize;
                r.many(n, 4, |r| r.i32())?;
                Block::Sequence(Box::new(s))
            }
            "NiFloatInterpolator" => Block::Interp(Interp::Float(r.f()?, r.i32()?)),
            "NiBoolInterpolator" | "NiBoolTimelineInterpolator" => Block::Interp(Interp::Bool(r.u8()? == 1, r.i32()?)),
            "NiPoint3Interpolator" => Block::Interp(Interp::Point(r.fs()?, r.i32()?)),
            "NiTransformInterpolator" => Block::Interp(Interp::Move(r.fs()?, r.fs()?, r.f()?, r.i32()?)),
            "NiBlendFloatInterpolator" | "NiBlendBoolInterpolator" | "NiBlendPoint3Interpolator" => {
                r.take(if kind.contains("Float") { 10 } else if kind.contains("Bool") { 7 } else { 18 })?;
                Block::Interp(Interp::Blend)
            }
            // Здесь вид ключей записан всегда, даже когда их нет.
            "NiFloatData" => {
                let k = self.group(r, |r| r.f())?;
                Block::Floats(k)
            }
            "NiBoolData" => Block::Bools(self.group(r, |r| Ok((r.u8()? == 1) as u8 as f32))?),
            "NiPosData" => Block::Points(self.group(r, |r| r.fs())?),
            "NiTransformData" => {
                let n = r.u32()? as usize;
                let turn = if n == 0 { Turns::None } else {
                    match r.u32()? {
                        4 => Turns::Axes([self.group(r, |r| r.f())?, self.group(r, |r| r.f())?, self.group(r, |r| r.f())?]),
                        k => Turns::Quat(r.many(n, 20, |r| {
                            let v = (r.f()?, r.fs()?);
                            if k == 3 {
                                r.take(12)?;
                            }
                            Ok(v)
                        })?),
                    }
                };
                Block::Moves(Box::new(Moves { turn, pos: self.group(r, |r| r.fs())?, scale: self.group(r, |r| r.f())? }))
            }
            "NiParticleSystem" | "BSStripParticleSystem" => {
                let av = self.av(r)?;
                let mut p = Particles { av, strip: kind.starts_with("BSStrip"), ..Default::default() };
                if self.bs == 100 {
                    r.take(20)?;
                    (p.shader, p.alpha) = (r.i32()?, r.i32()?);
                    r.take(16)?;
                    p.data = r.i32()?;
                } else {
                    p.data = r.i32()?;
                    r.i32()?;
                    let n = r.u32()? as usize;
                    r.take(n.checked_mul(8).context(t!("слишком много материалов"))?)?;
                    r.take(5)?;
                    (p.shader, p.alpha) = (r.i32()?, r.i32()?);
                    r.take(8)?;
                }
                p.world = r.u8()? != 0;
                p.mods = r.refs()?;
                Block::Particles(Box::new(p))
            }
            "NiPSysData" | "BSStripPSysData" => {
                r.u32()?;
                let most = r.u16()? as usize;
                // Флаги, границы и прочее: у частиц здесь только признаки, без самих вершин.
                r.take(33)?;
                r.take(8)?;
                let n = r.u32()? as usize;
                let cells = r.many(n, 16, |r| r.fs())?;
                let (aspect, aspect_flags, fast) = (r.f()?, r.u16()?, r.fs()?);
                r.u8()?;
                if kind.starts_with("BSStrip") {
                    r.take(11)?;
                }
                Block::PData(Box::new(PData { most, cells, aspect, aspect_flags, fast }))
            }
            _ => return Ok(None),
        }))
    }

    fn modifier(&self, kind: &str, r: &mut R) -> Result<Option<Block>> {
        const KNOWN: [&str; 21] = ["NiPSysBoxEmitter", "NiPSysCylinderEmitter", "NiPSysSphereEmitter", "NiPSysMeshEmitter", "NiPSysAgeDeathModifier", "NiPSysSpawnModifier", "NiPSysGravityModifier", "NiPSysDragModifier", "NiPSysRotationModifier", "NiPSysBombModifier", "NiPSysPositionModifier", "NiPSysBoundUpdateModifier", "NiPSysColliderManager", "BSPSysScaleModifier", "BSPSysSimpleColorModifier", "BSPSysSubTexModifier", "BSPSysInheritVelocityModifier", "BSPSysLODModifier", "BSPSysStripUpdateModifier", "BSWindModifier", "BSPSysRecycleBoundModifier"];
        if !KNOWN.contains(&kind) {
            return Ok(None);
        }
        let (name, order) = (self.name(r)?, r.u32()?);
        r.i32()?;
        let active = r.u8()? != 0;
        let kind = match kind {
            "NiPSysBoxEmitter" => self.emitter(r, |r| Ok(From::Box(r.i32()?, r.fs()?)))?,
            "NiPSysCylinderEmitter" => self.emitter(r, |r| Ok(From::Cylinder(r.i32()?, r.f()?, r.f()?)))?,
            "NiPSysSphereEmitter" => self.emitter(r, |r| Ok(From::Sphere(r.i32()?, r.f()?)))?,
            "NiPSysMeshEmitter" => self.emitter(r, |r| Ok(From::Mesh { shapes: r.refs()?, look: r.u32()?, spot: r.u32()?, axis: r.fs()? }))?,
            "NiPSysAgeDeathModifier" => {
                r.take(5)?;
                ModKind::AgeDeath
            }
            "NiPSysGravityModifier" => {
                let (node, axis, decay, strength, point, turbulence) = (r.i32()?, r.fs()?, r.f()?, r.f()?, r.u32()? == 1, r.f()?);
                r.take(5)?;
                ModKind::Gravity { node, axis, decay, strength, point, turbulence }
            }
            "NiPSysDragModifier" => ModKind::Drag { node: r.i32()?, axis: r.fs()?, part: r.f()?, range: r.f()?, falloff: r.f()? },
            "NiPSysRotationModifier" => {
                let (speed, angle, sign) = (r.fs()?, r.fs()?, r.u8()? != 0);
                r.take(13)?;
                ModKind::Rotation { speed, angle, sign }
            }
            "NiPSysBombModifier" => ModKind::Bomb { node: r.i32()?, axis: r.fs()?, decay: r.f()?, delta: r.f()?, fade: r.u32()?, shape: r.u32()? },
            "BSPSysScaleModifier" => {
                let n = r.u32()? as usize;
                ModKind::Scale(r.many(n, 4, |r| r.f())?)
            }
            "BSPSysSimpleColorModifier" => ModKind::Color { at: r.fs()?, colors: [r.fs()?, r.fs()?, r.fs()?] },
            "BSPSysSubTexModifier" => ModKind::Cells(r.fs()?),
            "BSPSysInheritVelocityModifier" => ModKind::Inherit { node: r.i32()?, chance: r.f()?, mult: r.f()?, vary: r.f()? },
            "BSWindModifier" => ModKind::Wind(r.f()?),
            _ => {
                r.take(match kind {
                    "NiPSysSpawnModifier" => 26,
                    "NiPSysPositionModifier" => 0,
                    "NiPSysBoundUpdateModifier" => 2,
                    "BSPSysLODModifier" => 16,
                    "BSPSysRecycleBoundModifier" => 28,
                    _ => 4,
                })?;
                ModKind::Other
            }
        };
        Ok(Some(Block::Mod(Box::new(Mod { name, order, active, kind }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_goes_round() {
        let t = |k: u16, x: f32| Time { flags: 8 | k << 1, freq: 2.0, phase: 0.5, start: 1.0, stop: 3.0 }.at(x);
        assert_eq!([0.5, 1.5, 2.0].map(|x| t(0, x)), [1.5, 1.5, 2.5]);
        assert_eq!([1.5, 2.5].map(|x| t(1, x)), [2.5, 1.5]);
        assert_eq!([0.0, 1.0, 9.0].map(|x| t(2, x)), [1.0, 2.5, 3.0]);
        assert_eq!(cycle(5.0, 1.0, 1.0, 0), 1.0);
    }
    #[test]
    fn keys_are_interpolated() {
        let k = |kind, t: [(f32, f32, f32, f32); 2]| Keys { kind, k: t.to_vec() };
        let line = k(1, [(1.0, 10.0, 0.0, 0.0), (3.0, 20.0, 0.0, 0.0)]);
        assert_eq!([0.0, 1.5, 9.0].map(|t| line.at(t).unwrap()), [10.0, 12.5, 20.0]);
        assert_eq!(k(5, [(1.0, 10.0, 0.0, 0.0), (3.0, 20.0, 0.0, 0.0)]).at(2.9), Some(10.0));
        // Касательные, равные разности, дают прямую; нулевые — плавный ход с серединой посередине.
        assert_eq!(k(2, [(0.0, 0.0, 0.0, 1.0), (1.0, 1.0, 1.0, 0.0)]).at(0.25), Some(0.25));
        assert_eq!(k(2, [(0.0, 0.0, 0.0, 0.0), (1.0, 1.0, 0.0, 0.0)]).at(0.25), Some(0.15625));
        assert_eq!(Keys::<f32>::default().at(0.0), None);
    }
    #[test]
    fn turns_agree_with_each_other() {
        // Четверть оборота вокруг Z: углами и кватернионом.
        let h = std::f32::consts::FRAC_PI_4;
        let q = Turns::Quat(vec![(0.0, [1.0, 0.0, 0.0, 0.0]), (1.0, [h.cos(), 0.0, 0.0, h.sin()])]);
        let one = |v: f32| Keys { kind: 1, k: vec![(0.0, 0.0, 0.0, 0.0), (1.0, v, 0.0, 0.0)] };
        let a = Turns::Axes([one(0.0), one(0.0), one(h * 2.0)]);
        for t in [0.0, 0.3, 1.0] {
            let (x, y) = (q.at(t).unwrap(), a.at(t).unwrap());
            assert!((0..9).all(|i| (x[i / 3][i % 3] - y[i / 3][i % 3]).abs() < 1e-5), "{t}: {x:?} {y:?}");
        }
        let r = Transform { r: q.at(1.0).unwrap(), ..Default::default() }.rot([1.0, 0.0, 0.0]);
        assert!((r[1] - 1.0).abs() < 1e-5, "X уходит в Y: {r:?}");
        // Порядок осей: сначала X, потом Z.
        let v = Transform { r: axes(h * 2.0, 0.0, h * 2.0), ..Default::default() }.rot([0.0, 1.0, 0.0]);
        assert!((v[2] - 1.0).abs() < 1e-5, "Y поднимается к Z и там остаётся: {v:?}");
    }
}
