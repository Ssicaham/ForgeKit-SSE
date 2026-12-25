//! Линии и грани поверх сцены: рамки выбранного, стрелки, связи, объёмы, радиусы.
use fk_model::nif::Transform;

type V3 = [f32; 3];
type Color = [f32; 4];
pub type Line = ([V3; 2], Color);
pub type Face = ([V3; 3], Color);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strokes {
    /// Скрываются за предметами.
    pub lines: Vec<Line>,
    pub faces: Vec<Face>,
    /// Видны сквозь всё.
    pub top_lines: Vec<Line>,
    pub top_faces: Vec<Face>,
}

/// Большой рисунок, который редко меняется: навмеш, сетка земли. Остаётся в видеопамяти, пока не заменят другим.
#[derive(Clone, Debug, Default)]
pub struct Sheet(pub std::sync::Arc<Strokes>);
impl PartialEq for Sheet {
    fn eq(&self, o: &Sheet) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &o.0)
    }
}

/// Рёбра ящика по его углам: биты номера угла — стороны X, Y, Z.
const EDGES: [[usize; 2]; 12] = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
const SIDES: [[usize; 4]; 6] = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];

/// Углы ящика с половинами сторон `half`.
pub fn corners(at: &Transform, half: V3) -> [V3; 8] {
    std::array::from_fn(|i| at.point(std::array::from_fn(|k| if i >> k & 1 == 0 { -half[k] } else { half[k] })))
}
pub fn edges(c: &[V3; 8], color: Color) -> impl Iterator<Item = Line> + '_ {
    EDGES.iter().map(move |e| ([c[e[0]], c[e[1]]], color))
}
pub fn sides(c: &[V3; 8], color: Color) -> impl Iterator<Item = Face> + '_ {
    SIDES.iter().flat_map(move |s| [([c[s[0]], c[s[1]], c[s[2]]], color), ([c[s[0]], c[s[2]], c[s[3]]], color)])
}
/// Окружность в плоскости двух осей.
pub fn circle(center: V3, a: V3, b: V3, radius: f32, color: Color) -> impl Iterator<Item = Line> {
    const N: usize = 48;
    let at = move |i: usize| {
        let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
        std::array::from_fn(|k| center[k] + (a[k] * c + b[k] * s) * radius)
    };
    (0..N).map(move |i| ([at(i), at(i + 1)], color))
}
/// Три окружности: шар.
pub fn ball(center: V3, radius: f32, color: Color) -> impl Iterator<Item = Line> {
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    circle(center, x, y, radius, color).chain(circle(center, y, z, radius, color)).chain(circle(center, x, z, radius, color))
}
/// Толстый стержень с наконечником: ручка сдвига (`tip` — конус) или масштаба (кубик).
pub fn arrow(from: V3, dir: V3, side: V3, long: f32, thick: f32, cone: bool, color: Color) -> Vec<Face> {
    let up = [dir[1] * side[2] - dir[2] * side[1], dir[2] * side[0] - dir[0] * side[2], dir[0] * side[1] - dir[1] * side[0]];
    let p = |l: f32, a: f32, b: f32| -> V3 { std::array::from_fn(|k| from[k] + dir[k] * l + side[k] * a + up[k] * b) };
    let mut out = vec![];
    let mut tube = |l0: f32, r0: f32, l1: f32, r1: f32| {
        const N: usize = 10;
        for i in 0..N {
            let [(s0, c0), (s1, c1)] = [i, i + 1].map(|i| (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos());
            let (a, b, c, d) = (p(l0, c0 * r0, s0 * r0), p(l0, c1 * r0, s1 * r0), p(l1, c0 * r1, s0 * r1), p(l1, c1 * r1, s1 * r1));
            // Грани чуть темнее с одной стороны: так видна круглая форма.
            let k = 0.75 + 0.25 * c0;
            let color = [color[0] * k, color[1] * k, color[2] * k, color[3]];
            out.extend([([a, b, d], color), ([a, d, c], color), ([a, b, p(l0, 0.0, 0.0)], color)]);
        }
    };
    let head = long * 0.2;
    tube(0.0, thick, long - head, thick);
    if cone { tube(long - head, thick * 3.0, long, 0.0) } else { tube(long - head, thick * 2.5, long, thick * 2.5); tube(long, thick * 2.5, long, 0.0) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boxes_and_circles_have_the_right_size() {
        let at = Transform { t: [10.0, 0.0, 0.0], s: 2.0, ..Default::default() };
        let c = corners(&at, [1.0, 2.0, 3.0]);
        assert_eq!((c[0], c[7]), ([8.0, -4.0, -6.0], [12.0, 4.0, 6.0]));
        // Каждое ребро идёт вдоль одной оси.
        assert!(edges(&c, [1.0; 4]).all(|(l, _)| (0..3).filter(|k| l[0][*k] != l[1][*k]).count() == 1));
        let area: f32 = sides(&c, [1.0; 4]).map(|([a, b, c], _)| {
            let (u, v): (V3, V3) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
            (0..3).map(|i| (u[(i + 1) % 3] * v[(i + 2) % 3] - u[(i + 2) % 3] * v[(i + 1) % 3]).powi(2)).sum::<f32>().sqrt() / 2.0
        }).sum();
        assert_eq!(area, 2.0 * (4.0 * 8.0 + 8.0 * 12.0 + 4.0 * 12.0));
        assert!(ball([5.0, 5.0, 5.0], 3.0, [1.0; 4]).all(|(l, _)| ((0..3).map(|k| (l[0][k] - 5.0).powi(2)).sum::<f32>().sqrt() - 3.0).abs() < 1e-4));
        let a = arrow([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 10.0, 0.5, true, [1.0; 4]);
        assert!(a.iter().flat_map(|f| f.0).all(|p| (-1e-3..=10.001).contains(&p[0]) && p[1].abs() <= 1.51 && p[2].abs() <= 1.51));
    }
}
