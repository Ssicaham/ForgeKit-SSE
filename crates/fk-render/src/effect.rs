//! Шейдер эффектов (`BSEffectShaderProperty`): свечение, дым, магия, стёкла.
//!
//! Биты и номера констант сверены с самим файлом шейдеров: какие сочетания в нём есть, такие и выбираются.
use crate::fxp::{Group, Shader};
use crate::lighting::{Buffers, Fill, Fog, Light, rows};
use fk_model::nif::{Effect, Transform};

pub(crate) mod flag {
    pub const COLOR: u32 = 1;
    /// Координаты текстуры и сама текстура.
    pub const TEXTURE: u32 = 1 << 1 | 1 << 6;
    pub const SKINNED: u32 = 1 << 3;
    /// Угасание к краю или к середине; требует нормалей.
    pub const FALLOFF: u32 = 1 << 4 | 1 << 8;
    pub const ADD: u32 = 1 << 10;
    pub const MULTIPLY: u32 = 1 << 11;
    pub const SOFT: u32 = 1 << 18;
    pub const PALETTE_COLOR: u32 = 1 << 19;
    pub const PALETTE_ALPHA: u32 = 1 << 20;
    pub const ALPHA_TEST: u32 = 1 << 23;
}

pub fn has(e: &Effect, bit: u32) -> bool {
    e.flags[(bit / 32) as usize] >> (bit % 32) & 1 != 0
}

/// Номера вершинного и пиксельного шейдеров; `Err` — нужного сочетания в игре нет.
/// Если для костей вершинного шейдера нет, номер вернётся без бита костей: места вершин считает вызывающий.
pub fn technique(g: &Group, e: &Effect, alpha: Option<(u16, u8)>, skinned: bool, palette: bool) -> Result<(u32, u32), u32> {
    let on = |c: bool, f: u32| if c { f } else { 0 };
    let flags = alpha.map_or(0, |a| a.0);
    let (src, dst) = if flags & 1 != 0 { (flags >> 1 & 15, flags >> 5 & 15) } else { (0, 1) };
    // Цвет вершин включён всегда: у форм без него он белый, а сочетаний с ним в игре больше.
    let must = flag::COLOR
        | on(!e.source.is_empty(), flag::TEXTURE)
        | on(has(e, 6), flag::FALLOFF)
        | on(flags & 1 != 0 && dst == 0, flag::ADD)
        | on(src == 4 || src == 1 && dst == 2, flag::MULTIPLY)
        | on(palette && has(e, 4), flag::PALETTE_COLOR)
        | on(palette && has(e, 5), flag::PALETTE_ALPHA);
    let soft = on(has(e, 30), flag::SOFT);
    let test = on(flags & 0x200 != 0, flag::ALPHA_TEST);
    // Мягкие пересечения и порог прозрачности есть не со всеми сочетаниями; без них вид почти тот же.
    for bones in [on(skinned, flag::SKINNED), 0] {
        for extra in [soft | test, soft, test, 0] {
            let all = must | bones | extra;
            let vs = all & !(flag::PALETTE_COLOR | flag::PALETTE_ALPHA | flag::ALPHA_TEST);
            // Кости меняют только места вершин, поэтому у пиксельного шейдера этого бита обычно нет.
            for ps in [all, all & !flag::SKINNED] {
                if g.vs.contains_key(&vs) && g.ps.contains_key(&ps) {
                    return Ok((vs, ps));
                }
            }
        }
    }
    Err(must)
}

pub fn vertex_buffers(s: &Shader, e: &Effect, world: &Transform, fog: &Fog) -> Buffers {
    let mut f = Fill::new(s, [4, 9, 0]);
    // Четвёртое число ближнего цвета — общая яркость: на него умножается весь эффект.
    f.set(0, 4, &fog.params());
    f.set(0, 5, &[fog.near[0], fog.near[1], fog.near[2], 1.0]);
    f.set(0, 6, &fog.far);
    f.set(1, 9, &[e.uv_offset[0], e.uv_offset[1], e.uv_scale[0], e.uv_scale[1]]);
    f.set(1, 8, &[e.soft_depth.max(1.0), 0.0, 0.0, 0.0]);
    f.set(1, 7, &e.falloff);
    f.set(2, 0, &rows(world));
    f.set(2, 1, &rows(world));
    f.b
}

