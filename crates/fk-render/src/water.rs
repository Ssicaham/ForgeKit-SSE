//! Шейдер воды игры: цвет, рябь, преломление того, что под водой, отражение неба цветом и солнечный блик.
//!
//! Отражения сцены и глубина не используются: прозрачность одна на всю воду. Скорость ряби взята так:
//! сдвиг текстуры равен скорости ветра из записи, умноженной на время (предположение).
use crate::fxp::{Group, Shader};
use crate::lighting::{rows, Buffers, Fill, Fog, Light};
use fk_core::water::Water;
use fk_model::nif::Transform;

/// Преломление: шейдеру нужна готовая картинка сцены без воды.
pub const REFRACTION: u32 = 8;

/// Номер шейдеров: рябь по координатам самой модели или по месту в мире. Преломление есть, если оно есть в файле игры.
pub fn technique(g: &Group, uv: bool) -> Result<u32, u32> {
    let want = if uv { 2 } else { 0 };
    [want | REFRACTION, want].into_iter().find(|k| g.vs.contains_key(k) && g.ps.contains_key(k)).ok_or(want)
}

/// Место в пространстве предмета → кадр; вектор-столбец справа.
fn screen(world: &Transform, view: &[[f32; 4]; 4]) -> [f32; 16] {
    let m = rows(world);
    let full = |i: usize| if i < 12 { m[i] } else { (i == 15) as u8 as f32 };
    std::array::from_fn(|i| (0..4).map(|j| view[i / 4][j] * full(j * 4 + i % 4)).sum())
}

/// Сдвиг слоя ряби к этому времени.
fn drift(w: &Water, i: usize, time: f32) -> [f32; 2] {
    let (s, c) = w.direction[i].to_radians().sin_cos();
    [c, s].map(|x| (x * w.speed[i] * time).fract())
}

/// `eye` — место камеры, `view` — матрица камеры, стоящей в начале координат.
pub fn vertex_buffers(s: &Shader, w: &Water, uv: bool, world: &Transform, eye: [f32; 3], view: &[[f32; 4]; 4], time: f32, fog: &Fog) -> Buffers {
    let mut f = Fill::new(s, [3, 8, 1]);
    f.set(0, 3, &[eye[0], eye[1], eye[2], 0.0]);
    f.set(1, 8, &fog.params());
    f.set(1, 9, &[fog.near[0], fog.near[1], fog.near[2], 1.0]);
    f.set(1, 10, &[fog.far[0], fog.far[1], fog.far[2], 0.0]);
    let [a, b, c] = [0, 1, 2].map(|i| drift(w, i, time));
    f.set(1, 5, &[a[0], a[1], b[0], b[1]]);
    f.set(1, 6, &[c[0], c[1], 0.0, 0.0]);
    let k = w.scale.map(|x| if x.abs() > 1e-3 { x } else { 1.0 });
    f.set(1, 7, &[k[0], k[1], k[2], 1.0]);
    let m = rows(world);
    let full: [f32; 16] = std::array::from_fn(|i| if i < 12 { m[i] } else { (i == 15) as u8 as f32 });
    f.set(2, 1, &full);
    f.set(2, 2, &full);
    f.set(2, 0, &screen(world, view));
    f.set(2, 4, &[uv as u8 as f32, 0.0, 0.0, 0.0]);
    f.b
}

