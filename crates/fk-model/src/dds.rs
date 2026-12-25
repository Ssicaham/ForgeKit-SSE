//! Чтение DDS. Сжатые текстуры отдаются как есть: их понимает сама видеокарта.
use anyhow::{bail, ensure, Context, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc4s,
    Bc5,
    Bc5s,
    Bc6u,
    Bc6s,
    Bc7,
    Rgba8,
}
impl Format {
    /// Байт на блок 4×4 (у несжатых — на точку).
    pub fn unit(self) -> usize {
        match self {
            Format::Bc1 | Format::Bc4 | Format::Bc4s => 8,
            Format::Rgba8 => 4,
            _ => 16,
        }
    }
    /// Байт в строке и число строк.
    pub fn rows(self, w: usize, h: usize) -> (usize, usize) {
        if self == Format::Rgba8 { (w * 4, h) } else { (w.div_ceil(4) * self.unit(), h.div_ceil(4)) }
    }
}

#[derive(Debug)]
pub struct Texture {
    pub format: Format,
    pub width: usize,
    pub height: usize,
    pub mips: usize,
    /// 6 у куба.
    pub faces: usize,
    /// Грани подряд, внутри каждой — уровни от большого к малому.
    pub data: Vec<u8>,
}

/// Записать квадратную картинку: DXT5, если нужна прозрачность или точность, иначе DXT1. Уровни усредняются вчетверо.
pub fn write(top: Vec<[u8; 4]>, side: usize, levels: usize, fine: bool) -> Vec<u8> {
    let (f, name) = if fine { (texpresso::Format::Bc3, b"DXT5") } else { (texpresso::Format::Bc1, b"DXT1") };
    let mut o = b"DDS ".to_vec();
    let mut u = |v: u32| o.extend(v.to_le_bytes());
    // Размер заголовка, какие поля заданы, стороны, байт в первом уровне, глубина, уровней.
    for v in [124, 0xA_1007, side as u32, side as u32, f.compressed_size(side, side) as u32, 1, levels as u32] { u(v) }
    (0..11).for_each(|_| u(0));
    for v in [32, 4, u32::from_le_bytes(*name), 0, 0, 0, 0, 0] { u(v) }
    for v in [0x40_1008, 0, 0, 0, 0] { u(v) }
    let (mut side, mut p) = (side, top);
    for _ in 0..levels {
        let mut b = vec![0; f.compressed_size(side, side)];
        f.compress(p.as_flattened(), side, side, texpresso::Params { algorithm: texpresso::Algorithm::ClusterFit, ..Default::default() }, &mut b);
        o.extend(b);
        let half = (side / 2).max(1);
        let at = |x: usize, y: usize, a: usize| p[y.min(side - 1) * side + x.min(side - 1)][a] as u32;
        p = (0..half * half).map(|i| {
            let (x, y) = (i % half * 2, i / half * 2);
            std::array::from_fn(|a| ((at(x, y, a) + at(x + 1, y, a) + at(x, y + 1, a) + at(x + 1, y + 1, a) + 2) / 4) as u8)
        }).collect();
        side = half;
    }
    o
}

/// Сторона, больше которой текстуру не примет Direct3D 11.
const MAX: usize = 16384;

