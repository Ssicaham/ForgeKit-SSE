//! Скелеты и анимации Havok (`.hkx`, упакованный вид 2010.2) для Skyrim LE и SE.
//!
//! Раскладка классов сверена с открытой библиотекой serde-hkx, распаковка кривых — с размерами блоков в файлах.
use crate::nif::Transform;
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;

/// Место, поворот (x, y, z, w) и масштаб относительно родителя.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub t: [f32; 3],
    pub q: [f32; 4],
    pub s: [f32; 3],
}
impl Default for Pose {
    fn default() -> Self {
        Pose { t: [0.0; 3], q: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }
    }
}
impl From<Pose> for Transform {
    fn from(p: Pose) -> Transform {
        let [x, y, z, w] = p.q;
        let r = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ];
        // У костей игры масштаб один на все оси.
        Transform { t: p.t, r, s: p.s[0] }
    }
}

/// Сначала `b`, затем `a`: повороты перемножаются, места складываются.
pub fn add(a: &Pose, b: &Pose) -> Pose {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a.q, b.q);
    let q = [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz];
    Pose { t: std::array::from_fn(|i| a.t[i] + b.t[i]), q, s: std::array::from_fn(|i| a.s[i] * b.s[i]) }
}

#[derive(Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub rest: Pose,
}
#[derive(Debug)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
}

/// Кривая: точки и узлы в кадрах блока. Одна точка — постоянное значение.
#[derive(Debug, Default)]
struct Curve {
    degree: usize,
    knots: Vec<u8>,
    points: Vec<[f32; 4]>,
}
#[derive(Debug)]
struct Track {
    t: Curve,
    q: Curve,
    s: Curve,
}
#[derive(Debug)]
enum Data {
    /// Блоки по `step` кадров.
    Spline { step: usize, blocks: Vec<Vec<Track>> },
    /// Готовые позы кадр за кадром.
    Plain(Vec<Vec<Pose>>),
}
#[derive(Debug)]
pub struct Clip {
    pub duration: f32,
    pub frames: usize,
    /// Кость скелета для каждой дорожки.
    pub bones: Vec<usize>,
    /// Добавка к другой позе, а не самостоятельное движение.
    pub additive: bool,
    data: Data,
}

#[derive(Default, Debug)]
pub struct Hkx {
    pub skeletons: Vec<Skeleton>,
    pub clips: Vec<Clip>,
}

struct File<'a> {
    /// Раздел с данными.
    b: &'a [u8],
    /// Откуда → куда: все указатели файла.
    ptr: HashMap<usize, usize>,
    /// Размер указателя.
    p: usize,
}

fn take(b: &[u8], at: usize, n: usize) -> Result<&[u8]> {
    at.checked_add(n).and_then(|e| b.get(at..e)).context(t!("данные обрываются"))
}
fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(take(b, at, 4)?.try_into().unwrap()))
}
fn f32_at(b: &[u8], at: usize) -> Result<f32> {
    Ok(f32::from_bits(u32_at(b, at)?))
}
fn text(b: &[u8], at: usize) -> String {
    let t = b.get(at..).unwrap_or_default();
    String::from_utf8_lossy(&t[..t.iter().position(|x| *x == 0).unwrap_or(t.len())]).into_owned()
}

