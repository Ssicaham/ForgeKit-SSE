//! Укрытия: вдоль каких сторон навмеша стоит стена и насколько она высока.
//!
//! Что значат биты, взято из навмешей игры: высота стены, делённая на 16 (от 4 до 15); 2 — обрыв; два следующих бита —
//! из-за какого края можно выглянуть. Место есть только для двух сторон треугольника.
use crate::nav::{Draft, Face};
use rustc_hash::FxHashMap;

type V3 = [f32; 3];
/// Стоит, когда у треугольника есть хоть одно укрытие: так у всех таких треугольников игры.
pub const ANY: u16 = 0x4000;
/// Ниже этого за стеной не спрятаться.
pub const LEAST: u16 = 4;
pub const LEDGE: u16 = 2;
/// Можно выглянуть за конец стороны и за её начало.
pub const PAST_END: u16 = 1;
pub const PAST_START: u16 = 2;

/// Высота и бока укрытия у стороны; у третьей стороны места в записи нет.
pub fn get(f: &Face, e: usize) -> (u16, u16) {
    if e > 1 { (0, 0) } else { let b = f.cover >> (e * 6); (b & 0xF, b >> 4 & 3) }
}
fn put(f: &mut Face, e: usize, high: u16, sides: u16) {
    let at = e as u32 * 6;
    let b = if high > 0 { high.min(15) | (sides & 3) << 4 } else { 0 };
    f.cover = f.cover & !(0x3F << at) | b << at;
    f.cover = if f.cover & 0xFFF != 0 { f.cover | ANY } else { 0 };
}
/// Записать укрытие. Сторону, для которой нет места, ставит на место свободной. `false` — заняты обе.
pub fn set(f: &mut Face, e: usize, high: u16, sides: u16) -> bool {
    if e < 2 {
        put(f, e, high, sides);
        return true;
    }
    if high == 0 {
        return true;
    }
    let [a, b] = [get(f, 0), get(f, 1)];
    if a.0 > 0 && b.0 > 0 {
        return false;
    }
    f.cover = 0;
    if b.0 == 0 {
        // Третья сторона становится первой, первая — второй.
        f.v.rotate_right(1);
        f.out.rotate_right(1);
        put(f, 1, a.0, a.1);
        put(f, 0, high, sides);
    } else {
        f.v.rotate_left(1);
        f.out.rotate_left(1);
        put(f, 0, b.0, b.1);
        put(f, 1, high, sides);
    }
    true
}

/// Что считать укрытием. Размеры подобраны по 40 980 треугольникам игры, как и сами правила: стена меряется в трёх
/// местах у середины стороны; потолок ниже 240 единиц заменяет стену; обрыв виден лучом, наклонённым вниз; а выглянуть
/// можно там, где сам край навмеша огибает угол.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// Стена не дальше этого от края навмеша.
    pub reach: f32,
    /// Стороны короче не проверяются.
    pub short: f32,
    /// Насколько отступить от края внутрь: навмеш местами заходит за стену.
    pub back: f32,
    /// Как далеко от середины стороны мерить.
    pub spread: f32,
    /// На сколько градусов край должен повернуть вокруг стены, чтобы из-за неё можно было выглянуть.
    pub corner: f32,
}
impl Default for Rules {
    fn default() -> Rules {
        Rules { reach: 96.0, short: 48.0, back: 16.0, spread: 40.0, corner: 50.0 }
    }
}
/// Луч: откуда, куда и не дальше чего. Возвращает расстояние до преграды.
pub type Probe<'a> = dyn Fn(V3, V3, f32) -> Option<f32> + Sync + 'a;