pub fn pixel_buffers(s: &Shader, e: &Effect, light: &Light, cut: f32) -> Buffers {
    let mut f = Fill::new(s, [13, 15, 4]);
    // Глубины сцены пока нет: такая камера делает мягкие края всегда полностью видимыми.
    f.set(0, 13, &[0.0, 1e-6, 0.0, 0.0]);
    let c = e.color;
    // С палитрой яркость применяется после неё, поэтому цвет передаётся как есть.
    let k = if has(e, 4) { 1.0 } else { e.color_mult };
    f.set(1, 15, &[c[0] * k, c[1] * k, c[2] * k, c[3]]);
    f.set(1, 16, &[e.color_mult, 0.0, 0.0, 0.0]);
    f.set(1, 17, &[e.lighting as f32 / 255.0, 1.0, 0.0, 0.0]);
    // Насколько сцена освещена: доля этого света задана самим материалом.
    let l: [f32; 3] = std::array::from_fn(|i| light.color[i] * 0.6 + light.ambient[i][3]);
    f.set(2, 0, &[l[0], l[1], l[2], 1.0]);
    f.set(2, 1, &[cut, 0.0, 0.0, 0.0]);
    f.set(2, 11, &[light.color[0], light.color[1], light.color[2], 0.0]);
    f.b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_shaders_that_exist_are_chosen() {
        let s = |id| (id, Shader { id, vertex: 0, table: vec![], sizes: [0; 3], code: 0..0 });
        let g = Group { vs: [0x43, 0x40043, 0x443, 0x153, 0x4b, 0x44b].map(s).into(), ps: [0x43, 0x40043, 0x443, 0x153, 0x80043, 0x800043, 0x4b].map(s).into() };
        let e = |a: u32, b: u32| Effect { flags: [a, b], source: "x.dds".into(), ..Default::default() };
        let pick = |e: &Effect, a, sk, p| technique(&g, e, a, sk, p);
        assert_eq!(pick(&e(0, 0), None, false, false), Ok((0x43, 0x43)));
        // Мягкий край есть у обычного, но не у складывающегося: там он молча опускается.
        assert_eq!(pick(&e(1 << 30, 0), None, false, false), Ok((0x40043, 0x40043)));
        assert_eq!(pick(&e(1 << 30, 0), Some((0x100D, 0)), false, false), Ok((0x443, 0x443)));
        assert_eq!(pick(&e(1 << 6, 0), None, false, false), Ok((0x153, 0x153)));
        // Палитра и порог прозрачности различаются только в пиксельном шейдере.
        assert_eq!(pick(&e(1 << 4, 0), None, false, true), Ok((0x43, 0x80043)));
        assert_eq!(pick(&e(1 << 4, 0), None, false, false), Ok((0x43, 0x43)), "без файла палитры она не нужна");
        assert_eq!(pick(&e(0, 0), Some((0x200, 9)), false, false), Ok((0x43, 0x800043)));
        assert_eq!(pick(&e(0, 0), None, true, false), Ok((0x4b, 0x4b)));
        // Пиксельного шейдера с костями нет — подходит обычный; нет и вершинного — остаётся вариант без костей.
        assert_eq!(pick(&e(0, 0), Some((0x100D, 0)), true, false), Ok((0x44b, 0x443)));
        assert_eq!(pick(&e(1 << 6, 0), None, true, false), Ok((0x153, 0x153)));
        assert_eq!(pick(&e(1 << 6, 0), Some((0x100D, 0)), true, false), Err(0x553));
    }    #[test]
    fn brightness_reaches_the_shader() {
        // Раскладка констант как у вершинного шейдера 0x43 из файла игры.
        let mut table = vec![0u8; 20];
        (table[5], table[6], table[8], table[7]) = (4, 8, 4, 8);
        let s = Shader { id: 0x43, vertex: 0, table, sizes: [12, 12, 0], code: 0..0 };
        let b = vertex_buffers(&s, &Effect::default(), &Transform::default(), &Fog::default());
        assert_eq!(b[0][..8], [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }
}