impl File<'_> {
    /// Смещение поля: разное для 32 и 64 бит.
    fn o(&self, x86: usize, x64: usize) -> usize {
        if self.p == 4 { x86 } else { x64 }
    }
    fn int(&self, at: usize) -> Result<usize> {
        let v = u32_at(self.b, at)? as i32;
        usize::try_from(v).context(t!("отрицательное число там, где должно быть количество"))
    }
    fn text(&self, at: usize) -> String {
        self.ptr.get(&at).map_or(String::new(), |p| text(self.b, *p))
    }
    /// Массив: где лежит и сколько в нём записей по `size` байт.
    fn array(&self, at: usize, size: usize) -> Result<(usize, usize)> {
        let n = self.int(at + self.p)?;
        if n == 0 {
            return Ok((0, 0));
        }
        let p = *self.ptr.get(&at).context(t!("массив без данных"))?;
        take(self.b, p, n.checked_mul(size).context(t!("слишком большой массив"))?)?;
        Ok((p, n))
    }
    fn i16s(&self, at: usize) -> Result<Vec<i16>> {
        let (p, n) = self.array(at, 2)?;
        Ok(self.b[p..p + n * 2].chunks(2).map(|x| i16::from_le_bytes([x[0], x[1]])).collect())
    }
    fn u32s(&self, at: usize) -> Result<Vec<usize>> {
        let (p, n) = self.array(at, 4)?;
        (0..n).map(|i| Ok(u32_at(self.b, p + i * 4)? as usize)).collect()
    }
    /// `hkQsTransform`: три четвёрки чисел.
    fn poses(&self, at: usize) -> Result<Vec<Pose>> {
        let (p, n) = self.array(at, 48)?;
        (0..n).map(|i| {
            let f = |k: usize| f32_at(self.b, p + i * 48 + k * 4);
            Ok(Pose { t: [f(0)?, f(1)?, f(2)?], q: [f(4)?, f(5)?, f(6)?, f(7)?], s: [f(8)?, f(9)?, f(10)?] })
        }).collect()
    }

    fn skeleton(&self, at: usize) -> Result<Skeleton> {
        let parents = self.i16s(at + self.o(12, 24))?;
        let size = self.p * 2;
        let (p, n) = self.array(at + self.o(24, 40), size)?;
        let rest = self.poses(at + self.o(36, 56))?;
        let bones = (0..n).map(|i| Bone { name: self.text(p + i * size), parent: parents.get(i).and_then(|x| usize::try_from(*x).ok()).filter(|x| *x < i), rest: rest.get(i).copied().unwrap_or_default() }).collect();
        Ok(Skeleton { name: self.text(at + self.o(8, 16)), bones })
    }

    fn clip(&self, at: usize, kind: &str) -> Result<Clip> {
        let duration = f32_at(self.b, at + self.o(12, 20))?;
        let tracks = self.int(at + self.o(16, 24))?;
        let floats = self.int(at + self.o(20, 28))?;
        ensure!(tracks < 4096 && floats < 4096, t!("слишком много дорожек"));
        let own = self.o(40, 56);
        let (frames, data) = match kind {
            "hkaSplineCompressedAnimation" => {
                let i = |k: usize| self.int(at + own + k * 4);
                let (frames, count, most, masks) = (i(0)?, i(1)?, i(2)?, i(3)?);
                ensure!(most > 1 && count > 0 && frames > 0, t!("нет кадров"));
                let offsets = self.u32s(at + self.o(68, 88))?;
                let float_at = self.u32s(at + self.o(80, 104))?;
                let (p, n) = self.array(at + self.o(116, 152), 1)?;
                ensure!(offsets.len() == count, t!("число блоков не совпало"));
                let blocks = (0..count).map(|k| {
                    let end = offsets.get(k + 1).copied().unwrap_or(n);
                    ensure!(offsets[k] <= end && end <= n, t!("блок за пределами данных"));
                    // Дробные дорожки лежат после поз; их начало записано отдельно.
                    let stop = if floats > 0 { float_at.get(k).map_or(end, |f| offsets[k] + f) } else { end };
                    block(&self.b[p + offsets[k]..p + end], tracks, masks, stop - offsets[k]).with_context(|| tf!("блок {k}"))
                }).collect::<Result<_>>()?;
                (frames, Data::Spline { step: most - 1, blocks })
            }
            "hkaInterleavedUncompressedAnimation" => {
                let all = self.poses(at + own)?;
                ensure!(tracks > 0 && !all.is_empty() && all.len() % tracks == 0, t!("кадры не делятся на дорожки"));
                (all.len() / tracks, Data::Plain(all.chunks(tracks).map(|c| c.to_vec()).collect()))
            }
            _ => bail!(tf!("сжатие {kind} не поддерживается")),
        };
        Ok(Clip { duration, frames, bones: (0..tracks).collect(), additive: false, data })
    }
}

