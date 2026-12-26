//! Образцы навмеша для предметов: один раз сделанный навмеш лестницы или помоста ставится под каждый такой же предмет.
//! В CK это «Import Base-Object Navmesh». Как CK хранит такие навмеши, на настоящих записях не проверено, поэтому образцы
//! лежат в своём файле ForgeKit, а в плагин попадает только обычный навмеш.
use crate::nav::{flag, turn, Draft, Face};
use crate::place::matrix;
use crate::trim::{self, Hole, Slack};
use crate::world::Spot;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

type V3 = [f32; 3];

/// Навмеш вокруг предмета: точки отсчитаны от него самого, без его поворота и масштаба.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mold {
    pub verts: Vec<V3>,
    /// Точки треугольника, его флаги и укрытия.
    pub faces: Vec<([u16; 3], u16, u16)>,
}
/// Все образцы: «файл плагина|номер записи» → образец.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Molds(pub BTreeMap<String, Mold>);

fn out(at: &Spot, p: V3) -> V3 {
    let m = matrix(at.rot);
    std::array::from_fn(|i| at.pos[i] + (0..3).map(|j| m[i][j] * p[j] * at.scale).sum::<f32>())
}
fn back(at: &Spot, p: V3) -> V3 {
    let m = matrix(at.rot);
    let d: V3 = std::array::from_fn(|i| p[i] - at.pos[i]);
    std::array::from_fn(|j| (0..3).map(|i| m[i][j] * d[i]).sum::<f32>() / at.scale.max(1e-3))
}

