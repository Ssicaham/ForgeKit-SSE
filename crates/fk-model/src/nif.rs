//! Чтение NIF версии 20.2.0.7 (Skyrim 2011 года и Special Edition).
//!
//! Раскладка блоков проверяется самим файлом: в заголовке записан размер каждого блока, и разбор обязан
//! сойтись с ним до байта (`Nif::unread`). Незнакомые блоки пропускаются по размеру.
pub mod anim;
pub mod graft;
pub mod havok;
pub mod raw;
pub mod seam;

use anyhow::{bail, ensure, Context, Result};

/// Номер блока; отрицательный — ссылки нет.
pub type Ref = i32;
pub type V2 = [f32; 2];
pub type V3 = [f32; 3];
pub type V4 = [f32; 4];

pub struct Nif {
    /// 83 — Skyrim 2011 года, 100 — Special Edition.
    pub bs: u32,
    pub blocks: Vec<Block>,
    pub kinds: Vec<String>,
    pub roots: Vec<Ref>,
    /// Имена из заголовка: среди них пути к файлам поведения.
    pub names: Vec<String>,
    /// Сколько байт осталось непрочитанными в знакомых блоках: (номер, лишние байты). В целом файле пусто.
    pub unread: Vec<(usize, usize)>,
    /// Повреждённые блоки: (номер, причина).
    pub broken: Vec<(usize, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub t: V3,
    /// Строки матрицы поворота.
    pub r: [V3; 3],
    pub s: f32,
}
impl Default for Transform {
    fn default() -> Self {
        Transform { t: [0.0; 3], r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], s: 1.0 }
    }
}
impl Transform {
    pub fn rot(&self, v: V3) -> V3 {
        self.r.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }
    pub fn point(&self, v: V3) -> V3 {
        let p = self.rot(v);
        std::array::from_fn(|i| p[i] * self.s + self.t[i])
    }
    /// Сначала `child`, затем `self`.
    pub fn then(&self, child: &Transform) -> Transform {
        let col = |i: usize| self.rot([child.r[0][i], child.r[1][i], child.r[2][i]]);
        let c = [col(0), col(1), col(2)];
        Transform { t: self.point(child.t), r: std::array::from_fn(|i| [c[0][i], c[1][i], c[2][i]]), s: self.s * child.s }
    }
}