/// Чтение дорожек блока.
struct R<'a> {
    b: &'a [u8],
    o: usize,
}
impl R<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let o = self.o;
        self.o += n;
        take(self.b, o, n)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn f(&mut self) -> Result<f32> {
        let o = self.o;
        self.o += 4;
        f32_at(self.b, o)
    }
    fn align(&mut self, n: usize) {
        self.o = self.o.next_multiple_of(n);
    }
    /// Число точек, степень и узлы кривой.
    fn head(&mut self) -> Result<(usize, Curve)> {
        let n = self.u16()? as usize;
        let degree = self.u8()? as usize;
        ensure!((1..=3).contains(&degree) && n >= degree, tf!("степень кривой {degree} при {n} отрезках"));
        let knots = self.bytes(n + degree + 2)?.to_vec();
        ensure!(knots.is_sorted(), t!("узлы кривой не по порядку"));
        Ok((n + 1, Curve { degree, knots, points: vec![] }))
    }
    /// Место или масштаб. `mask`: младшие биты — постоянные оси, старшие — кривые; остальные оси равны `rest`.
    fn vector(&mut self, mask: u8, wide: bool, rest: f32) -> Result<Curve> {
        let mut base = [rest; 4];
        if mask >> 4 & 7 == 0 {
            for (i, b) in base.iter_mut().enumerate().take(3) {
                if mask >> i & 1 != 0 {
                    *b = self.f()?;
                }
            }
            self.align(4);
            return Ok(Curve { points: vec![base], ..Default::default() });
        }
        let (n, mut c) = self.head()?;
        self.align(4);
        let mut range = [None; 3];
        for i in 0..3 {
            if mask >> (4 + i) & 1 != 0 {
                range[i] = Some((self.f()?, self.f()?));
            } else if mask >> i & 1 != 0 {
                base[i] = self.f()?;
            }
        }
        for _ in 0..n {
            let mut p = base;
            for i in 0..3 {
                if let Some((lo, hi)) = range[i] {
                    let k = if wide { self.u16()? as f32 / 65535.0 } else { self.u8()? as f32 / 255.0 };
                    p[i] = lo + (hi - lo) * k;
                }
            }
            c.points.push(p);
        }
        self.align(4);
        Ok(c)
    }
    fn turn(&mut self, mask: u8, kind: u8) -> Result<Curve> {
        let one = [0.0, 0.0, 0.0, 1.0];
        let align = match kind {
            1 => 1,
            2 => 2,
            5 => 4,
            _ => 1,
        };
        let c = if mask & 0xF0 != 0 {
            let (n, mut c) = self.head()?;
            self.align(align);
            c.points = (0..n).map(|_| self.quat(kind)).collect::<Result<_>>()?;
            c
        } else if mask & 0x0F != 0 {
            Curve { points: vec![self.quat(kind)?], ..Default::default() }
        } else {
            Curve { points: vec![one], ..Default::default() }
        };
        self.align(4);
        Ok(c)
    }
    /// Поворот: три меньших числа из четырёх, номер пропущенного и его знак.
    fn quat(&mut self, kind: u8) -> Result<[f32; 4]> {
        let (v, skip, minus) = match kind {
            1 => {
                let b = self.bytes(5)?;
                let x = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], 0, 0, 0]);
                let part = |s: u32| ((x >> s & 0xFFF) as f32 - 2047.0) * (std::f32::consts::FRAC_1_SQRT_2 / 2047.0);
                ([part(0), part(12), part(24)], (x >> 36 & 3) as usize, x >> 38 & 1 != 0)
            }
            2 => {
                let w = [self.u16()?, self.u16()?, self.u16()?];
                let part = |x: u16| ((x & 0x7FFF) as f32 - 16383.0) * (std::f32::consts::FRAC_1_SQRT_2 / 16383.0);
                (w.map(part), (w[0] >> 15 | (w[1] >> 15) << 1) as usize, w[2] >> 15 != 0)
            }
            5 => return Ok([self.f()?, self.f()?, self.f()?, self.f()?]),
            _ => bail!(tf!("сжатие поворота {kind} не поддерживается")),
        };
        let last = (1.0 - v.iter().map(|x| x * x).sum::<f32>()).max(0.0).sqrt();
        let mut q = [0.0; 4];
        let mut left = v.into_iter();
        for (i, x) in q.iter_mut().enumerate() {
            *x = if i == skip { if minus { -last } else { last } } else { left.next().unwrap() };
        }
        Ok(q)
    }
}

/// Дорожки одного блока. Прочитано должно быть ровно до `stop`, не считая выравнивания.
fn block(b: &[u8], tracks: usize, masks: usize, stop: usize) -> Result<Vec<Track>> {
    ensure!(masks >= tracks * 4 && masks <= b.len(), t!("размер масок не совпал"));
    let mut r = R { b, o: masks };
    let v = b[..tracks * 4].chunks(4).map(|m| {
        let kind = m[0];
        let t = r.vector(m[1], kind & 3 != 0, 0.0)?;
        let q = r.turn(m[2], kind >> 2 & 15)?;
        let s = r.vector(m[3], kind >> 6 != 0, 1.0)?;
        Ok(Track { t, q, s })
    }).collect::<Result<Vec<_>>>()?;
    ensure!(r.o <= stop && stop - r.o < 16, tf!("прочитано {} байт из {stop}", r.o));
    Ok(v)
}