pub fn pixel_buffers(s: &Shader, w: &Water, light: &Light, world: &Transform, view: &[[f32; 4]; 4], size: (u32, u32)) -> Buffers {
    let mut f = Fill::new(s, [24, 1, 0]);
    f.set(0, 24, &[1.0 / size.0 as f32, 1.0 / size.1 as f32, 0.0, 0.0]);
    // Место в кадре от 0 до w: шейдер сам делит на w и переворачивает верх и низ.
    let p = screen(world, view);
    f.set(2, 0, &std::array::from_fn::<f32, 16, _>(|i| if i < 8 { (p[i] + p[12 + i % 4]) / 2.0 } else { p[i] }));
    let l = light.dir.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    f.set(0, 14, &[light.dir[0] / l, light.dir[1] / l, light.dir[2] / l, 1.0]);
    f.set(0, 15, &[light.color[0], light.color[1], light.color[2], 0.0]);
    // На четвёртое число этой константы умножается вся вода.
    f.set(0, 6, &[0.0, 0.0, 0.0, 1.0]);
    let four = |c: [f32; 3], x: f32| [c[0], c[1], c[2], x];
    // Четвёртые числа цветов — резкость искр и сила блика.
    f.set(1, 1, &four(w.shallow, w.sparkle[0]));
    f.set(1, 2, &four(w.deep, w.sun_strength.max(0.0)));
    f.set(1, 3, &four(w.reflection, 1.0));
    f.set(1, 4, &[w.fresnel, 1.0, w.specular_power, 0.0]);
    f.set(1, 10, &[w.sun_power, w.reflectivity, w.opacity, w.refraction]);
    f.set(1, 11, &[0.0, 0.0, 1.0, 1.0]);
    f.set(1, 12, &[0.0, 0.0, 0.0, 1.0]);
    f.set(1, 19, &[w.noise_falloff, 1.0, w.sparkle[1], 1.0]);
    f.set(1, 20, &[1.0; 4]);
    f.set(1, 23, &four(w.amplitude, 0.0));
    f.b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn water_is_placed_and_flows() {
        // Раскладка как у вершинных шейдеров воды: место камеры, шесть строк материала, четырнадцать — предмета.
        let mut table = vec![0u8; 20];
        for (i, x) in [(0, 32), (2, 16), (4, 48), (5, 12), (6, 16), (7, 20), (9, 4), (10, 8)] {
            table[i] = x;
        }
        let s = Shader { id: 2, vertex: 0, table, sizes: [1, 6, 14], code: 0..0 };
        let w = Water { direction: [0.0, 90.0, 180.0], speed: [0.1, 0.2, 0.0], scale: [100.0, 0.0, 300.0], ..Default::default() };
        let world = Transform { t: [5.0, 6.0, 7.0], s: 2.0, ..Default::default() };
        // Матрица, которая переставляет оси: так видно порядок умножения.
        let view = [[0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let b = vertex_buffers(&s, &w, true, &world, [1.0, 2.0, 3.0], &view, 12.0, &Fog::default());
        assert_eq!(b[0], [1.0, 2.0, 3.0, 0.0]);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(b[1][12], 0.2) && near(b[1][13], 0.0) && near(b[1][15], 0.4), "первый слой течёт по X, второй по Y: {:?}", &b[1][12..20]);
        assert_eq!(b[1][20..24], [100.0, 1.0, 300.0, 1.0], "нулевой размер не делит на ноль");
        assert_eq!(b[2][..4], [2.0, 0.0, 0.0, 5.0]);
        assert_eq!((b[2][32..36].to_vec(), b[2][36..40].to_vec(), b[2][48]), (vec![0.0, 2.0, 0.0, 6.0], vec![2.0, 0.0, 0.0, 5.0], 1.0));
        // Преломление: точка в центре кадра попадает в его середину.
        let mut table = vec![0u8; 64];
        // Номера с настоящего шейдера 0xA.
        (table[2], table[6], table[10], table[19]) = (4, 4, 20, 28);
        let p = pixel_buffers(&Shader { id: 8, vertex: 0, table, sizes: [5, 14, 22], code: 0..0 }, &w, &Light::default(), &Transform::default(), &[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 2.0]], (200, 100));
        let at = |v: [f32; 3]| { let r = |i: usize| p[2][i * 4] * v[0] + p[2][i * 4 + 1] * v[1] + p[2][i * 4 + 2] * v[2] + p[2][i * 4 + 3]; [r(0) / r(3), 1.0 - r(1) / r(3)] };
        assert_eq!((at([0.0; 3]), at([2.0, 2.0, 0.0]), at([-2.0, -2.0, 0.0])), ([0.5, 0.5], [1.0, 0.0], [0.0, 1.0]));
        assert_eq!((p[1][22], p[0][0], p[0][7]), (0.75, 1.0 / 200.0, 1.0));
    }
}
