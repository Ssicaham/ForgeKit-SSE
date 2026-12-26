//! Файлы карт высот: PNG и TIFF на 8, 16 и 32 бита, RAW на 16 бит (как в CK) и RAW из чисел f32.
//! Рядом с выгрузкой лежит `.txt` с тем, чего в самом файле нет: какой высоте отвечают чёрный и белый и где это в мире.
use anyhow::{bail, ensure, Context, Result};
use fk_core::plugin::write_atomic;
use fk_core::relief::Relief;
use fk_core::shift::Block;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Картинка высот; строки идут с севера на юг, как в любом графическом редакторе.
#[derive(Clone, PartialEq, Debug)]
pub struct Chart {
    pub wide: usize,
    pub tall: usize,
    /// Целые значения приведены к 0…1, дробные остаются как в файле.
    pub v: Vec<f32>,
    pub float: bool,
}
/// Как значения становятся высотами.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tune {
    /// Высота чёрного (нуля) и белого (единицы).
    pub black: f32,
    pub white: f32,
    /// Верхняя строка файла — юг.
    pub flip: bool,
}
/// То, что записано рядом с картой.
#[derive(Clone, PartialEq, Debug)]
pub struct Legend {
    pub world: String,
    pub block: Block,
    pub black: f32,
    pub white: f32,
    pub size: (usize, usize),
}
const MOST: usize = 1 << 28;

