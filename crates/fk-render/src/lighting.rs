//! Шейдер обычных поверхностей: какой вариант выбрать и чем заполнить его буферы.
//!
//! Номера констант и смысл битов — по открытым описаниям: aers/Skyrim-SE-Shader-Tools и CommonLibSSE-NG (MIT).
use crate::camera::Camera;
use crate::fxp::Shader;
use fk_model::nif::{Lighting, Transform};

pub mod flag {
    pub const VERTEX_COLOR: u32 = 1;
    pub const SKINNED: u32 = 1 << 1;
    pub const MODEL_SPACE_NORMALS: u32 = 1 << 2;
    pub const SPECULAR: u32 = 1 << 9;
    pub const SOFT: u32 = 1 << 10;
    pub const RIM: u32 = 1 << 11;
    pub const BACK: u32 = 1 << 12;
    pub const PROJECTED_UV: u32 = 1 << 15;
    pub const ANISO: u32 = 1 << 16;
    pub const AMBIENT_SPECULAR: u32 = 1 << 17;
    pub const WORLD_MAP: u32 = 1 << 18;
    pub const ALPHA_TEST: u32 = 1 << 20;
}
pub mod kind {
    pub const PLAIN: u32 = 0;
    pub const ENVMAP: u32 = 1;
    pub const GLOW: u32 = 2;
    pub const PARALLAX: u32 = 3;
    pub const FACE: u32 = 4;
    pub const FACE_TINT: u32 = 5;
    pub const HAIR: u32 = 6;
    /// Земля: шесть слоёв текстур по долям в вершинах.
    pub const LAND: u32 = 8;
    pub const LAYERS: u32 = 11;
    /// Листва, которую качает ветер: прозрачность вершин у неё означает его силу.
    pub const TREE: u32 = 12;
    pub const EYE: u32 = 16;
}

/// Флаг материала по его номеру в общем 64-битном наборе.
pub fn has(p: &Lighting, bit: u32) -> bool {
    p.flags[(bit / 32) as usize] >> (bit % 32) & 1 != 0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Technique(pub u32);
impl Technique {
    pub fn new(p: &Lighting, colors: bool, alpha_test: bool, skinned: bool) -> Technique {
        let on = |c: bool, f: u32| if c { f } else { 0 };
        // Вид берётся из материала, но действует только вместе со своим флагом: так же решает игра.
        let k = match p.kind {
            // У материалов PBR свои виды; в шейдерах игры есть только свечение.
            _ if p.pbr() => if has(p, 38) { kind::GLOW } else { kind::PLAIN },
            1 if has(p, 7) => kind::ENVMAP,
            2 if has(p, 38) => kind::GLOW,
            3 if has(p, 11) => kind::PARALLAX,
            4 if has(p, 10) => kind::FACE,
            5 if has(p, 21) => kind::FACE_TINT,
            6 if has(p, 18) => kind::HAIR,
            11 if has(p, 56) => kind::LAYERS,
            16 if has(p, 17) => kind::EYE,
            _ if has(p, 61) => kind::TREE,
            _ => kind::PLAIN,
        };
        let own = !p.pbr();
        Technique(k << 24
            | on(colors && has(p, 37), flag::VERTEX_COLOR)
            | on(skinned, flag::SKINNED)
            | on(has(p, 12), flag::MODEL_SPACE_NORMALS)
            | on(has(p, 0), flag::SPECULAR)
            | on(own && has(p, 57), flag::SOFT)
            | on(own && has(p, 58), flag::RIM)
            | on(own && has(p, 59), flag::BACK)
            | on(own && has(p, 53), flag::ANISO)
            | on(alpha_test, flag::ALPHA_TEST))
    }
    pub fn kind(self) -> u32 {
        self.0 >> 24 & 63
    }
    pub fn is(self, f: u32) -> bool {
        self.0 & f != 0
    }
    /// Номер вершинного шейдера: в нём различаются не все признаки.
    pub fn vertex(self) -> u32 {
        use flag::*;
        let view = if self.0 & (SPECULAR | RIM | AMBIENT_SPECULAR) != 0 { SPECULAR } else { 0 };
        self.0 & (0x3F00_0000 | VERTEX_COLOR | SKINNED | MODEL_SPACE_NORMALS | PROJECTED_UV | WORLD_MAP) | view
    }
    pub fn pixel(self) -> u32 {
        use flag::*;
        // Число источников света передаётся константой, а не номером.
        let mut f = self.0 & !0x1F8;
        if f & MODEL_SPACE_NORMALS == 0 {
            f &= !SKINNED;
        }
        f | VERTEX_COLOR
    }
    /// Освещение считается в пространстве мира, а не предмета.
    pub fn in_world(self) -> bool {
        self.is(flag::SKINNED) || matches!(self.kind(), kind::ENVMAP | kind::LAYERS | kind::EYE)
    }
}

/// Лампа: место, радиус и цвет, уже умноженный на силу.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lamp {
    pub pos: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
}
/// Больше ламп на одну форму шейдер игры не принимает.
pub const LAMPS: usize = 7;