impl Curve {
    fn at(&self, time: f32) -> [f32; 4] {
        let (p, n) = (self.degree, self.points.len());
        if n < 2 || self.knots.len() < n + p + 1 {
            return self.points.first().copied().unwrap_or_default();
        }
        let k = |i: usize| self.knots[i] as f32;
        let time = time.clamp(k(p), k(n));
        // Отрезок, в который попадает время.
        let span = (p..n).rev().find(|i| k(*i) <= time).unwrap_or(p);
        let mut d: Vec<[f32; 4]> = self.points[span - p..=span].to_vec();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let (a, b) = (k(i), k(i + p + 1 - r));
                let w = if b > a { (time - a) / (b - a) } else { 0.0 };
                d[j] = std::array::from_fn(|c| d[j - 1][c] + (d[j][c] - d[j - 1][c]) * w);
            }
        }
        d[p]
    }
}

impl Clip {
    /// Позы дорожек в этот момент; за концом остаётся последний кадр.
    pub fn at(&self, time: f32) -> Vec<Pose> {
        let last = (self.frames - 1) as f32;
        let frame = if self.duration > 0.0 { (time / self.duration * last).clamp(0.0, last) } else { 0.0 };
        match &self.data {
            Data::Plain(f) => f[frame.round() as usize].clone(),
            Data::Spline { step, blocks } => {
                let k = (frame as usize / step).min(blocks.len() - 1);
                let at = frame - (k * step) as f32;
                blocks[k].iter().map(|x| {
                    let (t, q, s) = (x.t.at(at), x.q.at(at), x.s.at(at));
                    let l = q.iter().map(|x| x * x).sum::<f32>().sqrt();
                    Pose { t: [t[0], t[1], t[2]], q: if l > 1e-6 { q.map(|x| x / l) } else { Pose::default().q }, s: [s[0], s[1], s[2]] }
                }).collect()
            }
        }
    }
}

