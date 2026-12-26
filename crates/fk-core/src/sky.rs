//! Погода и климат: какими становятся небо, свет и туман в этом мире в этот час.
//!
//! Что подтверждено файлами игры: слой облаков — первая буква имени подзаписи `?0TX` минус «0», и у ясной погоды
//! включены ровно те слои, у которых есть текстура; времена климата записаны десятками минут.
//! Предположения: между четырьмя временами суток цвета меняются плавно, солнце идёт с востока на запад через юг.
use crate::plugin::{cut, u32at};
use crate::world::CELL;
use crate::session::{Key, Session};
use crate::strings::decode;

type Rgb = [f32; 3];
/// Рассвет, день, закат, ночь.
type Four<T> = [T; 4];

/// Номера цветов погоды.
mod tone {
    pub const UPPER: usize = 0;
    pub const FOG_NEAR: usize = 1;
    pub const SUNLIGHT: usize = 4;
    pub const SUN: usize = 5;
    pub const STARS: usize = 6;
    pub const LOWER: usize = 7;
    pub const HORIZON: usize = 8;
    pub const EFFECTS: usize = 9;
    pub const FOG_FAR: usize = 12;
}

/// Цветокоррекция из записи `IMGS`: насыщенность, яркость, контраст, доля и цвет тонировки.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub tint: [f32; 4],
}
impl Default for Grade {
    fn default() -> Grade {
        Grade { saturation: 1.0, brightness: 1.0, contrast: 1.0, tint: [0.0, 1.0, 1.0, 1.0] }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Cloud {
    pub layer: usize,
    pub texture: String,
    color: Four<Rgb>,
    alpha: Four<f32>,
    /// Сколько полотен текстуры проходит за секунду.
    pub speed: [f32; 2],
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weather {
    pub key: Key,
    pub name: String,
    clouds: Vec<Cloud>,
    tones: Vec<Four<Rgb>>,
    /// Рассеянный свет с шести сторон: X+, X−, Y+, Y−, Z+, Z−.
    sides: Four<[Rgb; 6]>,
    /// Днём и ночью: начало, конец, степень и предел.
    fog: [[f32; 4]; 2],
    /// Модели на небе: северное сияние, облачные гряды.
    pub statics: Vec<String>,
    grades: Four<Grade>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Climate {
    /// Начало и конец рассвета, начало и конец заката, в часах.
    pub times: [f32; 4],
    pub sun: String,
    pub glare: String,
    pub stars: String,
    /// Погоды и их вероятность.
    pub weathers: Vec<(Key, u32)>,
}
impl Default for Climate {
    fn default() -> Climate {
        Climate { times: [5.5, 10.0, 16.0, 20.5], sun: String::new(), glare: String::new(), stars: String::new(), weathers: vec![] }
    }
}
/// Облака на этот час.
#[derive(Clone, Debug, PartialEq)]
pub struct Veil {
    pub layer: usize,
    pub texture: String,
    pub color: Rgb,
    pub alpha: f32,
    pub speed: [f32; 2],
}
/// Всё, что нужно, чтобы нарисовать небо и осветить землю.
#[derive(Clone, Debug, PartialEq)]
pub struct Air {
    pub upper: Rgb,
    pub lower: Rgb,
    pub horizon: Rgb,
    pub sunlight: Rgb,
    pub sun: Rgb,
    pub stars: Rgb,
    pub effects: Rgb,
    pub sides: [Rgb; 6],
    pub fog: [Rgb; 2],
    pub fog_range: [f32; 4],
    /// Куда светит солнце: направление на него; ночью — на луну.
    pub to_sun: Rgb,
    /// Видно ли само солнце.
    pub day: bool,
    pub clouds: Vec<Veil>,
    pub grade: Grade,
}

fn rgb(d: &[u8], at: usize) -> Rgb {
    std::array::from_fn(|i| d.get(at + i).copied().unwrap_or(0) as f32 / 255.0)
}
fn f(d: &[u8], at: usize) -> f32 {
    if d.len() >= at + 4 { f32::from_bits(u32at(d, at)) } else { 0.0 }
}
fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

impl Climate {
    /// Доли рассвета, дня, заката и ночи в этот час.
    pub fn parts(&self, hour: f32) -> Four<f32> {
        let [a, b, c, d] = self.times;
        let h = hour.rem_euclid(24.0);
        let ramp = |from: f32, to: f32| ((h - from) / (to - from).max(1e-3)).clamp(0.0, 1.0);
        let one = |i: usize, j: usize, k: f32| { let mut v = [0.0; 4]; v[i] += 1.0 - k; v[j] += k; v };
        let (dawn, dusk) = ((a + b) / 2.0, (c + d) / 2.0);
        if h < a || h >= d {
            [0.0, 0.0, 0.0, 1.0]
        } else if h < dawn {
            one(3, 0, ramp(a, dawn))
        } else if h < b {
            one(0, 1, ramp(dawn, b))
        } else if h < c {
            [0.0, 1.0, 0.0, 0.0]
        } else if h < dusk {
            one(1, 2, ramp(c, dusk))
        } else {
            one(2, 3, ramp(dusk, d))
        }
    }
    /// Направление на солнце, а ночью — на луну, и видно ли солнце.
    pub fn to_sun(&self, hour: f32) -> (Rgb, bool) {
        let h = hour.rem_euclid(24.0);
        // Солнце над горизонтом от середины рассвета до середины заката.
        let (up, down) = ((self.times[0] + self.times[1]) / 2.0 - 1.5, (self.times[2] + self.times[3]) / 2.0 + 1.5);
        let day = (up..=down).contains(&h);
        let k = if day { (h - up) / (down - up) } else { (h - down).rem_euclid(24.0) / (24.0 - down + up) };
        let (s, c) = (k * std::f32::consts::PI).sin_cos();
        // Восток — плюс X, юг — минус Y.
        let v = [c, -0.35, s.max(0.12)];
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        (v.map(|x| x / l), day)
    }
}
impl Weather {
    /// Включённые слои облаков и их текстуры.
    pub fn layers(&self) -> Vec<(usize, String)> {
        self.clouds.iter().map(|c| (c.layer, c.texture.clone())).collect()
    }
    pub fn at(&self, c: &Climate, hour: f32) -> Air {
        let p = c.parts(hour);
        let blend = |v: &Four<Rgb>| -> Rgb { std::array::from_fn(|i| (0..4).map(|t| v[t][i] * p[t]).sum()) };
        let tone = |i: usize| self.tones.get(i).map_or([0.0; 3], &blend);
        let night = p[3];
        let (to_sun, day) = c.to_sun(hour);
        let fog = std::array::from_fn(|i| mix(self.fog[0][i], self.fog[1][i], night));
        Air {
            upper: tone(tone::UPPER),
            lower: tone(tone::LOWER),
            horizon: tone(tone::HORIZON),
            sunlight: tone(tone::SUNLIGHT),
            sun: tone(tone::SUN),
            stars: tone(tone::STARS),
            effects: tone(tone::EFFECTS),
            sides: std::array::from_fn(|s| std::array::from_fn(|i| (0..4).map(|t| self.sides[t][s][i] * p[t]).sum())),
            fog: [tone(tone::FOG_NEAR), if self.tones.len() > tone::FOG_FAR { tone(tone::FOG_FAR) } else { tone(tone::FOG_NEAR) }],
            fog_range: fog,
            to_sun,
            day,
            grade: { let g = |f: &dyn Fn(&Grade) -> f32| (0..4).map(|t| f(&self.grades[t]) * p[t]).sum::<f32>(); Grade { saturation: g(&|x| x.saturation), brightness: g(&|x| x.brightness), contrast: g(&|x| x.contrast), tint: std::array::from_fn(|i| g(&|x| x.tint[i])) } },
            clouds: self.clouds.iter().map(|c| Veil { layer: c.layer, texture: c.texture.clone(), color: blend(&c.color), alpha: (0..4).map(|t| c.alpha[t] * p[t]).sum(), speed: c.speed }).filter(|c| c.alpha > 0.0).collect(),
        }
    }
}

impl Session {
    pub fn weather(&self, k: Key) -> Option<Weather> {
        let mut w = Weather { key: k, name: self.row(k).map(|r| r.edid.to_string()).unwrap_or_default(), ..Default::default() };
        let mut names: Vec<(usize, String)> = vec![];
        let (mut colors, mut alphas, mut off, mut across, mut along, mut side, mut statics) = (vec![], vec![], 0u32, vec![], vec![], 0, vec![]);
        let mut looks = vec![];
        let four = |d: &[u8], at: usize| -> Four<Rgb> { std::array::from_fn(|i| rgb(d, at + i * 4)) };
        let (plugin, h) = self.peek(k, &mut |s, d| {
            match &s {
                [c, b'0', b'T', b'X'] if (48..80).contains(c) => names.push((*c as usize - 48, decode(cut(d)))),
                b"PNAM" => colors = d.chunks_exact(16).map(|c| four(c, 0)).collect(),
                b"JNAM" => alphas = d.chunks_exact(16).map(|c| std::array::from_fn(|i| f(c, i * 4))).collect(),
                b"NAM1" if d.len() >= 4 => off = u32at(d, 0),
                b"RNAM" => along = d.to_vec(),
                b"QNAM" => across = d.to_vec(),
                b"NAM0" => w.tones = d.chunks_exact(16).map(|c| four(c, 0)).collect(),
                b"FNAM" if d.len() >= 32 => w.fog = [[f(d, 0), f(d, 4), f(d, 16), f(d, 24)], [f(d, 8), f(d, 12), f(d, 20), f(d, 28)]],
                b"DALC" => {
                    if side < 4 {
                        w.sides[side] = std::array::from_fn(|i| rgb(d, i * 4));
                    }
                    side += 1;
                }
                b"IMSP" if d.len() >= 16 => looks = (0..4).map(|i| u32at(d, i * 4)).collect(),
                b"TNAM" if d.len() >= 4 => statics.push(u32at(d, 0)),
                _ => {}
            }
            true
        })?;
        if h.sig != *b"WTHR" {
            return None;
        }
        // 127 — слой стоит на месте. Множитель скорости — предположение.
        let speed = |v: &[u8], i: usize| (v.get(i).copied().unwrap_or(127) as f32 - 127.0) / 12_700.0;
        w.clouds = names.into_iter().filter(|(i, t)| off >> i & 1 == 0 && !t.is_empty()).map(|(i, texture)| Cloud {
            layer: i,
            texture,
            color: colors.get(i).copied().unwrap_or([[1.0; 3]; 4]),
            alpha: alphas.get(i).copied().unwrap_or([1.0; 4]),
            speed: [speed(&across, i), speed(&along, i)],
        }).collect();
        w.clouds.sort_by_key(|c| c.layer);
        for (g, f) in w.grades.iter_mut().zip(looks) {
            *g = self.global(plugin, f).and_then(|k| self.grade(k)).unwrap_or_default();
        }
        for f in statics {
            let Some(k) = self.global(plugin, f) else { continue };
            self.peek(k, &mut |s, d| {
                if s == *b"MODL" {
                    w.statics.push(decode(cut(d)));
                }
                true
            });
        }
        Some(w)
    }
    /// Цветокоррекция записи `IMGS`.
    pub fn grade(&self, k: Key) -> Option<Grade> {
        let mut g = Grade::default();
        let (_, h) = self.peek(k, &mut |s, d| {
            // В старых записях всё лежит в одной подзаписи: семь чисел HDR, потом те же поля.
            let (film, tint) = match &s { b"CNAM" => (Some(0), None), b"TNAM" => (None, Some(0)), b"ENAM" => (Some(28), Some(40)), _ => (None, None) };
            if let Some(o) = film.filter(|o| d.len() >= o + 12) {
                (g.saturation, g.brightness, g.contrast) = (f(d, o), f(d, o + 4), f(d, o + 8));
            }
            if let Some(o) = tint.filter(|o| d.len() >= o + 16) {
                g.tint = std::array::from_fn(|i| f(d, o + i * 4));
            }
            true
        })?;
        (h.sig == *b"IMGS").then_some(g)
    }
    /// Цветокоррекция внутренней ячейки.
    pub fn cell_grade(&self, cell: Key) -> Option<Grade> {
        let mut form = None;
        let (p, _) = self.peek(cell, &mut |s, d| {
            if s == *b"XCIM" && d.len() >= 4 {
                form = Some(u32at(d, 0));
            }
            form.is_none()
        })?;
        self.grade(self.global(p, form?)?)
    }
    /// Записать границы региона: у каждой области — спад к краю и точки.
    pub fn set_region_areas(&mut self, k: Key, areas: &[(u32, Vec<[f32; 2]>)]) -> anyhow::Result<()> {
        anyhow::ensure!(areas.iter().all(|a| a.1.len() >= 3), t!("у области должно быть хотя бы три точки"));
        anyhow::ensure!(self.sig_of(k) == Some(*b"REGN"), tf!("{}: это не регион", self.describe(k)));
        self.txn(tf!("{}: границы", self.describe(k)), None, |s| {
            let r = s.ensure_active(k)?;
            let mut subs = r.subs()?;
            subs.retain(|x| !matches!(&x.sig, b"RPLI" | b"RPLD"));
            let at = subs.iter().rposition(|x| matches!(&x.sig, b"EDID" | b"RCLR" | b"WNAM")).map_or(0, |i| i + 1);
            let new = areas.iter().flat_map(|(fall, v)| [crate::plugin::Sub::new(b"RPLI", fall.to_le_bytes().to_vec()), crate::plugin::Sub::new(b"RPLD", v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())]);
            subs.splice(at..at, new);
            s.put(k, Some(r.with_subs(&subs)));
            Ok(())
        })
    }
    /// Новый регион мира с одной областью.
    pub fn create_region(&mut self, world: Key, edid: &str, area: Vec<[f32; 2]>) -> anyhow::Result<Key> {
        self.check_edid(edid)?;
        anyhow::ensure!(area.len() >= 3, t!("у области должно быть хотя бы три точки"));
        let k = self.txn(tf!("Создать регион {edid}"), None, |s| {
            let k = s.create_in(*b"REGN", edid, None)?;
            let w = s.local_or_add(world)?;
            let r = s.active.records[&k].clone();
            let mut subs = vec![crate::plugin::Sub::new(b"EDID", [edid.as_bytes(), b"\0"].concat()), crate::plugin::Sub::new(b"RCLR", vec![230, 140, 40, 0]), crate::plugin::Sub::new(b"WNAM", w.to_le_bytes().to_vec())];
            // Спад 1024 — у пяти регионов игры из шести.
            subs.push(crate::plugin::Sub::new(b"RPLI", 1024u32.to_le_bytes().to_vec()));
            subs.push(crate::plugin::Sub::new(b"RPLD", area.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()));
            s.put(k, Some(r.with_subs(&subs)));
            Ok(k)
        })?;
        Ok(k)
    }
    pub fn climate(&self, k: Key) -> Option<Climate> {
        let mut c = Climate::default();
        let mut list = vec![];
        let (plugin, h) = self.peek(k, &mut |s, d| {
            match &s {
                b"TNAM" if d.len() >= 4 => c.times = std::array::from_fn(|i| d[i] as f32 / 6.0),
                b"FNAM" => c.sun = decode(cut(d)),
                b"GNAM" => c.glare = decode(cut(d)),
                b"MODL" => c.stars = decode(cut(d)),
                b"WLST" => list = d.chunks_exact(12).map(|c| (u32at(c, 0), u32at(c, 4))).collect(),
                _ => {}
            }
            true
        })?;
        c.weathers = list.into_iter().filter_map(|(f, n)| Some((self.global(plugin, f)?, n))).collect();
        (h.sig == *b"CLMT").then_some(c)
    }
    /// Климат мира; его может задавать мир-родитель.
    pub fn climate_of(&self, world: Key) -> Climate {
        let mut form = None;
        let p = self.peek(self.lender(world, 4), &mut |s, d| {
            if s == *b"CNAM" && d.len() >= 4 {
                form = Some(u32at(d, 0));
            }
            true
        });
        p.zip(form).and_then(|((p, _), f)| self.climate(self.global(p, f)?)).unwrap_or_default()
    }
    /// Какая погода бывает в этом месте чаще всего: сначала её задают регионы, потом климат мира.
    pub fn weather_at(&self, world: Key, at: [f32; 2]) -> Option<Key> {
        let best = |v: &[(Key, u32)]| v.iter().filter(|w| self.sig_of(w.0) == Some(*b"WTHR")).max_by_key(|w| w.1).map(|w| w.0);
        let mut regions: Vec<(u8, Vec<(Key, u32)>)> = self.regions(world).into_iter().filter(|r| r.holds(at)).filter_map(|r| Some((r.weather.as_ref()?.0, r.weather?.1))).collect();
        regions.sort_by_key(|r| std::cmp::Reverse(r.0));
        regions.iter().find_map(|r| best(&r.1)).or_else(|| best(&self.climate_of(world).weathers))
    }
    /// Регионы мира.
    pub fn regions(&self, world: Key) -> Vec<Region> {
        let all: Vec<Key> = self.rows.iter().filter(|r| r.alive && r.sig == *b"REGN").map(|r| r.key).collect();
        all.into_iter().filter_map(|k| self.region(k)).filter(|r| r.world == Some(world)).collect()
    }
    pub fn region(&self, k: Key) -> Option<Region> {
        let mut r = Region { key: k, name: self.row(k).map(|r| r.edid.to_string()).unwrap_or_default(), world: None, color: [1.0; 3], areas: vec![], weather: None };
        let (mut world, mut weather, mut kind, mut rank) = (None, None, 0, 0);
        let (p, h) = self.peek(k, &mut |s, d| {
            match &s {
                b"RCLR" => r.color = rgb(d, 0),
                b"WNAM" if d.len() >= 4 => world = Some(u32at(d, 0)),
                b"RPLI" if d.len() >= 4 => r.areas.push((u32at(d, 0), vec![])),
                b"RPLD" => {
                    let v = d.chunks_exact(8).map(|c| [f(c, 0), f(c, 4)]).collect();
                    match r.areas.last_mut() { Some(a) => a.1 = v, None => r.areas.push((0, v)) }
                }
                b"RDAT" if d.len() >= 6 => (kind, rank) = (u32at(d, 0), d[5]),
                b"RDWT" if kind == 3 => weather = Some((rank, d.chunks_exact(12).map(|c| (u32at(c, 0), u32at(c, 4))).collect::<Vec<_>>())),
                _ => {}
            }
            true
        })?;
        r.world = world.and_then(|w| self.global(p, w));
        r.weather = weather.map(|(n, v)| (n, v.into_iter().filter_map(|(w, c)| Some((self.global(p, w)?, c))).collect()));
        (h.sig == *b"REGN").then_some(r)
    }
}

/// Регион: области на карте мира.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub key: Key,
    pub name: String,
    pub world: Option<Key>,
    pub color: Rgb,
    /// Спад к краю и точки границы.
    pub areas: Vec<(u32, Vec<[f32; 2]>)>,
    /// Приоритет и погоды с вероятностью.
    pub weather: Option<(u8, Vec<(Key, u32)>)>,
}
/// Задевает ли отрезок прямоугольник.
fn crosses(a: [f32; 2], b: [f32; 2], lo: [f32; 2], hi: [f32; 2]) -> bool {
    let (mut s, mut e) = (0.0f32, 1.0f32);
    for i in 0..2 {
        let d = b[i] - a[i];
        if d.abs() < 1e-6 { if a[i] < lo[i] || a[i] >= hi[i] { return false } continue }
        let (p, q) = ((lo[i] - a[i]) / d, (hi[i] - a[i]) / d);
        (s, e) = (s.max(p.min(q)), e.min(p.max(q)));
    }
    s < e
}
impl Region {
    pub fn holds(&self, p: [f32; 2]) -> bool {
        self.areas.iter().any(|a| inside(&a.1, p))
    }
    /// Ячейки, которых касаются области региона, хотя бы краем.
    pub fn cells(&self) -> Vec<(i32, i32)> {
        let mut all = std::collections::BTreeSet::new();
        for (_, v) in self.areas.iter().filter(|a| a.1.len() > 2) {
            let g = |i: usize, f: fn(f32, f32) -> f32| (v.iter().map(|p| p[i]).reduce(f).unwrap() / CELL).floor() as i32;
            for y in g(1, f32::min)..=g(1, f32::max) {
                for x in g(0, f32::min)..=g(0, f32::max) {
                    let (lo, hi) = ([x as f32 * CELL, y as f32 * CELL], [(x + 1) as f32 * CELL, (y + 1) as f32 * CELL]);
                    if inside(v, lo) || (0..v.len()).any(|i| crosses(v[i], v[(i + 1) % v.len()], lo, hi)) { all.insert((x, y)); }
                }
            }
        }
        all.into_iter().collect()
    }
}
/// Лежит ли точка внутри многоугольника.
pub fn inside(v: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut on = false;
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + 1) % v.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            on = !on;
        }
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_region_knows_its_cells() {
        let r = |v: Vec<[f32; 2]>| Region { key: 1, name: String::new(), world: None, color: [1.0; 3], areas: vec![(0, v)], weather: None };
        // Внутри одной ячейки; большой квадрат накрывает и те, где нет ни одной вершины; узкий треугольник — только свою полосу.
        assert_eq!(r(vec![[100.0, 100.0], [200.0, 100.0], [100.0, 200.0]]).cells(), [(0, 0)]);
        assert_eq!(r(vec![[-100.0, -100.0], [9000.0, -100.0], [9000.0, 9000.0], [-100.0, 9000.0]]).cells().len(), 16);
        let thin = r(vec![[100.0, 100.0], [12_000.0, 12_000.0], [12_100.0, 12_000.0]]).cells();
        assert!(thin.contains(&(0, 0)) && thin.contains(&(1, 1)) && thin.contains(&(2, 2)) && !thin.contains(&(0, 2)) && !thin.contains(&(2, 0)), "{thin:?}");
        assert!(r(vec![[0.0, 0.0], [1.0, 1.0]]).cells().is_empty());
    }
    #[test]
    fn hours_blend_into_each_other() {
        let c = Climate::default();
        assert_eq!((c.parts(3.0), c.parts(12.0), c.parts(23.0)), ([0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]));
        assert_eq!((c.parts(7.75), c.parts(18.25)), ([1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]));
        // Без скачков: за минуту доли меняются мало, а в сумме дают единицу.
        for i in 0..24 * 60 {
            let (a, b) = (c.parts(i as f32 / 60.0), c.parts((i + 1) as f32 / 60.0));
            assert!((a.iter().sum::<f32>() - 1.0).abs() < 1e-5 && (0..4).all(|k| (a[k] - b[k]).abs() < 0.02), "{i}: {a:?} {b:?}");
        }
        let (dawn, noon, dusk) = (c.to_sun(7.0), c.to_sun(13.0), c.to_sun(19.0));
        assert!(dawn.0[0] > 0.5 && dusk.0[0] < -0.5 && noon.0[2] > 0.9 && noon.1 && !c.to_sun(1.0).1);
    }
    #[test]
    fn a_point_is_found_in_a_region() {
        let l = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [5.0, 5.0], [0.0, 10.0]];
        assert!(inside(&l, [2.0, 2.0]) && inside(&l, [9.0, 8.0]) && !inside(&l, [5.0, 8.0]) && !inside(&l, [-1.0, 5.0]));
    }
}