#[derive(Default, Debug)]
pub struct Object {
    pub name: String,
    pub extra: Vec<Ref>,
    pub controller: Ref,
}
#[derive(Default, Debug)]
pub struct Av {
    pub o: Object,
    pub flags: u32,
    pub tr: Transform,
    pub collision: Ref,
}
#[derive(Default, Clone, Debug)]
pub struct Verts {
    pub pos: Vec<V3>,
    pub normal: Vec<V3>,
    pub tangent: Vec<V3>,
    pub bitangent: Vec<V3>,
    pub uv: Vec<V2>,
    pub color: Vec<V4>,
    /// До четырёх костей на вершину: вес и номер в списке костей.
    pub skin: Vec<([f32; 4], [u8; 4])>,
}
#[derive(Default, Debug)]
pub struct Shape {
    pub av: Av,
    pub skin: Ref,
    pub shader: Ref,
    pub alpha: Ref,
    /// Геометрия отдельным блоком (формат 2011 года) либо `-1`.
    pub data: Ref,
    pub verts: Verts,
    /// У лиц места вершин лежат отдельно, вместе с первой координатой бикасательной.
    pub side: Vec<f32>,
    pub tris: Vec<[u16; 3]>,
}
#[derive(Default, Debug)]
pub struct Partition {
    pub bones: Vec<u16>,
    /// Вершина раздела → вершина формы.
    pub map: Vec<u16>,
    pub weights: Vec<[f32; 4]>,
    pub index: Vec<[u8; 4]>,
    pub tris: Vec<[u16; 3]>,
}
#[derive(Debug)]
pub struct Bone {
    pub tr: Transform,
    pub weights: Vec<(u16, f32)>,
}
#[derive(Default, Debug, Clone)]
pub struct Lighting {
    pub kind: u32,
    pub name: String,
    pub controller: Ref,
    pub flags: [u32; 2],
    pub uv_offset: V2,
    pub uv_scale: V2,
    pub textures: Ref,
    pub emissive: V3,
    pub emissive_mult: f32,
    pub clamp: u32,
    pub alpha: f32,
    pub refraction: f32,
    pub glossiness: f32,
    pub specular: V3,
    pub specular_mult: f32,
    /// Мягкий свет и подсветка края.
    pub effects: V2,
    /// Поля, зависящие от вида: отражение, оттенок кожи и волос, слои, искры, глаза.
    pub extra: Vec<f32>,
}
impl Lighting {
    /// Материал для модов на шейдеры (PBR). Поля значат другое: `glossiness` — доля отражённого света (0,04 у камня),
    /// `specular_mult` — множитель шероховатости, а признаки мягкого света, края и слоёв — виды такого материала.
    pub fn pbr(&self) -> bool {
        self.flags[1] >> 23 & 1 != 0
    }
}
#[derive(Default, Debug, Clone)]
pub struct Effect {
    pub name: String,
    pub controller: Ref,
    pub flags: [u32; 2],
    pub uv_offset: V2,
    pub uv_scale: V2,
    pub source: String,
    pub clamp: u8,
    pub lighting: u8,
    pub env_min_lod: u8,
    pub falloff: V4,
    pub color: V4,
    pub color_mult: f32,
    pub soft_depth: f32,
    pub greyscale: String,
}

#[derive(Debug)]
pub enum Block {
    /// `only` — у переключателя виден один потомок.
    /// `billboard` — вид поворота к камере.
    Node { av: Av, children: Vec<Ref>, billboard: Option<u16>, only: Option<usize> },
    Shape(Box<Shape>),
    Geometry { verts: Box<Verts>, tris: Vec<[u16; 3]> },
    /// `parts` — часть тела каждого раздела кожи, если они указаны.
    SkinInstance { data: Ref, partition: Ref, root: Ref, bones: Vec<Ref>, parts: Vec<u16> },
    /// Именованная строка; `Prn` называет кость, на которую надет предмет.
    Text { name: String, value: String },
    /// Столкновения узла: какой это узел и какое у него тело.
    Hit { target: Ref, body: Ref },
    Rigid(Box<havok::Rigid>),
    Form(Box<havok::Form>),
    Joint(Box<havok::Joint>),
    Ctl(Box<anim::Ctl>),
    Interp(anim::Interp),
    Floats(anim::Keys<f32>),
    Bools(anim::Keys<f32>),
    Points(anim::Keys<V3>),
    Moves(Box<anim::Moves>),
    Sequence(Box<anim::Sequence>),
    Particles(Box<anim::Particles>),
    PData(Box<anim::PData>),
    Mod(Box<anim::Mod>),
    SkinData { tr: Transform, bones: Vec<Bone> },
    SkinPartition { verts: Box<Verts>, parts: Vec<Partition> },
    Lighting(Box<Lighting>),
    Effect(Box<Effect>),
    Textures(Vec<String>),
    /// Вода: какие возможности шейдера просит модель.
    Water(u32),
    /// Небо: купол, облака, звёзды. Что именно — говорит `kind`.
    Sky { texture: String, kind: u32 },
    Alpha { o: Object, flags: u16, threshold: u8 },
    /// Блок есть в файле, но этому модулю не нужен.
    Other,
    Broken,
}