impl Hkx {
    pub fn read(b: &[u8]) -> Result<Hkx> {
        ensure!(b.starts_with(&[0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10]), t!("это не упакованный HKX"));
        let p = take(b, 16, 2)?;
        let (p, little) = (p[0] as usize, p[1] == 1);
        ensure!((p == 4 || p == 8) && little, t!("порядок байтов или размер указателя не поддерживается"));
        let n = u32_at(b, 20)? as usize;
        ensure!(n < 16, t!("слишком много разделов"));
        // Имя раздела, где начинается, затем границы таблиц указателей.
        let mut parts = vec![];
        for i in 0..n {
            let h = 64 + i * 48;
            let f: Vec<usize> = (0..7).map(|k| Ok(u32_at(b, h + 20 + k * 4)? as usize)).collect::<Result<_>>()?;
            let body = take(b, f[0], f[6])?;
            parts.push((text(b, h), body, [f[1], f[2], f[3], f[4]]));
        }
        let find = |n: &str| parts.iter().find(|x| x.0 == n).with_context(|| tf!("нет раздела {n}"));
        let (names, data) = (find("__classnames__")?, find("__data__")?);
        let [local, global, class, end] = data.2;
        ensure!(local <= global && global <= class && class <= end && end <= data.1.len(), t!("таблицы указателей перепутаны"));
        let rows = |from: usize, to: usize, w: usize| data.1[from..to].chunks_exact(w * 4).map(|c| c.chunks(4).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize).collect::<Vec<_>>()).filter(|r| r[0] != u32::MAX as usize).collect::<Vec<_>>();
        let mut ptr: HashMap<usize, usize> = rows(local, global, 2).iter().map(|r| (r[0], r[1])).collect();
        ptr.extend(rows(global, class, 3).iter().map(|r| (r[0], r[2])));
        let f = File { b: &data.1[..local], ptr, p };
        let mut out = Hkx::default();
        let mut clips: HashMap<usize, usize> = HashMap::new();
        let all: Vec<(usize, String)> = rows(class, end, 3).iter().map(|r| (r[0], text(names.1, r[2]))).collect();
        for (at, kind) in &all {
            match kind.as_str() {
                "hkaSkeleton" => out.skeletons.push(f.skeleton(*at).context(t!("скелет"))?),
                k if k.starts_with("hka") && k.ends_with("Animation") => {
                    clips.insert(*at, out.clips.len());
                    out.clips.push(f.clip(*at, k)?);
                }
                _ => {}
            }
        }
        for (at, _) in all.iter().filter(|x| x.1 == "hkaAnimationBinding") {
            let Some(c) = f.ptr.get(&(at + f.o(12, 24))).and_then(|a| clips.get(a)) else { continue };
            let c = &mut out.clips[*c];
            let map = f.i16s(at + f.o(16, 32))?;
            // Пустая таблица означает «по порядку».
            if map.len() == c.bones.len() {
                c.bones = map.iter().map(|x| usize::try_from(*x).unwrap_or(usize::MAX)).collect();
            }
            c.additive = f.b.get(at + f.o(40, 64)).is_some_and(|x| *x != 0);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Небольшой упакованный файл: данные, указатели внутри них и объекты с именами классов.
    #[derive(Default)]
    struct Pack {
        b: Vec<u8>,
        local: Vec<(u32, u32)>,
        class: Vec<(u32, &'static str)>,
    }
    impl Pack {
        fn object(&mut self, size: usize, class: &'static str) -> usize {
            self.b.resize(self.b.len().next_multiple_of(16), 0);
            let at = self.b.len();
            self.b.resize(at + size, 0);
            self.class.push((at as u32, class));
            at
        }
        fn put(&mut self, at: usize, d: &[u8]) {
            self.b[at..at + d.len()].copy_from_slice(d);
        }
        fn link(&mut self, at: usize, d: &[u8]) {
            self.b.resize(self.b.len().next_multiple_of(16), 0);
            self.local.push((at as u32, self.b.len() as u32));
            self.b.extend(d);
        }
        fn array(&mut self, at: usize, n: usize, d: &[u8]) {
            self.put(at + 8, &(n as u32).to_le_bytes());
            self.link(at, d);
        }
        fn file(mut self) -> Vec<u8> {
            let mut names = vec![];
            let class: Vec<(u32, u32)> = self.class.iter().map(|(at, n)| {
                names.extend([1, 2, 3, 4, 9]);
                let o = names.len() as u32;
                names.extend(n.as_bytes());
                names.push(0);
                (*at, o)
            }).collect();
            let u = |v: &mut Vec<u8>, x: &[u32]| x.iter().for_each(|x| v.extend(x.to_le_bytes()));
            self.b.resize(self.b.len().next_multiple_of(16), 0);
            let local = self.b.len() as u32;
            self.local.iter().for_each(|x| u(&mut self.b, &[x.0, x.1]));
            let global = self.b.len() as u32;
            class.iter().for_each(|x| u(&mut self.b, &[x.0, 0, x.1]));
            let end = self.b.len() as u32;
            let mut f = vec![0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10, 0, 0, 0, 0, 8, 0, 0, 0, 8, 1, 0, 1];
            u(&mut f, &[2, 1, 0, 0, 0]);
            f.resize(64, 0);
            let start = 64 + 96u32;
            for (n, at, t) in [("__classnames__", start, [names.len() as u32; 6]), ("__data__", start + names.len() as u32, [local, global, global, end, end, end])] {
                let mut h = n.as_bytes().to_vec();
                h.resize(20, 0);
                u(&mut h, &[at]);
                u(&mut h, &t);
                f.extend(h);
            }
            f.extend(names);
            f.extend(self.b);
            f
        }
    }
    fn fs(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    /// Поворот на 180° вокруг X, записанный тремя числами: пропущено наибольшее, оно первое.
    fn half_turn() -> Vec<u8> {
        [0x3FFFu16, 0x3FFF, 0x3FFF].iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn sample() -> Vec<u8> {
        let mut p = Pack::default();
        let sk = p.object(120, "hkaSkeleton");
        p.link(sk + 16, b"Bear\0");
        p.array(sk + 24, 2, &[0xFF, 0xFF, 0, 0]);
        let names = p.b.len().next_multiple_of(16);
        p.array(sk + 40, 2, &[0; 32]);
        p.link(names, b"Root\0");
        p.link(names + 16, b"Paw\0");
        p.array(sk + 56, 2, &fs(&[[0.0, 0.0, 9.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0], [2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0]].concat()));

        // Первая дорожка: X идёт по прямой от 10 до 20, Y постоянен. Вторая: постоянный поворот.
        let mut d = vec![0b0000_1000 | 1, 0b0001_0010, 0, 0, 0b0000_1000, 0, 0b0000_1111, 0];
        d.extend([1, 0, 1, 0, 0, 10, 10, 0]);
        d.extend(fs(&[10.0, 20.0, 5.0]));
        d.extend([0, 0, 0xFF, 0xFF]);
        d.extend(half_turn());
        d.resize(d.len().next_multiple_of(4), 0);
        let one = d.len();
        // Второй блок: оба неподвижны.
        d.extend([0, 0b0000_0001, 0, 0, 0, 0, 0, 0]);
        d.extend(fs(&[7.0]));
        let a = p.object(176, "hkaSplineCompressedAnimation");
        p.put(a + 16, &3u32.to_le_bytes());
        p.put(a + 20, &fs(&[2.0]));
        p.put(a + 24, &2u32.to_le_bytes());
        for (i, x) in [16u32, 2, 11, 8].iter().enumerate() {
            p.put(a + 56 + i * 4, &x.to_le_bytes());
        }
        p.array(a + 88, 2, &[0u32.to_le_bytes(), (one as u32).to_le_bytes()].concat());
        p.array(a + 152, d.len(), &d);
        let b = p.object(72, "hkaAnimationBinding");
        p.local.push((b as u32 + 24, a as u32));
        p.array(b + 32, 2, &[1, 0, 0, 0]);
        p.file()
    }

    #[test]
    fn skeleton_and_motion_are_read() {
        let h = Hkx::read(&sample()).unwrap();
        let s = &h.skeletons[0];
        assert_eq!((s.name.as_str(), s.bones.iter().map(|b| (b.name.as_str(), b.parent)).collect::<Vec<_>>()), ("Bear", vec![("Root", None), ("Paw", Some(0))]));
        assert_eq!((s.bones[0].rest.t, s.bones[1].rest.t), ([0.0, 0.0, 9.0], [2.0, 0.0, 0.0]));
        let c = &h.clips[0];
        assert_eq!((c.frames, c.duration, c.bones.as_slice(), c.additive), (16, 2.0, &[1, 0][..], false));
        // Пятый кадр из пятнадцати: треть времени, середина прямой.
        let p = c.at(2.0 / 3.0);
        assert!((p[0].t[0] - 15.0).abs() < 1e-3 && p[0].t[1..] == [5.0, 0.0], "{:?}", p[0]);
        assert!(p[1].q.iter().zip([1.0, 0.0, 0.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-3), "{:?}", p[1]);
        assert_eq!((c.at(0.0)[0].t[0], c.at(9.0)[0].t, c.at(9.0)[1]), (10.0, [7.0, 0.0, 0.0], Pose::default()));
        // Поворот на 180° вокруг X переворачивает Y и Z.
        let t: Transform = p[1].into();
        let v = t.rot([1.0, 2.0, 3.0]);
        assert!((v[0] - 1.0).abs() < 1e-3 && (v[1] + 2.0).abs() < 1e-3 && (v[2] + 3.0).abs() < 1e-3, "{v:?}");
        assert_eq!(add(&Pose { t: [1.0; 3], ..p[1] }, &p[1]).q.map(|x| (x * 100.0).round().abs()), [0.0, 0.0, 0.0, 100.0], "два полуоборота — полный");
    }

    #[test]
    fn curves_bend_smoothly() {
        // Вторая степень, четыре точки: на краях кривая проходит через них, внутри — посчитано вручную.
        let c = Curve { degree: 2, knots: vec![0, 0, 0, 2, 4, 4, 4], points: [0.0, 4.0, 8.0, 0.0].map(|x| [x, 0.0, 0.0, 0.0]).into() };
        assert_eq!([0.0, 1.0, 2.0, 4.0, 9.0].map(|t| c.at(t)[0]), [0.0, 3.5, 6.0, 0.0, 0.0]);
    }

    #[test]
    fn damaged_files_are_refused_without_panic() {
        let good = sample();
        for n in 0..good.len() {
            let _ = Hkx::read(&good[..n]);
            for x in [0, 0x7F, 0xFF] {
                let mut b = good.clone();
                b[n] = x;
                if let Ok(h) = Hkx::read(&b) {
                    h.clips.iter().filter(|c| c.frames < 1000).for_each(|c| drop((c.at(0.0), c.at(1.0), c.at(f32::NAN))));
                }
            }
        }
        assert!(Hkx::read(b"<?xml").is_err());
    }
}