/// Свет сцены просмотра.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Направление на источник.
    pub dir: [f32; 3],
    pub color: [f32; 3],
    /// Рассеянный свет: для красного, зелёного и синего — вклад нормали и постоянная часть.
    pub ambient: [[f32; 4]; 3],
    pub fog: Fog,
}
/// Туман: цвет вблизи и вдали, начало, конец, степень и предел.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fog {
    pub near: [f32; 3],
    pub far: [f32; 3],
    pub range: [f32; 4],
}
impl Fog {
    pub fn on(&self) -> bool {
        self.range[3] > 0.0 && self.range[1] > self.range[0]
    }
    /// Числа для шейдера: расстояние превращается в долю от начала до конца. Без тумана предел равен нулю.
    pub fn params(&self) -> [f32; 4] {
        let [from, to, power, most] = self.range;
        if !self.on() {
            return [0.0, 0.0, 1.0, 0.0];
        }
        [from / (to - from), 1.0 / (to - from), if power > 0.0 { power } else { 1.0 }, most.min(1.0)]
    }
    /// Доля тумана на этом расстоянии.
    pub fn at(&self, far: f32) -> f32 {
        let [a, b, p, m] = self.params();
        (far * b - a).clamp(0.0, 1.0).powf(p).min(m)
    }
}
impl Light {
    /// Свет из-за плеча того, кто смотрит на модель этой камерой.
    pub fn behind(c: &crate::camera::Camera) -> Light {
        let mut l = Light::default();
        // Обычный свет поставлен для взгляда под углом 0,6.
        let (s, k) = (0.6 - c.yaw).sin_cos();
        let [x, y, z] = l.dir;
        l.dir = [x * k - y * s, x * s + y * k, if c.pitch < 0.0 { -z } else { z }];
        l
    }
}
impl Default for Light {
    fn default() -> Self {
        let a = 0.35;
        Light { dir: [0.35, -0.55, 0.76], color: [1.0; 3], ambient: [[0.0, 0.0, 0.0, a]; 3], fog: Fog::default() }
    }
}

/// Три буфера одного шейдера: «приём», «материал», «предмет».
pub type Buffers = [Vec<f32>; 3];

pub(crate) struct Fill<'a> {
    s: &'a Shader,
    /// Константы, которые стоят в начале своих буферов.
    first: [usize; 3],
    pub b: Buffers,
}
impl Fill<'_> {
    pub fn new(s: &Shader, first: [usize; 3]) -> Fill<'_> {
        Fill { s, first, b: s.sizes.map(|n| vec![0.0; n as usize * 4]) }
    }
    pub fn set(&mut self, buffer: usize, constant: usize, v: &[f32]) {
        let at = self.s.table[constant] as usize;
        // Ноль в таблице — либо первая константа буфера, либо такой константы в шейдере нет.
        if at == 0 && self.first[buffer] != constant {
            return;
        }
        if let Some(x) = self.b[buffer].get_mut(at..at + v.len()) {
            x.copy_from_slice(v);
        }
    }
}
pub(crate) fn rows(t: &Transform) -> [f32; 12] {
    std::array::from_fn(|i| if i % 4 == 3 { t.t[i / 4] } else { t.r[i / 4][i % 4] * t.s })
}
fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.map(|x| x / l)
}
/// Обратный поворот: из мира в предмет.
fn unrot(t: &Transform, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| t.r[0][i] * v[0] + t.r[1][i] * v[1] + t.r[2][i] * v[2])
}