struct R<'a> {
    b: &'a [u8],
    o: usize,
}
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.o.checked_add(n).and_then(|e| self.b.get(self.o..e)).context(t!("данные обрываются"))?;
        self.o += n;
        Ok(s)
    }
    fn a<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.a::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.a()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.a()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.a()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.a()?))
    }
    fn f(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.a()?))
    }
    fn fs<const N: usize>(&mut self) -> Result<[f32; N]> {
        let b = self.take(N * 4)?;
        Ok(std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())))
    }
    /// `n` элементов не меньше `min` байт каждый: повреждённое число не должно занять всю память.
    fn many<T>(&mut self, n: usize, min: usize, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        ensure!(n.saturating_mul(min) <= self.b.len() - self.o, tf!("элементов {n}, а данных меньше"));
        (0..n).map(|_| f(self)).collect()
    }
    fn refs(&mut self) -> Result<Vec<Ref>> {
        let n = self.u32()? as usize;
        self.many(n, 4, |r| r.i32())
    }
    fn text(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        Ok(latin(self.take(n)?))
    }
    /// Поворот, перенос, масштаб: такой порядок в данных скелета.
    fn bone_tr(&mut self) -> Result<Transform> {
        let r = self.fs::<9>()?;
        Ok(Transform { r: rows(r), t: self.fs()?, s: self.f()? })
    }
}
fn rows(r: [f32; 9]) -> [V3; 3] {
    [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]]
}
fn latin(b: &[u8]) -> String {
    let b = b.split(|x| *x == 0).next().unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(s) => s.into(),
        Err(_) => b.iter().map(|x| *x as char).collect(),
    }
}
/// Число половинной точности.
pub fn half(h: u16) -> f32 {
    let (s, e, m) = ((h >> 15) as u32, (h >> 10 & 31) as u32, (h & 1023) as u32);
    let v = match e {
        0 => m as f32 / 16_777_216.0,
        31 => return f32::from_bits(s << 31 | 0x7F80_0000 | m << 13),
        _ => f32::from_bits((e + 112) << 23 | m << 13),
    };
    if s == 1 { -v } else { v }
}
/// Байт 0…255 → −1…1.
fn unit(b: u8) -> f32 {
    b as f32 / 127.5 - 1.0
}

/// Вершины Special Edition: состав и смещения описаны одним числом.
fn packed(data: &[u8], desc: u64, n: usize) -> Result<Verts> {
    let size = (desc & 15) as usize * 4;
    let at = |shift: u32| (desc >> shift & 15) as usize * 4;
    let has = |bit: u32| desc >> (44 + bit) & 1 != 0;
    let mut v = Verts::default();
    if n == 0 {
        return Ok(v);
    }
    ensure!(size > 0 && data.len() >= n * size, t!("вершины не помещаются в данные"));
    let (uv, nr, tn, cl, sk) = (at(8), at(16), at(20), at(24), at(28));
    for x in data.chunks_exact(size).take(n) {
        let mut r = R { b: x, o: 0 };
        let mut bx = 0.0;
        if has(0) {
            v.pos.push(r.fs()?);
            if has(4) {
                bx = r.f()?;
            }
        }
        if has(1) {
            r.o = uv;
            v.uv.push([half(r.u16()?), half(r.u16()?)]);
        }
        let mut by = 0.0;
        if has(3) {
            r.o = nr;
            let b = r.a::<4>()?;
            v.normal.push([unit(b[0]), unit(b[1]), unit(b[2])]);
            by = unit(b[3]);
        }
        if has(3) && has(4) {
            r.o = tn;
            let b = r.a::<4>()?;
            v.tangent.push([unit(b[0]), unit(b[1]), unit(b[2])]);
            v.bitangent.push([bx, by, unit(b[3])]);
        }
        if has(5) {
            r.o = cl;
            v.color.push(r.a::<4>()?.map(|b| b as f32 / 255.0));
        }
        if has(6) {
            r.o = sk;
            let w = [r.u16()?, r.u16()?, r.u16()?, r.u16()?].map(half);
            v.skin.push((w, r.a()?));
        }
    }
    Ok(v)
}