impl Chart {
    /// `size` нужен только файлам без заголовка; если его нет, карта считается квадратной.
    pub fn read(path: &Path, size: Option<(usize, usize)>) -> Result<Chart> {
        let b = std::fs::read(path).with_context(|| path.display().to_string())?;
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "png" => Chart::png(&b),
            "tif" | "tiff" => Chart::tiff(&b),
            "raw" | "r16" | "r32" | "f32" | "bin" => Chart::raw(&b, if matches!(ext.as_str(), "r32" | "f32") { 4 } else { 2 }, size),
            _ => bail!(t!("карта высот — это файл .png, .tif, .raw, .r16 или .r32")),
        }
    }
    fn new(wide: usize, tall: usize, v: Vec<f32>, float: bool) -> Result<Chart> {
        ensure!(wide > 1 && tall > 1 && v.len() == wide * tall, t!("размер карты высот не сходится с её данными"));
        ensure!(v.iter().all(|x| x.is_finite()), t!("в карте высот есть точки без высоты"));
        Ok(Chart { wide, tall, v, float })
    }
    fn png(b: &[u8]) -> Result<Chart> {
        let mut d = png::Decoder::new(std::io::Cursor::new(b));
        d.set_transformations(png::Transformations::EXPAND);
        let mut r = d.read_info().context(t!("файл PNG не читается"))?;
        let n = r.output_buffer_size().filter(|n| *n <= MOST * 2).context(t!("карта высот слишком большая"))?;
        let mut o = vec![0; n];
        let i = r.next_frame(&mut o).context(t!("файл PNG не читается"))?;
        let ch = i.color_type.samples();
        let v: Vec<f32> = match i.bit_depth {
            png::BitDepth::Sixteen => o[..i.buffer_size()].chunks_exact(2 * ch).map(|c| grey(&c.chunks_exact(2).map(|x| u16::from_be_bytes([x[0], x[1]]) as f32 / 65535.0).collect::<Vec<_>>())).collect(),
            _ => o[..i.buffer_size()].chunks_exact(ch).map(|c| grey(&c.iter().map(|x| *x as f32 / 255.0).collect::<Vec<_>>())).collect(),
        };
        Chart::new(i.width as usize, i.height as usize, v, false)
    }
    fn tiff(b: &[u8]) -> Result<Chart> {
        use tiff::decoder::DecodingResult as D;
        let bad = || t!("файл TIFF не читается");
        let mut d = tiff::decoder::Decoder::new(std::io::Cursor::new(b)).context(bad())?;
        let (w, t) = d.dimensions().context(bad())?;
        ensure!((w as usize).saturating_mul(t as usize) <= MOST, t!("карта высот слишком большая"));
        let mut deep = tiff::decoder::Limits::default();
        deep.decoding_buffer_size = MOST * 8;
        d = d.with_limits(deep);
        let ch = d.colortype().context(bad())?.num_samples() as usize;
        let whole = |v: Vec<f32>, float: bool| Chart::new(w as usize, t as usize, if ch > 1 { v.chunks_exact(ch).map(grey).collect() } else { v }, float);
        match d.read_image().context(bad())? {
            D::U8(v) => whole(v.iter().map(|x| *x as f32 / 255.0).collect(), false),
            D::U16(v) => whole(v.iter().map(|x| *x as f32 / 65535.0).collect(), false),
            D::U32(v) => whole(v.iter().map(|x| (*x as f64 / u32::MAX as f64) as f32).collect(), false),
            // Высоты со знаком бывают у настоящих карт местности: это готовые метры.
            D::I16(v) => whole(v.iter().map(|x| *x as f32).collect(), true),
            D::I32(v) => whole(v.iter().map(|x| *x as f32).collect(), true),
            D::F32(v) => whole(v, true),
            D::F64(v) => whole(v.iter().map(|x| *x as f32).collect(), true),
            _ => bail!(t!("такой TIFF не поддерживается: нужны 8, 16 или 32 бита на точку")),
        }
    }
    fn raw(b: &[u8], step: usize, size: Option<(usize, usize)>) -> Result<Chart> {
        let n = b.len() / step;
        let side = (n as f64).sqrt().round() as usize;
        let (w, t) = match size { Some(s) if s.0 * s.1 == n => s, _ => (side, side) };
        ensure!(w * t * step == b.len(), tf!("в файле {n} точек: карта не квадратная, укажите её ширину и высоту"));
        let v = if step == 2 { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as f32 / 65535.0).collect() } else { b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
        Chart::new(w, t, v, step == 4)
    }
    pub fn span(&self) -> (f32, f32) {
        self.v.iter().fold((f32::MAX, f32::MIN), |a, x| (a.0.min(*x), a.1.max(*x)))
    }
    /// Карта, снятая с земли; чёрный — самая низкая точка, белый — самая высокая.
    pub fn of(r: &Relief) -> (Chart, Tune) {
        let (lo, hi) = r.span();
        let hi = if hi > lo { hi } else { lo + 1.0 };
        let v = (0..r.tall).rev().flat_map(|y| r.h[y * r.wide..(y + 1) * r.wide].iter().map(move |h| (h - lo) / (hi - lo))).collect();
        (Chart { wide: r.wide, tall: r.tall, v, float: false }, Tune { black: lo, white: hi, flip: false })
    }
    /// Растянуть карту на весь прямоугольник ячеек.
    pub fn fill(&self, r: &mut Relief, t: &Tune) {
        // Точка в точку, если размер тот же или на единицу меньше: 1024 точки на 32 ячейки, как в CK.
        let rate = |n: usize, m: usize| if n == m || n + 1 == m { 1.0 } else { (n - 1) as f32 / (m - 1) as f32 };
        let (kx, ky) = (rate(self.wide, r.wide), rate(self.tall, r.tall));
        let (rw, rt) = ((r.wide - 1) as f32, (r.tall - 1) as f32);
        let exact = kx == 1.0 && ky == 1.0;
        r.draw(|u, v| {
            let y = if t.flip { v * rt } else { rt - v * rt };
            let (x, y) = (u * rw * kx, y * ky);
            // У карты на единицу меньше недостающая строка — самая северная или самая южная: повторяется крайняя.
            let y = if exact && !t.flip && self.tall + 1 == rt as usize + 1 { (y - 1.0).max(0.0) } else { y };
            t.black + self.sample(x, y, kx.max(1.0), ky.max(1.0)) * (t.white - t.black)
        });
    }
    fn sample(&self, x: f32, y: f32, wx: f32, wy: f32) -> f32 {
        let at = |i: isize, j: isize| self.v[j.clamp(0, self.tall as isize - 1) as usize * self.wide + i.clamp(0, self.wide as isize - 1) as usize];
        if wx > 1.5 || wy > 1.5 {
            // Карта подробнее земли: берётся среднее по площади точки.
            let (x0, x1) = ((x - wx / 2.0).round() as isize, (x + wx / 2.0).round() as isize);
            let (y0, y1) = ((y - wy / 2.0).round() as isize, (y + wy / 2.0).round() as isize);
            let (mut s, mut n) = (0.0, 0.0);
            for j in y0..=y1 { for i in x0..=x1 { s += at(i, j); n += 1.0; } }
            return s / n;
        }
        let (i, j) = (x.floor(), y.floor());
        let (u, v) = (x - i, y - j);
        let (i, j) = (i as isize, j as isize);
        if u < 1e-4 && v < 1e-4 { return at(i, j) }
        // Кривая по четырём точкам: у растянутой карты не остаётся граней.
        let curve = |a: f32, b: f32, c: f32, d: f32, t: f32| b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
        // За краем карты склон продолжается: иначе у самой кромки появилась бы полка.
        let bent = |f: &dyn Fn(isize) -> f32, k: isize, n: usize, t: f32| {
            let (b, c, last) = (f(k), f(k + 1), n as isize - 1);
            curve(if k < 1 { 2.0 * b - c } else { f(k - 1) }, b, c, if k + 2 > last { 2.0 * c - b } else { f(k + 2) }, t)
        };
        let z = bent(&|j| bent(&|i| at(i, j), i, self.wide, u), j, self.tall, v);
        // За пределы соседних точек кривая не выходит: иначе у обрывов появились бы гребни.
        let near = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
        z.clamp(near.iter().copied().fold(f32::MAX, f32::min), near.iter().copied().fold(f32::MIN, f32::max))
    }
    /// Записать файл; вид — по расширению. Дробные форматы хранят сами высоты.
    pub fn write(path: &Path, r: &Relief, world: &str) -> Result<Legend> {
        let (c, t) = Chart::of(r);
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let deep = || c.v.par_iter().map(|x| (x * 65535.0).round().clamp(0.0, 65535.0) as u16).collect::<Vec<_>>();
        let heights = || c.v.par_iter().map(|x| t.black + x * (t.white - t.black)).collect::<Vec<f32>>();
        let mut l = Legend { world: world.into(), block: r.block, black: t.black, white: t.white, size: (c.wide, c.tall) };
        let b = match ext.as_str() {
            "png" => {
                let mut o = vec![];
                let mut e = png::Encoder::new(&mut o, c.wide as u32, c.tall as u32);
                e.set_color(png::ColorType::Grayscale);
                e.set_depth(png::BitDepth::Sixteen);
                let mut w = e.write_header()?;
                w.write_image_data(&deep().iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>())?;
                w.finish()?;
                o
            }
            "tif" | "tiff" => {
                let mut o = std::io::Cursor::new(vec![]);
                tiff::encoder::TiffEncoder::new(&mut o)?.write_image::<tiff::encoder::colortype::Gray16>(c.wide as u32, c.tall as u32, &deep())?;
                o.into_inner()
            }
            "raw" | "r16" => deep().iter().flat_map(|x| x.to_le_bytes()).collect(),
            "r32" => {
                (l.black, l.white) = (0.0, 1.0);
                heights().iter().flat_map(|x| x.to_le_bytes()).collect()
            }
            _ => bail!(t!("карта высот — это файл .png, .tif, .raw, .r16 или .r32")),
        };
        write_atomic(path, &b)?;
        write_atomic(&Legend::path(path), l.text().as_bytes())?;
        Ok(l)
    }
}
fn grey(c: &[f32]) -> f32 {
    // Прозрачность высотой не считается; у цветной картинки берётся яркость.
    match c { [r, g, b, ..] => r * 0.2126 + g * 0.7152 + b * 0.0722, _ => c[0] }
}
impl Legend {
    pub fn path(chart: &Path) -> PathBuf {
        let mut n = chart.file_name().unwrap_or_default().to_os_string();
        n.push(".txt");
        chart.with_file_name(n)
    }
    /// Имена строк английские и постоянные: файл читают и другие программы.
    pub fn text(&self) -> String {
        let b = &self.block;
        format!("ForgeKit heightmap\r\nworld={}\r\ncells={},{},{},{}\r\nblack={}\r\nwhite={}\r\nsize={},{}\r\ntop=north\r\n", self.world, b.lo.0, b.lo.1, b.hi.0, b.hi.1, self.black, self.white, self.size.0, self.size.1)
    }
    pub fn read(t: &str) -> Option<Legend> {
        let get = |k: &str| t.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('='));
        let ints = |k: &str| get(k)?.split(',').map(|x| x.trim().parse::<i32>().ok()).collect::<Option<Vec<_>>>();
        let (c, s) = (ints("cells")?, ints("size")?);
        let num = |k: &str| get(k)?.trim().parse::<f32>().ok().filter(|x| x.is_finite());
        (c.len() == 4 && s.len() == 2 && s.iter().all(|x| *x > 1)).then_some(())?;
        Some(Legend { world: get("world")?.trim().into(), block: Block::new((c[0], c[1]), (c[2], c[3])), black: num("black")?, white: num("white")?, size: (s[0] as usize, s[1] as usize) })
    }
    pub fn beside(chart: &Path) -> Option<Legend> {
        Legend::read(&std::fs::read_to_string(Legend::path(chart)).ok()?)
    }
}