pub fn vertex_buffers(s: &Shader, t: Technique, p: &Lighting, world: &Transform, eye: [f32; 3], fog: &Fog) -> Buffers {
    let mut f = Fill::new(s, [12, 9, 0]);
    f.set(0, 13, &fog.params());
    f.set(0, 14, &fog.near);
    f.set(0, 15, &fog.far);
    f.set(1, 11, &[p.uv_offset[0], p.uv_offset[1], p.uv_scale[0], p.uv_scale[1]]);
    if t.kind() == kind::EYE {
        if let Some(e) = p.extra.get(1..7) {
            f.set(1, 9, &e[..3]);
            f.set(1, 10, &e[3..]);
        }
    }
    f.set(2, 0, &rows(world));
    f.set(2, 1, &rows(world));
    let eye = if t.in_world() { eye } else {
        let d = unrot(world, std::array::from_fn(|i| eye[i] - world.t[i]));
        d.map(|x| x / world.s)
    };
    f.set(2, 2, &eye);
    f.b
}

/// Срединная шероховатость карт `_rmaos` (396 карт из 2772): сами карты шейдер игры не читает.
const ROUGH: f32 = 0.74;
/// Блик шейдера игры, похожий на блик шероховатой поверхности: сила и резкость.
/// Степень 2/r⁴ − 2 и множитель (n + 2)/8 — обычная замена микрограней степенью косинуса.
fn gloss(share: f32, rough: f32) -> (f32, f32) {
    let n = (2.0 / rough.clamp(0.2, 1.0).powi(4) - 2.0).max(1.0);
    (share.clamp(0.0, 1.0) * (n + 2.0) / 8.0, n)
}

/// `lamps` — места ламп от камеры, как и `world`.
pub fn pixel_buffers(s: &Shader, t: Technique, p: &Lighting, world: &Transform, light: &Light, lamps: &[Lamp], env_mask: bool) -> Buffers {
    let mut f = Fill::new(s, [19, 24, 3]);
    // Без ограничения яркости.
    f.set(0, 20, &[1e6, 1e6, 1e6, 0.0]);
    let x = |i: usize| p.extra.get(i).copied().unwrap_or(0.0);
    match t.kind() {
        kind::ENVMAP => f.set(1, 21, &[x(0), env_mask as u8 as f32]),
        kind::EYE => f.set(1, 21, &[x(0), env_mask as u8 as f32]),
        kind::FACE_TINT | kind::HAIR => f.set(1, 23, &[x(0), x(1), x(2)]),
        // Резкость блика каждого слоя.
        kind::LAND => {
            f.set(1, 32, &[x(0), x(1), x(2), x(3)]);
            f.set(1, 33, &[x(4), x(5)]);
        }
        // Толщина слоя, преломление, масштаб текстуры.
        kind::LAYERS => {
            f.set(1, 27, &[x(0), x(1), x(2), x(3)]);
            f.set(1, 21, &[x(4), env_mask as u8 as f32]);
        }
        _ => {}
    }
    if t.is(flag::SPECULAR) {
        let (k, sharp) = if p.pbr() { gloss(p.glossiness, ROUGH * p.specular_mult) } else { (p.specular_mult, p.glossiness) };
        let color = if p.pbr() { [k; 3] } else { p.specular.map(|x| x * k) };
        f.set(1, 25, &[color[0], color[1], color[2], sharp]);
    }
    if t.is(flag::SOFT | flag::RIM) {
        f.set(1, 28, &p.effects);
    }
    let (mut dir, mut amb) = (light.dir, light.ambient);
    if !t.in_world() {
        dir = unrot(world, dir);
        for a in &mut amb {
            let n = unrot(world, [a[0], a[1], a[2]]);
            a[..3].copy_from_slice(&n);
        }
    }
    let near = &lamps[..lamps.len().min(LAMPS)];
    if !near.is_empty() {
        f.set(2, 0, &[near.len() as f32, 0.0]);
        let (mut at, mut color) = (vec![], vec![]);
        for l in near {
            let (p, r) = if t.in_world() { (l.pos, l.radius) } else {
                let d = unrot(world, std::array::from_fn(|i| l.pos[i] - world.t[i]));
                (d.map(|x| x / world.s), l.radius / world.s)
            };
            at.extend([p[0], p[1], p[2], r]);
            color.extend([l.color[0], l.color[1], l.color[2], 0.0]);
        }
        f.set(2, 1, &at);
        f.set(2, 2, &color);
    }
    f.set(2, 3, &norm(dir));
    f.set(2, 4, &light.color);
    f.set(2, 5, &amb.concat());
    f.set(2, 7, &[1.0, if t.is(flag::SPECULAR) { 1.0 } else { 0.0 }, p.alpha, 0.0]);
    if has(p, 22) {
        f.set(2, 8, &p.emissive.map(|x| x * p.emissive_mult));
    }
    f.set(2, 16, &[0.0, 1.0, 0.0, 0.0]);
    f.b
}