/// Что вдоль стороны от `a` к `b`, когда навмеш слева от неё: высота стены от 4 до 15, [`LEDGE`] или 0.
pub fn measure(p: &Probe, a: V3, b: V3, r: &Rules) -> u16 {
    let long = (b[0] - a[0]).hypot(b[1] - a[1]);
    if long < r.short {
        return 0;
    }
    let out = [(b[1] - a[1]) / long, -(b[0] - a[0]) / long, 0.0];
    let side = (1.0f32 / 3.0).min(r.spread / long);
    let spots = [0.5 - side, 0.5, 0.5 + side];
    // Точка над стороной: доля её длины, отступ внутрь, высота.
    let at = |k: f32, back: f32, z: f32| -> V3 { [a[0] + (b[0] - a[0]) * k - out[0] * back, a[1] + (b[1] - a[1]) * k - out[1] * back, a[2] + (b[2] - a[2]) * k + z] };
    let wall = |k: f32, z: f32| p(at(k, r.back, z), out, r.reach + r.back).is_some();
    let high = |k: f32| {
        // Стена до потолка закрывает целиком, какой бы низкой ни была: выше него луч ушёл бы в пустоту за моделью.
        const KNEE: f32 = 24.0;
        let roof = p(at(k, r.back, KNEE), [0.0, 0.0, 1.0], 240.0).map_or(f32::MAX, |x| x + KNEE);
        // Стена должна стоять сплошь от пояса вниз: из-под столешницы не отстреливаются.
        (2..=15).take_while(|h| { let z = *h as f32 * 16.0 + 0.5; z > roof || wall(k, z) }).last().unwrap_or(0)
    };
    let low = spots.map(high).into_iter().min().unwrap_or(0);
    if low >= LEAST {
        return low;
    }
    // Обрыв: с высоты 64 вперёд и вниз (4 к 3) на 576 единиц нет ни земли, ни стен.
    let drop = |k: f32| !wall(k, 32.5) && p(at(k, 0.0, 64.0), [out[0] * 0.8, out[1] * 0.8, -0.6], 576.0).is_none();
    if spots.into_iter().all(drop) { LEDGE } else { 0 }
}
/// Найти укрытия и обрывы по всему краю навмеша. Прежние на краю заменяются. Возвращает, сколько сторон стало тем и другим.
pub fn find(d: &mut Draft, p: &Probe, r: &Rules) -> (usize, usize) {
    let mut rim: Vec<Vec<usize>> = vec![vec![]; d.faces.len()];
    // Какая сторона края приходит в точку и какая уходит из неё.
    let (mut from, mut to) = (FxHashMap::default(), FxHashMap::default());
    for (f, e) in d.rim().into_iter().filter(|(f, e)| d.faces[*f].out[*e].is_none()) {
        rim[f].push(e);
        let v = &d.faces[f].v;
        let (a, b) = (v[e], v[(e + 1) % 3]);
        from.insert(a, b);
        to.insert(b, a);
    }
    let way = |a: u16, b: u16| { let (p, q) = (d.verts[a as usize], d.verts[b as usize]); [q[0] - p[0], q[1] - p[1]] };
    // Край поворачивает направо — навмеш обходит стену, и за ней можно встать боком.
    let around = |u: [f32; 2], v: [f32; 2]| (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).to_degrees() <= -r.corner;
    let mut all = vec![];
    for (f, edges) in rim.iter().enumerate().filter(|x| !x.1.is_empty()) {
        let c = d.corners(f);
        let v = d.faces[f].v;
        let mut got: Vec<(bool, f32, u16, u16, u16, u16)> = edges.iter().filter_map(|&e| {
            let (a, b) = (e, (e + 1) % 3);
            let high = measure(p, c[a], c[b], r);
            if high == 0 { return None }
            let here = way(v[a], v[b]);
            let end = from.get(&v[b]).is_some_and(|n| around(here, way(v[b], *n)));
            let start = to.get(&v[a]).is_some_and(|n| around(way(*n, v[a]), here));
            Some((high == LEDGE, here[0].hypot(here[1]), v[a], v[b], high, if end { PAST_END } else { 0 } | if start { PAST_START } else { 0 }))
        }).collect();
        // Места два: сначала стены, потом обрывы, и те и другие — от длинных к коротким.
        got.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        all.push((f, got));
    }
    let mut n = (0, 0);
    for (f, got) in all {
        let x = &mut d.faces[f];
        rim[f].iter().filter(|e| **e < 2).for_each(|e| put(x, *e, 0, 0));
        for (ledge, _, a, b, high, sides) in got.into_iter().take(2) {
            // После поворота треугольника номер стороны другой.
            let e = (0..3).find(|e| (x.v[*e], x.v[(e + 1) % 3]) == (a, b)).unwrap();
            if set(x, e, high, sides) { if ledge { n.1 += 1 } else { n.0 += 1 } }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{Home, Link, Out};
    fn square() -> Draft {
        let mut d = Draft::new(Home::Cell(Some(1)));
        for p in [[0.0, 0.0], [200.0, 0.0], [200.0, 200.0], [0.0, 200.0]] { d.add_vertex([p[0], p[1], 0.0]).unwrap(); }
        d.add_face([0, 1, 2]).unwrap();
        d.add_face([0, 2, 3]).unwrap();
        d
    }
    /// Ровный пол и стена x = 210 высотой `h`, стоящая только при y от `lo` до `hi`.
    fn wall(h: f32, lo: f32, hi: f32) -> impl Fn(V3, V3, f32) -> Option<f32> {
        move |o, d, far| {
            let k = (210.0 - o[0]) / d[0];
            let (y, z) = (o[1] + d[1] * k, o[2] + d[2] * k);
            let floor = (d[2] < 0.0).then(|| -o[2] / d[2]).filter(|k| *k < far);
            floor.or((d[0].abs() > 1e-3 && k > 0.0 && k < far && z < h && y > lo && y < hi).then_some(k))
        }
    }
    #[test]
    fn height_is_measured_along_the_wall() {
        for (h, want) in [(50.0, 0), (66.0, 4), (95.0, 5), (130.0, 8), (900.0, 15)] {
            let mut d = square();
            assert_eq!(find(&mut d, &wall(h, -500.0, 500.0), &Rules::default()), ((want > 0) as usize, 0), "{h}");
            // Сторона 1–2 первого треугольника — единственная у стены; навмеш за её концы не заходит.
            assert_eq!(get(&d.faces[0], 1), (want, 0));
            assert_eq!(d.faces[0].cover & ANY != 0, want > 0);
            assert_eq!(d.faces[1].cover, 0);
        }
        let mut d = square();
        find(&mut d, &wall(900.0, -500.0, 500.0), &Rules::default());
        assert_eq!(find(&mut d, &wall(900.0, 80.0, 500.0), &Rules::default()), (0, 0), "стена не вдоль всей середины");
        assert_eq!(d.faces[0].cover, 0, "прежнее укрытие убрано");
        // Стена кончается у потолка: выше него мерить нечего, укрытие полное.
        let low = wall(170.0, -500.0, 500.0);
        let roof = |o: V3, v: V3, far: f32| if v[2] > 0.9 { Some(170.0 - o[2]).filter(|x| *x > 0.0 && *x < far) } else { low(o, v, far) };
        find(&mut d, &roof, &Rules::default());
        assert_eq!(get(&d.faces[0], 1).0, 15);
    }
    /// Навмеш буквой «Г» огибает угол стены: выглянуть можно только из-за угла.
    #[test]
    fn sides_come_from_the_shape_of_the_navmesh() {
        let mut d = Draft::new(Home::Cell(Some(1)));
        for p in [[0.0, 0.0], [200.0, 0.0], [200.0, 200.0], [0.0, 400.0], [400.0, 200.0], [400.0, 400.0]] { d.add_vertex([p[0], p[1], 0.0]).unwrap(); }
        for f in [[0, 1, 2], [0, 2, 3], [2, 5, 3], [2, 4, 5]] { d.add_face(f).unwrap(); }
        // Стена x = 210 вдоль стороны 1–2 и стена y = 190 вдоль стороны 2–4.
        let hit = |o: V3, v: V3, far: f32| if v[2] != 0.0 { (v[2] < 0.0).then_some(1.0) } else if o[1] < 190.0 && v[0] > 0.9 { Some(210.0 - o[0]).filter(|x| *x > 0.0 && *x < far) } else if o[0] > 210.0 && v[1] < -0.9 { Some(o[1] - 190.0).filter(|x| *x > 0.0 && *x < far) } else { None };
        assert_eq!(find(&mut d, &hit, &Rules::default()), (2, 0));
        let side = |a: u16, b: u16| d.faces.iter().find_map(|f| (0..3).find(|e| (f.v[*e], f.v[(e + 1) % 3]) == (a, b)).map(|e| get(f, e))).unwrap();
        assert_eq!((side(1, 2), side(2, 4)), ((15, PAST_END), (15, PAST_START)));
    }
    #[test]
    fn a_ledge_is_a_side_with_nothing_below() {
        // Пол кончается на x = 200, дальше дно на глубине `deep`.
        let pit = |deep: f32| move |o: V3, v: V3, far: f32| {
            if v[2] >= 0.0 { return None }
            let k = -o[2] / v[2];
            let k = if o[0] + v[0] * k <= 200.5 || v[0] < 0.5 { k } else { (o[2] + deep) / -v[2] };
            (k < far).then_some(k)
        };
        let mut d = square();
        assert_eq!(find(&mut d, &pit(200.0), &Rules::default()), (0, 0));
        assert_eq!(find(&mut d, &pit(300.0), &Rules::default()), (0, 1));
        assert_eq!((get(&d.faces[0], 1).0, d.faces[0].cover & ANY != 0, d.faces[1].cover), (LEDGE, true, 0));
        // Стена у самого обрыва важнее.
        let (rail, hole) = (wall(900.0, -500.0, 500.0), pit(300.0));
        assert_eq!(find(&mut d, &|o, v, far| if v[2] < 0.0 { hole(o, v, far) } else { rail(o, v, far) }, &Rules::default()), (1, 0));
        assert_eq!(get(&d.faces[0], 1).0, 15);
    }
    #[test]
    fn the_third_side_moves_to_a_free_place_with_its_link() {
        let mut d = square();
        let out = Some(Out { kind: 1, mesh: Some(9), tri: 3, own: false });
        d.faces[1].out[1] = out;
        let ends = |f: &Face, e: usize| (f.v[e], f.v[(e + 1) % 3]);
        let f = &mut d.faces[1];
        let (third, second) = (ends(f, 2), ends(f, 1));
        assert!(set(f, 1, 9, 1) && set(f, 2, 7, 2));
        let find = |f: &Face, x| (0..3).find(|e| ends(f, *e) == x).unwrap();
        assert_eq!((get(f, find(f, third)), get(f, find(f, second)), f.out[find(f, second)]), ((7, 2), (9, 1), out));
        let e = (0..3).find(|e| *e == 2).unwrap();
        assert!(!set(f, e, 5, 0), "для третьей места нет");
        let (n, _) = d.finish(7);
        assert_eq!((n.cover.clone(), n.links.clone()), (vec![1], vec![Link { kind: 1, mesh: Some(9), tri: 3 }]));
    }
}