/// Обычная цветная картинка PNG: по три байта на точку.
pub fn picture(w: u32, h: u32, rgb: &[u8]) -> Result<Vec<u8>> {
    let mut o = vec![];
    let mut e = png::Encoder::new(&mut o, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(rgb)?;
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fk_core::relief::{Area, Noise};
    fn hills() -> Relief {
        let mut r = Relief::flat(Block::new((-2, 3), (0, 4)), 0.0);
        r.add_noise(Area::of(&r), &Noise { amplitude: 9000.0, size: 5000.0, ..Default::default() }, 1.0, true);
        r.fit();
        r
    }
    #[test]
    fn every_format_brings_the_same_land_back() {
        let d = tempfile::tempdir().unwrap();
        let r = hills();
        for n in ["a.png", "a.tif", "a.raw", "a.r16", "a.r32"] {
            let p = d.path().join(n);
            let l = Chart::write(&p, &r, "Остров").unwrap();
            let back = Legend::beside(&p).unwrap();
            assert_eq!(back, l, "{n}");
            let c = Chart::read(&p, Some(back.size)).unwrap();
            assert_eq!((c.wide, c.tall, c.float), (97, 65, n == "a.r32"), "{n}");
            let mut m = Relief::flat(back.block, 0.0);
            c.fill(&mut m, &Tune { black: back.black, white: back.white, flip: false });
            m.fit();
            assert_eq!(m.h, r.h, "{n}: после округления до шага записи карта та же");
        }
        // Верх картинки — север.
        let c = Chart::read(&d.path().join("a.png"), None).unwrap();
        let (lo, hi) = r.span();
        assert!((lo + c.v[5] * (hi - lo) - r.at(5, 64)).abs() < 1.0);
        assert!(Chart::read(&d.path().join("a.raw"), None).is_err(), "без размера неквадратная карта не читается");
        assert!(Chart::read(&d.path().join("нет.png"), None).is_err());
        std::fs::write(d.path().join("bad.png"), b"PNG").unwrap();
        std::fs::write(d.path().join("bad.tif"), b"II*\0").unwrap();
        assert!(["bad.png", "bad.tif"].iter().all(|n| Chart::read(&d.path().join(n), None).is_err()));
    }
    #[test]
    fn a_map_is_stretched_smoothly_or_averaged() {
        // Наклон из четырёх точек на две ячейки.
        let c = Chart { wide: 4, tall: 4, v: (0..16).map(|i| (i % 4) as f32 / 3.0).collect(), float: false };
        let mut r = Relief::flat(Block::new((0, 0), (1, 1)), 0.0);
        c.fill(&mut r, &Tune { black: 100.0, white: 740.0, flip: false });
        assert!((0..65).all(|x| (r.at(x, 20) - (100.0 + x as f32 * 10.0)).abs() < 12.0), "{:?}", (0..65).map(|x| r.at(x, 20)).collect::<Vec<_>>());
        assert_eq!((r.at(0, 0), r.at(64, 64)), (100.0, 740.0));
        // Карта в восемь раз подробнее: полосы сливаются в среднее.
        let c = Chart { wide: 512, tall: 512, v: (0..512 * 512).map(|i| (i % 2) as f32).collect(), float: false };
        c.fill(&mut r, &Tune { black: 0.0, white: 1000.0, flip: false });
        assert!((400.0..600.0).contains(&r.at(30, 30)), "{}", r.at(30, 30));
        // 64 точки на две ячейки: точка в точку, крайняя повторяется.
        let c = Chart { wide: 64, tall: 64, v: (0..64 * 64).map(|i| (i / 64) as f32 / 64.0).collect(), float: false };
        c.fill(&mut r, &Tune { black: 0.0, white: 6400.0, flip: false });
        assert_eq!((r.at(7, 64), r.at(7, 63), r.at(7, 62), r.at(7, 0)), (0.0, 0.0, 100.0, 6300.0));
        c.fill(&mut r, &Tune { black: 0.0, white: 6400.0, flip: true });
        assert_eq!((r.at(7, 0), r.at(7, 1), r.at(7, 64)), (0.0, 100.0, 6300.0));
    }
}