/// Буфер кадра `b12`: матрицы камеры и размеры.
pub fn frame_buffer(cam: &Camera, aspect: f32) -> Vec<f32> {
    let vp = cam.matrix(aspect);
    let mut b = vec![0.0f32; 45 * 4];
    let mut put = |row: usize, m: &[[f32; 4]; 4]| (0..4).for_each(|i| b[(row + i) * 4..][..4].copy_from_slice(&m[i]));
    // Вид — поворот в оси камеры: по нему считаются нормали экрана.
    let (r, u, d) = cam.axes();
    let e = cam.eye();
    let row = |a: [f32; 3]| [a[0], a[1], a[2], -(a[0] * e[0] + a[1] * e[1] + a[2] * e[2])];
    put(0, &[row(r), row(u), row(d), [0.0, 0.0, 0.0, 1.0]]);
    for at in [8, 12, 16] {
        put(at, &vp);
    }
    b[42 * 4] = 1.0;
    b[43 * 4..].fill(1.0);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shader(n: usize, sizes: [u8; 3], at: &[(usize, u8)]) -> Shader {
        let mut table = vec![0; n];
        at.iter().for_each(|x| table[x.0] = x.1);
        Shader { id: 0, vertex: 0, table, sizes, code: 0..0 }
    }
    #[test]
    fn technique_follows_material() {
        // Обычный блестящий предмет с цветом вершин: флаги 0, 22, 31 и 32, 37.
        let mut p = Lighting { flags: [0x8040_0001, 0x21], ..Default::default() };
        let t = Technique::new(&p, true, false, false);
        assert_eq!((t.0, t.vertex(), t.pixel()), (0x201, 0x201, 0x201));
        assert_eq!(Technique::new(&p, false, true, false).pixel(), 0x10_0201);
        // Отражение: без своего флага вид не действует.
        p.kind = 1;
        assert_eq!(Technique::new(&p, false, false, false).kind(), 0);
        p.flags[0] |= 1 << 7;
        let t = Technique::new(&p, false, false, false);
        assert_eq!((t.vertex(), t.pixel(), t.in_world()), (0x100_0200, 0x100_0201, true));
        // Фигура с костями: бит костей у пиксельного шейдера остаётся только при нормалях в пространстве модели.
        let mut q = Lighting { flags: [1, 0], ..Default::default() };
        assert_eq!((Technique::new(&q, false, false, true).vertex(), Technique::new(&q, false, false, true).pixel()), (0x202, 0x201));
        q.flags[0] |= 1 << 12;
        assert_eq!((Technique::new(&q, false, false, true).vertex(), Technique::new(&q, false, false, true).pixel()), (0x206, 0x207));
        // Подсветка края требует направления взгляда, хотя блеска нет.
        let p = Lighting { flags: [0, 1 << (58 - 32)], ..Default::default() };
        assert_eq!(Technique::new(&p, false, false, false).vertex(), 0x200);
    }
    #[test]
    fn fog_grows_with_distance() {
        let f = Fog { range: [100.0, 300.0, 1.0, 0.8], ..Default::default() };
        assert_eq!([50.0, 100.0, 200.0, 290.0, 9000.0].map(|d| (f.at(d) * 100.0).round()), [0.0, 0.0, 50.0, 80.0, 80.0]);
        assert_eq!((Fog::default().at(1e9), Fog::default().params()), (0.0, [0.0, 0.0, 1.0, 0.0]));
    }
    #[test]
    fn lamps_move_into_object_space() {
        // Места из шейдера игры: 15-й вектор — места ламп, 22-й — цвета, 29-й — их число.
        let s = shader(64, [2, 15, 30], &[(0, 116), (1, 60), (2, 88), (3, 0)]);
        let p = Lighting { flags: [1, 0], ..Default::default() };
        let w = Transform { t: [5.0, 0.0, 0.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 2.0 };
        let l = [Lamp { pos: [5.0, 4.0, 6.0], radius: 100.0, color: [0.5, 0.25, 1.0] }; 9];
        let b = pixel_buffers(&s, Technique::new(&p, false, false, false), &p, &w, &Light::default(), &l, false);
        assert_eq!((b[2][116], &b[2][60..64], &b[2][88..92]), (7.0, &[2.0, 0.0, 3.0, 50.0][..], &[0.5, 0.25, 1.0, 0.0][..]));
        // Фигура с костями считается в мире.
        let b = pixel_buffers(&s, Technique::new(&p, false, false, true), &p, &w, &Light::default(), &l[..1], false);
        assert_eq!((b[2][116], &b[2][60..64]), (1.0, &[5.0, 4.0, 6.0, 100.0][..]));
        assert_eq!(pixel_buffers(&s, Technique::new(&p, false, false, false), &p, &w, &Light::default(), &[], false)[2][116], 0.0);
    }
    /// Числа стены из мода с PBR: как обычный блик 0,04 — это степень, при которой он ложится на всю поверхность.
    #[test]
    fn pbr_material_does_not_burn_out() {
        let s = shader(64, [2, 15, 30], &[(25, 16)]);
        let p = Lighting { flags: [0x8240_0301, 0x0080_8021 | 0xF << 25], specular: [1.0; 3], specular_mult: 1.0, glossiness: 0.04, ..Default::default() };
        let t = Technique::new(&p, true, false, false);
        assert!(p.pbr() && t.kind() == kind::PLAIN && t.is(flag::SPECULAR) && !t.is(flag::SOFT | flag::RIM | flag::BACK));
        let b = pixel_buffers(&s, t, &p, &Transform::default(), &Light::default(), &[], false);
        assert!(b[1][16] < 0.05 && b[1][19] > 1.0, "{:?}", &b[1][16..20]);
        // Свечение из карты остаётся, а без признака PBR числа идут в шейдер как есть.
        assert_eq!(Technique::new(&Lighting { flags: [1, 1 << 23 | 1 << 6], ..Default::default() }, false, false, false).kind(), kind::GLOW);
        let old = Lighting { flags: [1, 0], ..p };
        assert_eq!(&pixel_buffers(&s, Technique::new(&old, false, false, false), &old, &Transform::default(), &Light::default(), &[], false)[1][16..20], [1.0, 1.0, 1.0, 0.04]);
    }
    #[test]
    fn light_moves_into_object_space() {
        let s = shader(64, [2, 15, 30], &[(3, 0), (4, 4), (5, 44), (7, 12), (25, 16)]);
        let p = Lighting { flags: [1, 0], alpha: 0.5, specular: [1.0, 0.5, 0.0], specular_mult: 2.0, glossiness: 80.0, ..Default::default() };
        // Поворот на 90° вокруг Z: ось X предмета смотрит вдоль Y мира.
        let w = Transform { t: [5.0, 0.0, 0.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 2.0 };
        let l = Light { dir: [0.0, 3.0, 0.0], color: [0.1, 0.2, 0.3], ambient: [[0.0, 1.0, 0.0, 0.25]; 3], ..Default::default() };
        let b = pixel_buffers(&s, Technique::new(&p, false, false, false), &p, &w, &l, &[], false);
        assert_eq!((&b[2][..3], &b[2][4..7], &b[2][44..48], &b[2][12..15]), (&[1.0, 0.0, 0.0][..], &[0.1, 0.2, 0.3][..], &[1.0, 0.0, 0.0, 0.25][..], &[1.0, 1.0, 0.5][..]));
        assert_eq!(&b[1][16..20], [2.0, 1.0, 0.0, 80.0]);
        let v = shader(20, [4, 3, 15], &[(1, 12), (2, 24), (11, 8)]);
        let b = vertex_buffers(&v, Technique(0x200), &p, &w, [5.0, 4.0, 0.0], &Fog::default());
        assert_eq!((&b[2][24..27], &b[2][..4]), (&[2.0, 0.0, 0.0][..], &[0.0, -2.0, 0.0, 5.0][..]));
    }
}