/// Полоса треугольников → треугольники; вырожденные пропускаются.
fn strip(p: &[u16], out: &mut Vec<[u16; 3]>) {
    for (i, w) in p.windows(3).enumerate() {
        if w[0] != w[1] && w[1] != w[2] && w[0] != w[2] {
            out.push(if i % 2 == 0 { [w[0], w[1], w[2]] } else { [w[1], w[0], w[2]] });
        }
    }
}

struct Cx<'a> {
    bs: u32,
    strings: &'a [String],
}
impl Cx<'_> {
    fn name(&self, r: &mut R) -> Result<String> {
        // Неверный номер встречается в чужих моделях и рисовать не мешает.
        Ok(self.strings.get(r.u32()? as usize).cloned().unwrap_or_default())
    }
    fn object(&self, r: &mut R) -> Result<Object> {
        Ok(Object { name: self.name(r)?, extra: r.refs()?, controller: r.i32()? })
    }
    fn av(&self, r: &mut R) -> Result<Av> {
        let o = self.object(r)?;
        let flags = r.u32()?;
        let t = r.fs()?;
        let m = r.fs::<9>()?;
        Ok(Av { o, flags, tr: Transform { t, r: rows(m), s: r.f()? }, collision: r.i32()? })
    }

    fn geometry(&self, r: &mut R, strips: bool) -> Result<Block> {
        r.i32()?;
        let n = r.u16()? as usize;
        r.take(2)?;
        let mut v = Verts::default();
        if r.u8()? != 0 {
            v.pos = r.many(n, 12, |r| r.fs())?;
        }
        let flags = r.u16()?;
        r.u32()?;
        if r.u8()? != 0 {
            v.normal = r.many(n, 12, |r| r.fs())?;
            if flags & 0xF000 != 0 {
                v.tangent = r.many(n, 12, |r| r.fs())?;
                v.bitangent = r.many(n, 12, |r| r.fs())?;
            }
        }
        r.take(16)?;
        if r.u8()? != 0 {
            v.color = r.many(n, 16, |r| r.fs())?;
        }
        if flags & 1 != 0 {
            v.uv = r.many(n, 8, |r| r.fs())?;
        }
        r.u16()?;
        r.i32()?;
        let nt = r.u16()? as usize;
        let mut tris = vec![];
        if strips {
            let k = r.u16()? as usize;
            let len = r.many(k, 2, |r| r.u16())?;
            if r.u8()? != 0 {
                for l in len {
                    strip(&r.many(l as usize, 2, |r| r.u16())?, &mut tris);
                }
            }
        } else {
            r.u32()?;
            if r.u8()? != 0 {
                tris = r.many(nt, 6, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
            }
            let k = r.u16()? as usize;
            for _ in 0..k {
                let m = r.u16()? as usize;
                r.take(m * 2)?;
            }
        }
        Ok(Block::Geometry { verts: Box::new(v), tris })
    }

    /// Форма 2011 года: геометрия лежит в отдельном блоке.
    fn old_shape(&self, r: &mut R, kind: &str) -> Result<Block> {
        let av = self.av(r)?;
        let (data, skin) = (r.i32()?, r.i32()?);
        let n = r.u32()? as usize;
        r.take(n.checked_mul(8).context(t!("слишком много материалов"))?)?;
        r.take(5)?;
        let (shader, alpha) = (r.i32()?, r.i32()?);
        match kind {
            "BSLODTriShape" => drop(r.take(12)?),
            "BSSegmentedTriShape" => {
                let n = r.u32()? as usize;
                r.many(n, 9, |r| r.take(9).map(|_| ()))?;
            }
            _ => {}
        }
        Ok(Block::Shape(Box::new(Shape { av, skin, shader, alpha, data, ..Default::default() })))
    }

    /// Форма Special Edition: вершины внутри блока.
    fn shape(&self, r: &mut R, kind: &str) -> Result<Block> {
        let av = self.av(r)?;
        r.take(16)?;
        let (skin, shader, alpha) = (r.i32()?, r.i32()?, r.i32()?);
        let desc = r.u64()?;
        let (nt, nv) = (r.u16()? as usize, r.u16()? as usize);
        let size = r.u32()? as usize;
        let (mut verts, mut tris, mut side) = (Verts::default(), vec![], vec![]);
        if size > 0 {
            let vs = (desc & 15) as usize * 4 * nv;
            verts = packed(r.take(vs)?, desc, nv)?;
            tris = r.many(nt, 6, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
        }
        // Упрощённая копия для частиц.
        if r.u32()? > 0 {
            r.take(nv * 12 + nt * 6)?;
        }
        match kind {
            "BSDynamicTriShape" => {
                let n = r.u32()? as usize / 16;
                let p = r.many(n, 16, |r| r.fs::<4>())?;
                verts.pos = p.iter().map(|p| [p[0], p[1], p[2]]).collect();
                side = p.iter().map(|p| p[3]).collect();
            }
            "BSMeshLODTriShape" => drop(r.take(12)?),
            "BSSubIndexTriShape" => {
                let n = r.u32()? as usize;
                r.many(n, 9, |r| r.take(9).map(|_| ()))?;
            }
            _ => {}
        }
        Ok(Block::Shape(Box::new(Shape { av, skin, shader, alpha, data: -1, verts, side, tris })))
    }

    fn partitions(&self, r: &mut R) -> Result<Block> {
        let n = r.u32()? as usize;
        let mut verts = Verts::default();
        if self.bs == 100 {
            let (size, vs, desc) = (r.u32()? as usize, r.u32()? as usize, r.u64()?);
            if size > 0 {
                ensure!(vs > 0 && vs == (desc & 15) as usize * 4, t!("размер вершины не совпал с описанием"));
                verts = packed(r.take(size)?, desc, size / vs)?;
            }
        }
        let parts = r.many(n, 10, |r| {
            let (nv, nt, nb, ns, nw) = (r.u16()? as usize, r.u16()? as usize, r.u16()? as usize, r.u16()? as usize, r.u16()? as usize);
            let mut p = Partition { bones: r.many(nb, 2, |r| r.u16())?, ..Default::default() };
            if r.u8()? != 0 {
                p.map = r.many(nv, 2, |r| r.u16())?;
            }
            if r.u8()? != 0 {
                p.weights = r.many(nv, nw * 4, |r| {
                    let mut w = [0.0; 4];
                    for i in 0..nw {
                        let x = r.f()?;
                        if i < 4 {
                            w[i] = x;
                        }
                    }
                    Ok(w)
                })?;
            }
            let len = r.many(ns, 2, |r| r.u16())?;
            if r.u8()? != 0 {
                if ns > 0 {
                    for l in len {
                        strip(&r.many(l as usize, 2, |r| r.u16())?, &mut p.tris);
                    }
                } else {
                    p.tris = r.many(nt, 6, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
                }
            }
            if r.u8()? != 0 {
                p.index = r.many(nv, nw, |r| {
                    let mut x = [0; 4];
                    for i in 0..nw {
                        let b = r.u8()?;
                        if i < 4 {
                            x[i] = b;
                        }
                    }
                    Ok(x)
                })?;
            }
            r.take(2)?;
            if self.bs == 100 {
                r.u64()?;
                p.tris = r.many(nt, 6, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
            }
            Ok(p)
        })?;
        Ok(Block::SkinPartition { verts: Box::new(verts), parts })
    }

    fn lighting(&self, r: &mut R) -> Result<Block> {
        let kind = r.u32()?;
        let o = self.object(r)?;
        let mut l = Lighting { kind, name: o.name, controller: o.controller, flags: [r.u32()?, r.u32()?], uv_offset: r.fs()?, uv_scale: r.fs()?, textures: r.i32()?, emissive: r.fs()?, emissive_mult: r.f()?, clamp: r.u32()?, alpha: r.f()?, refraction: r.f()?, glossiness: r.f()?, specular: r.fs()?, specular_mult: r.f()?, effects: r.fs()?, extra: vec![] };
        let n = match kind {
            1 => 1,
            5 | 6 => 3,
            7 => 2,
            11 => 5,
            14 => 4,
            16 => 7,
            _ => 0,
        };
        l.extra = r.many(n, 4, |r| r.f())?;
        Ok(Block::Lighting(Box::new(l)))
    }

    fn block(&self, kind: &str, r: &mut R) -> Result<Block> {
        Ok(match kind {
            "NiNode" | "BSFadeNode" | "BSLeafAnimNode" | "BSTreeNode" | "BSMultiBoundNode" | "BSValueNode" | "BSOrderedNode" | "NiSwitchNode" | "NiBillboardNode" | "BSBlastNode" | "BSDamageStage" | "BSDebrisNode" | "BSRangeNode" => {
                let mut av = self.av(r)?;
                let children = r.refs()?;
                r.refs()?;
                let (mut only, mut billboard) = (None, None);
                match kind {
                    "BSTreeNode" => {
                        r.refs()?;
                        r.refs()?;
                    }
                    "BSMultiBoundNode" => drop(r.take(8)?),
                    "BSValueNode" => drop(r.take(5)?),
                    "BSOrderedNode" => drop(r.take(17)?),
                    "NiSwitchNode" => {
                        r.u16()?;
                        only = Some(r.u32()? as usize);
                    }
                    "NiBillboardNode" => billboard = Some(r.u16()?),
                    "BSBlastNode" | "BSDebrisNode" | "BSRangeNode" => drop(r.take(3)?),
                    // Стадии разрушения от первой до последней: нулевая — целый предмет. Флаг «скрыт» здесь ничего не
                    // значит: у баррикад игры он стоит на всех стадиях, а нужную игра выбирает по числу.
                    "BSDamageStage" => av.flags = if r.take(3)?[0] == 0 { av.flags & !1 } else { av.flags | 1 },
                    _ => {}
                }
                Block::Node { av, children, billboard, only }
            }
            "NiTriShape" | "NiTriStrips" | "BSLODTriShape" | "BSSegmentedTriShape" => self.old_shape(r, kind)?,
            "BSTriShape" | "BSDynamicTriShape" | "BSMeshLODTriShape" | "BSSubIndexTriShape" => self.shape(r, kind)?,
            "NiTriShapeData" => self.geometry(r, false)?,
            "NiTriStripsData" => self.geometry(r, true)?,
            "NiSkinInstance" | "BSDismemberSkinInstance" => {
                let (data, partition, root, bones) = (r.i32()?, r.i32()?, r.i32()?, r.refs()?);
                let mut parts = vec![];
                if kind == "BSDismemberSkinInstance" {
                    let n = r.u32()? as usize;
                    // Сначала флаги, затем номер части.
                    parts = r.many(n, 4, |r| Ok((r.u32()? >> 16) as u16))?;
                }
                Block::SkinInstance { data, partition, root, bones, parts }
            }
            "NiSkinData" => {
                let tr = r.bone_tr()?;
                let n = r.u32()? as usize;
                let weights = r.u8()? != 0;
                let bones = r.many(n, 70, |r| {
                    let tr = r.bone_tr()?;
                    r.take(16)?;
                    let n = r.u16()? as usize;
                    Ok(Bone { tr, weights: if weights { r.many(n, 6, |r| Ok((r.u16()?, r.f()?)))? } else { vec![] } })
                })?;
                Block::SkinData { tr, bones }
            }
            "NiSkinPartition" => self.partitions(r)?,
            "BSLightingShaderProperty" => self.lighting(r)?,
            "BSEffectShaderProperty" => {
                let o = self.object(r)?;
                let mut e = Effect { name: o.name, controller: o.controller, flags: [r.u32()?, r.u32()?], uv_offset: r.fs()?, uv_scale: r.fs()?, source: r.text()?, ..Default::default() };
                let b = r.a::<4>()?;
                (e.clamp, e.lighting, e.env_min_lod) = (b[0], b[1], b[2]);
                (e.falloff, e.color, e.color_mult, e.soft_depth, e.greyscale) = (r.fs()?, r.fs()?, r.f()?, r.f()?, r.text()?);
                Block::Effect(Box::new(e))
            }
            "BSWaterShaderProperty" => {
                self.object(r)?;
                r.take(24)?;
                Block::Water(r.u32()?)
            }
            "BSSkyShaderProperty" => {
                self.object(r)?;
                r.take(24)?;
                Block::Sky { texture: r.text()?, kind: r.u32()? }
            }
            "BSShaderTextureSet" => {
                let n = r.u32()? as usize;
                Block::Textures(r.many(n, 4, |r| r.text())?)
            }
            "NiStringExtraData" => Block::Text { name: self.name(r)?, value: self.name(r)? },
            "NiAlphaProperty" => Block::Alpha { o: self.object(r)?, flags: r.u16()?, threshold: r.u8()? },
            _ => return Ok(match self.havok(kind, r)? {
                Some(b) => b,
                None => self.moving(kind, r)?.unwrap_or(Block::Other),
            }),
        })
    }
}

impl Nif {
    pub fn read(b: &[u8]) -> Result<Nif> {
        let end = b.iter().take(128).position(|x| *x == b'\n').context(t!("это не NIF"))?;
        ensure!(b.starts_with(b"Gamebryo File Format") || b.starts_with(b"NetImmerse File Format"), t!("это не NIF"));
        let mut r = R { b, o: end + 1 };
        let ver = r.u32()?;
        ensure!(ver == 0x1402_0007, tf!("версия NIF {}.{}.{}.{} не от Skyrim", ver >> 24, ver >> 16 & 255, ver >> 8 & 255, ver & 255));
        ensure!(r.u8()? == 1, t!("порядок байтов не поддерживается"));
        let user = r.u32()?;
        let n = r.u32()? as usize;
        let bs = r.u32()?;
        if user != 12 || !(80..=100).contains(&bs) {
            bail!(tf!("модель не от Skyrim (версия {user}/{bs})"));
        }
        for _ in 0..3 {
            let l = r.u8()? as usize;
            r.take(l)?;
        }
        let nt = r.u16()? as usize;
        let types = r.many(nt, 4, |r| r.text())?;
        let index = r.many(n, 2, |r| r.u16())?;
        let sizes = r.many(n, 4, |r| r.u32())?;
        let ns = r.u32()? as usize;
        r.u32()?;
        let strings = r.many(ns, 4, |r| r.text())?;
        let ng = r.u32()? as usize;
        r.many(ng, 4, |r| r.u32())?;
        let cx = Cx { bs, strings: &strings };
        let mut nif = Nif { bs, blocks: Vec::with_capacity(n), kinds: Vec::with_capacity(n), roots: vec![], names: vec![], unread: vec![], broken: vec![] };
        for (i, (k, size)) in index.iter().zip(&sizes).enumerate() {
            let kind = types.get((k & 0x7FFF) as usize).context(t!("нет такого вида блока"))?;
            let mut x = R { b: r.take(*size as usize).with_context(|| tf!("блок {i} {kind}"))?, o: 0 };
            let b = match cx.block(kind, &mut x) {
                Ok(b) => b,
                Err(e) => {
                    nif.broken.push((i, format!("{kind}: {e:#}")));
                    Block::Broken
                }
            };
            if !matches!(b, Block::Other | Block::Broken) && x.o != x.b.len() {
                nif.unread.push((i, x.b.len() - x.o));
            }
            nif.kinds.push(kind.clone());
            nif.blocks.push(b);
        }
        nif.roots = r.refs()?;
        nif.names = strings;
        Ok(nif)
    }
    pub fn get(&self, r: Ref) -> Option<&Block> {
        self.blocks.get(usize::try_from(r).ok()?)
    }
}