impl Texture {
    pub fn read(b: &[u8]) -> Result<Texture> {
        let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).context(t!("обрезанный DDS"));
        ensure!(b.starts_with(b"DDS "), t!("это не DDS"));
        let (height, width) = (u(12)? as usize, u(16)? as usize);
        ensure!((1..=MAX).contains(&width) && (1..=MAX).contains(&height), tf!("размер {width}×{height}"));
        let full = (usize::BITS - width.max(height).leading_zeros()) as usize;
        let mips = (u(28)? as usize).clamp(1, full);
        let faces = if u(112)? & 0x200 != 0 { 6 } else { 1 };
        ensure!(u(112)? & 0x20_0000 == 0, t!("объёмные текстуры не поддерживаются"));
        let (pf, cc, bits) = (u(80)?, u(84)?, u(88)? as usize);
        let mut at = 128;
        let mut masks = [u(92)?, u(96)?, u(100)?, if pf & 1 != 0 || pf & 2 != 0 { u(104)? } else { 0 }];
        let format = if pf & 4 != 0 {
            match &cc.to_le_bytes() {
                b"DXT1" => Format::Bc1,
                b"DXT2" | b"DXT3" => Format::Bc2,
                b"DXT4" | b"DXT5" => Format::Bc3,
                b"ATI1" | b"BC4U" => Format::Bc4,
                b"BC4S" => Format::Bc4s,
                b"ATI2" | b"BC5U" => Format::Bc5,
                b"BC5S" => Format::Bc5s,
                b"DX10" => {
                    at = 148;
                    match u(128)? {
                        70..=72 => Format::Bc1,
                        73..=75 => Format::Bc2,
                        76..=78 => Format::Bc3,
                        79 | 80 => Format::Bc4,
                        81 => Format::Bc4s,
                        82 | 83 => Format::Bc5,
                        84 => Format::Bc5s,
                        95 => Format::Bc6u,
                        96 => Format::Bc6s,
                        97..=99 => Format::Bc7,
                        27..=29 => {
                            masks = [0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000];
                            Format::Rgba8
                        }
                        87 | 90 | 91 => {
                            masks = [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000];
                            Format::Rgba8
                        }
                        f => bail!(tf!("формат DXGI {f} не поддерживается")),
                    }
                }
                x => bail!(tf!("формат {:?} не поддерживается", String::from_utf8_lossy(x))),
            }
        } else {
            Format::Rgba8
        };
        let bits = if at == 148 { 32 } else { bits };
        ensure!(format != Format::Rgba8 || matches!(bits, 8 | 16 | 24 | 32), tf!("точек по {bits} бит не бывает"));
        // Серая текстура: одна маска на все три цвета.
        if pf & 0x2_0000 != 0 {
            masks[1] = masks[0];
            masks[2] = masks[0];
        }
        let size = |m: usize| ((width >> m).max(1), (height >> m).max(1));
        let src = b.get(at..).context(t!("обрезанный DDS"))?;
        // Файл может обещать больше уровней, чем в нём есть: берём полные.
        let mut o = 0;
        let mut data = vec![];
        let mut have = mips;
        for f in 0..faces {
            for m in 0..mips {
                let (w, h) = size(m);
                let n = if format == Format::Rgba8 { w * h * bits / 8 } else { let (r, k) = format.rows(w, h); r * k };
                let Some(x) = src.get(o..o + n) else {
                    ensure!(f == 0 && m > 0 && faces == 1, t!("в файле нет данных картинки"));
                    have = m;
                    break;
                };
                o += n;
                if format == Format::Rgba8 && !(bits == 32 && masks == [0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000]) {
                    data.extend(x.chunks_exact(bits / 8).flat_map(|p| {
                        let mut v = [0; 4];
                        v[..p.len()].copy_from_slice(p);
                        let v = u32::from_le_bytes(v);
                        masks.iter().enumerate().map(move |(i, m)| match m {
                            0 => if i == 3 { 255 } else { 0 },
                            m => ((v & m) >> m.trailing_zeros()) * 255 / (m >> m.trailing_zeros()),
                        }).map(|x| x as u8).collect::<Vec<_>>()
                    }));
                } else {
                    data.extend_from_slice(x);
                }
            }
        }
        Ok(Texture { format, width, height, mips: have, faces, data })
    }

    /// Средний цвет картинки: точки уровня, где их осталось не больше 64 на 64.
    pub fn mean(&self) -> Result<[f32; 4]> {
        let m = (0..self.mips).find(|m| (self.width >> m).max(self.height >> m) <= 64).unwrap_or(self.mips - 1);
        let (w, h, _, data) = self.levels()[m];
        let p = Texture { format: self.format, width: w, height: h, mips: 1, faces: 1, data: data.to_vec() }.pixels()?;
        let mut s = [0f32; 4];
        p.iter().for_each(|p| (0..4).for_each(|i| s[i] += p[i] as f32));
        Ok(s.map(|v| v / p.len() as f32))
    }
    /// Точки первого уровня в RGBA, 8 бит на цвет.
    pub fn pixels(&self) -> Result<Vec<[u8; 4]>> {
        let (w, h) = (self.width, self.height);
        let (row, rows) = self.format.rows(w, h);
        let src = self.data.get(..row * rows).context(t!("обрезанный DDS"))?;
        if self.format == Format::Rgba8 {
            return Ok(src.chunks_exact(4).map(|p| p.try_into().unwrap()).collect());
        }
        let mut out = vec![[0u8; 4]; w * h];
        for (n, b) in src.chunks_exact(self.format.unit()).enumerate() {
            let (bx, by) = (n % w.div_ceil(4) * 4, n / w.div_ceil(4) * 4);
            let mut t = [0u8; 64];
            match self.format {
                Format::Bc1 => bcdec_rs::bc1(b, &mut t, 16),
                Format::Bc2 => bcdec_rs::bc2(b, &mut t, 16),
                Format::Bc3 => bcdec_rs::bc3(b, &mut t, 16),
                Format::Bc7 => bcdec_rs::bc7(b, &mut t, 16),
                Format::Bc4 => {
                    let mut g = [0u8; 16];
                    bcdec_rs::bc4(b, &mut g, 4, false);
                    t.chunks_exact_mut(4).zip(g).for_each(|(p, g)| p.copy_from_slice(&[g, g, g, 255]));
                }
                Format::Bc5 => {
                    let mut g = [0u8; 32];
                    bcdec_rs::bc5(b, &mut g, 8, false);
                    t.chunks_exact_mut(4).zip(g.chunks_exact(2)).for_each(|(p, g)| p.copy_from_slice(&[g[0], g[1], 0, 255]));
                }
                f => bail!(tf!("картинку {f:?} процессор не распаковывает")),
            }
            for y in 0..4.min(h - by) {
                for x in 0..4.min(w - bx) {
                    let o = (y * 4 + x) * 4;
                    out[(by + y) * w + bx + x] = t[o..o + 4].try_into().unwrap();
                }
            }
        }
        Ok(out)
    }

    /// Уровни всех граней: (ширина, высота, байт в строке, данные).
    pub fn levels(&self) -> Vec<(usize, usize, usize, &[u8])> {
        let mut o = 0;
        let mut v = vec![];
        for _ in 0..self.faces {
            for m in 0..self.mips {
                let (w, h) = ((self.width >> m).max(1), (self.height >> m).max(1));
                let (r, k) = self.format.rows(w, h);
                v.push((w, h, r, &self.data[o..o + r * k]));
                o += r * k;
            }
        }
        v
    }
}