impl Mold {
    /// Запомнить эти треугольники для предмета, который стоит здесь. Двери и переходы принадлежат месту, а не предмету.
    pub fn take(d: &Draft, faces: &[usize], at: &Spot) -> Result<Mold> {
        ensure!(!faces.is_empty(), t!("выберите треугольники образца"));
        let mut m = Mold::default();
        let mut ids = std::collections::HashMap::new();
        for f in faces.iter().filter_map(|f| d.faces.get(*f)) {
            let v = f.v.map(|v| *ids.entry(v).or_insert_with(|| { m.verts.push(back(at, d.verts[v as usize])); (m.verts.len() - 1) as u16 }));
            m.faces.push((v, f.flags & !flag::DOOR, f.cover));
        }
        Ok(m)
    }
    /// Треугольники образца под предметом, который стоит здесь. Поваленный предмет их не даёт: ходить по нему нельзя.
    fn stand(&self, at: &Spot) -> Vec<([V3; 3], u16, u16)> {
        let v: Vec<V3> = self.verts.iter().map(|p| out(at, *p)).collect();
        self.faces.iter().filter(|f| f.0.iter().all(|i| (*i as usize) < v.len())).map(|f| (f.0.map(|i| v[i as usize]), f.1, f.2)).filter(|f| turn(f.0[0], f.0[1], f.0[2]) > 1.0).collect()
    }
    /// Поставить образец в навмеш. `fill` — место вырезается и заполняется треугольниками образца, иначе только вырезается.
    /// `false` — навмеш образца не касается.
    pub fn press(&self, d: &mut Draft, at: &Spot, fill: bool, s: &Slack) -> Result<bool> {
        let mut new = self.stand(at);
        ensure!(!new.is_empty(), t!("предмет лежит на боку: навмеш образца стал бы стеной"));
        if fill { self.settle(d, &mut new) }
        let holes: Vec<Hole> = new.iter().map(|(c, ..)| Hole { ring: c.iter().map(|p| [p[0], p[1]]).collect(), low: c.iter().map(|p| p[2]).fold(f32::MAX, f32::min) - 100.0, high: c.iter().map(|p| p[2]).fold(f32::MIN, f32::max) + 40.0 }).collect();
        if !fill { return trim::cut(d, &holes, s) }
        let was = trim::carve(d, &holes)?;
        let first = d.faces.len();
        for (c, flags, cover) in new {
            let v = [trim::place(d, c[0])?, trim::place(d, c[1])?, trim::place(d, c[2])?];
            let p = v.map(|x| d.verts[x as usize]);
            if v[0] == v[1] || v[1] == v[2] || v[2] == v[0] || turn(p[0], p[1], p[2]) <= 0.5 { continue }
            d.faces.push(Face { v, flags: flags | flag::FOUND, cover, ..Default::default() });
        }
        ensure!(d.faces.len() > first, t!("образец пуст"));
        crate::grow::heal(d, 8.0, trim::NEW)?;
        if was { trim::settle(d, s) }
        Ok(was)
    }
    /// Край образца опускается или поднимается на пол вокруг: на неровной земле он иначе повис бы ступенькой.
    fn settle(&self, d: &Draft, new: &mut [([V3; 3], u16, u16)]) {
        const REACH: f32 = 32.0;
        let near = |a: V3, b: V3| (0..3).all(|i| (a[i] - b[i]).abs() < 0.1);
        let mut rim: Vec<(V3, f32)> = vec![];
        for (i, (c, ..)) in new.iter().enumerate() {
            for e in 0..3 {
                let (a, b) = (c[e], c[(e + 1) % 3]);
                if new.iter().enumerate().any(|(j, (o, ..))| j != i && (0..3).any(|k| near(o[k], b) && near(o[(k + 1) % 3], a))) { continue }
                for p in [a, b] {
                    if rim.iter().any(|r| near(r.0, p)) { continue }
                    let floor = d.faces.iter().enumerate().filter_map(|(f, _)| crate::nav::height(d.corners(f), p)).filter(|z| (z - p[2]).abs() <= REACH).min_by(|a, b| (a - p[2]).abs().total_cmp(&(b - p[2]).abs()));
                    if let Some(z) = floor { rim.push((p, z)) }
                }
            }
        }
        for (c, ..) in new { for p in c { if let Some(r) = rim.iter().find(|r| near(r.0, *p)) { p[2] = r.1 } } }
    }
    pub fn area(&self) -> f32 {
        self.faces.iter().map(|f| { let c = f.0.map(|i| self.verts[i as usize]); turn(c[0], c[1], c[2]).abs() / 2.0 }).sum()
    }
}
impl crate::session::Session {
    /// Имя предмета в файле образцов: оно не зависит от порядка загрузки.
    pub fn mold_name(&self, base: crate::session::Key) -> Option<String> {
        let p = self.base.plugins.get(crate::session::key_plugin(base) as usize).map(|p| p.name.clone()).or_else(|| (crate::session::key_plugin(base) == self.active.idx).then(|| self.active_name().to_string()))?;
        Some(format!("{}|{:06X}", p.to_lowercase(), crate::session::key_id(base)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Home;
    fn floor(n: u16, z: impl Fn(f32, f32) -> f32) -> Draft {
        let mut d = Draft::new(Home::Cell(None));
        for y in 0..=n { for x in 0..=n { let (x, y) = (x as f32 * 128.0, y as f32 * 128.0); d.add_vertex([x, y, z(x, y)]).unwrap(); } }
        let v = |x: u16, y: u16| y * (n + 1) + x;
        for y in 0..n { for x in 0..n { d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)]).unwrap(); d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)]).unwrap(); } }
        d
    }
    /// Пандус 200×100 с площадкой: x от −100 до 100, подъём от 0 до 60.
    fn ramp() -> Mold {
        Mold { verts: vec![[-100.0, -50.0, 0.0], [100.0, -50.0, 60.0], [100.0, 50.0, 60.0], [-100.0, 50.0, 0.0]], faces: vec![([0, 1, 2], flag::FOUND | flag::PREFERRED, 0), ([0, 2, 3], flag::FOUND | flag::PREFERRED, 0)] }
    }
    fn total(d: &Draft) -> f32 { (0..d.faces.len()).map(|f| crate::grow::area(d, f)).sum() }
    #[test]
    fn a_sample_keeps_its_place_under_the_object() {
        let at = Spot { pos: [500.0, 300.0, 20.0], rot: [0.0, 0.0, 0.7], scale: 1.5 };
        let mut d = Draft::new(Home::Cell(None));
        for p in ramp().verts { d.add_vertex(out(&at, p)).unwrap(); }
        d.add_face([0, 1, 2]).unwrap();
        d.add_face([0, 2, 3]).unwrap();
        let m = Mold::take(&d, &[0, 1], &at).unwrap();
        for (a, b) in m.verts.iter().zip(ramp().verts) { assert!((0..3).all(|i| (a[i] - b[i]).abs() < 0.01), "{a:?} {b:?}") }
        assert!((m.area() - 20_000.0).abs() < 1.0);
        assert!(Mold::take(&d, &[], &at).is_err());
    }
    #[test]
    fn a_pressed_sample_is_joined_to_the_floor() {
        let mut d = floor(8, |_, _| 0.0);
        let all = total(&d);
        let at = Spot { pos: [500.0, 470.0, 0.0], rot: [0.0, 0.0, 0.5], ..Default::default() };
        assert!(ramp().press(&mut d, &at, true, &Slack::default()).unwrap());
        assert!((total(&d) - all).abs() < 4.0, "дыр и нахлёстов нет: {} и {all}", total(&d));
        let mine: Vec<usize> = (0..d.faces.len()).filter(|f| d.faces[*f].flags & flag::PREFERRED != 0).collect();
        assert!(!mine.is_empty() && d.faces.iter().all(|f| f.flags & trim::NEW == 0));
        // С нижнего края на пандус можно взойти: у него и у пола общая сторона.
        assert_eq!(d.connected(&mine).len(), d.faces.len(), "низ пандуса связан с полом");
        // Второй раз на то же место — ничего не портит.
        let n = total(&d);
        assert!(ramp().press(&mut d, &at, true, &Slack::default()).unwrap());
        assert!((total(&d) - n).abs() < 4.0);
    }
    #[test]
    fn a_negative_sample_only_cuts() {
        let mut d = floor(6, |_, _| 0.0);
        let all = total(&d);
        assert!(ramp().press(&mut d, &Spot { pos: [400.0, 400.0, 0.0], ..Default::default() }, false, &Slack::default()).unwrap());
        assert!((all - total(&d) - 20_000.0).abs() < 60.0, "{}", all - total(&d));
        assert!(d.under([400.0, 400.0, 0.0]).is_none());
        // Далеко внизу и на боку.
        assert!(!ramp().press(&mut d, &Spot { pos: [400.0, 400.0, 900.0], ..Default::default() }, false, &Slack::default()).unwrap());
        assert!(ramp().press(&mut d, &Spot { rot: [std::f32::consts::PI, 0.0, 0.0], ..Default::default() }, true, &Slack::default()).is_err());
    }
    #[test]
    fn uneven_ground_pulls_the_edge_of_the_sample() {
        // Пол с уклоном: край ровного помоста садится на него.
        let mut d = floor(6, |x, _| x * 0.05);
        let flat = Mold { verts: vec![[-100.0, -100.0, 20.0], [100.0, -100.0, 20.0], [100.0, 100.0, 20.0], [-100.0, 100.0, 20.0]], faces: vec![([0, 1, 2], flag::FOUND | flag::PREFERRED, 0), ([0, 2, 3], flag::FOUND | flag::PREFERRED, 0)] };
        assert!(flat.press(&mut d, &Spot { pos: [384.0, 384.0, 0.0], ..Default::default() }, true, &Slack::default()).unwrap());
        let mine: Vec<usize> = (0..d.faces.len()).filter(|f| d.faces[*f].flags & flag::PREFERRED != 0).collect();
        assert_eq!(d.connected(&mine).len(), d.faces.len());
        assert!(d.rim().iter().all(|(f, e)| { let c = d.corners(*f); let (a, b) = (c[*e], c[(*e + 1) % 3]); [a, b].iter().all(|p| p[0] < 1.0 || p[0] > 767.0 || p[1] < 1.0 || p[1] > 767.0) }), "щелей внутри нет");
    }
}
