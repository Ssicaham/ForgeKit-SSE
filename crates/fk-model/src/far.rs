//! Дальние деревья: списки видов (`.lst`) и мест (`.btt`). Устройство выведено по файлам игры: у 385 файлов из 391
//! длина сходится до байта, у остальных в конце лишнее, которое пропускается.
fn u(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()))
}
fn f(b: &[u8], o: usize) -> Option<f32> {
    u(b, o).map(f32::from_bits)
}
/// Вид дерева: размер в единицах мира и место в общей текстуре.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub size: [f32; 2],
    pub from: [f32; 2],
    pub to: [f32; 2],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tree {
    pub kind: u32,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
    /// Номер размещённого дерева.
    pub form: u32,
}
pub fn kinds(b: &[u8]) -> std::collections::HashMap<u32, Kind> {
    (0..u(b, 0).unwrap_or(0) as usize).map_while(|i| {
        let o = 4 + i * 32;
        let v = |k: usize| f(b, o + 4 + k * 4);
        Some((u(b, o)?, Kind { size: [v(0)?, v(1)?], from: [v(2)?, v(3)?], to: [v(4)?, v(5)?] }))
    }).collect()
}
pub fn trees(b: &[u8]) -> Vec<Tree> {
    let mut out = vec![];
    let mut o = 4;
    for _ in 0..u(b, 0).unwrap_or(0) {
        let (Some(kind), Some(n)) = (u(b, o), u(b, o + 4)) else { break };
        o += 8;
        for _ in 0..n {
            let v = |k: usize| f(b, o + k * 4);
            let (Some(x), Some(y), Some(z), Some(yaw), Some(scale)) = (v(0), v(1), v(2), v(3), v(4)) else { return out };
            if [x, y, z, yaw, scale].iter().all(|v| v.is_finite() && v.abs() < 1e7) {
                out.push(Tree { kind, pos: [x, y, z], yaw, scale, form: u(b, o + 20).unwrap_or(0) });
            }
            o += 32;
        }
    }
    out
}
/// Записать список видов: номер — место в списке.
pub fn write_kinds(k: &[Kind]) -> Vec<u8> {
    let mut o = (k.len() as u32).to_le_bytes().to_vec();
    for (i, k) in k.iter().enumerate() {
        o.extend((i as u32).to_le_bytes());
        k.size.iter().chain(&k.from).chain(&k.to).for_each(|v| o.extend(v.to_le_bytes()));
        o.extend([0; 4]);
    }
    o
}
/// Записать плитку деревьев.
pub fn write_trees(t: &[Tree]) -> Vec<u8> {
    let mut by: std::collections::BTreeMap<u32, Vec<&Tree>> = Default::default();
    t.iter().for_each(|t| by.entry(t.kind).or_default().push(t));
    let mut o = (by.len() as u32).to_le_bytes().to_vec();
    for (k, v) in by {
        o.extend(k.to_le_bytes());
        o.extend((v.len() as u32).to_le_bytes());
        for t in v {
            [t.pos[0], t.pos[1], t.pos[2], t.yaw, t.scale].iter().for_each(|v| o.extend(v.to_le_bytes()));
            o.extend(t.form.to_le_bytes());
            o.extend([0; 8]);
        }
    }
    o
}
type Vert = ([f32; 3], [f32; 2], [f32; 4]);
/// Две скрещённые картинки на каждое дерево.
pub fn crossed(all: &[Tree], kinds: &std::collections::HashMap<u32, Kind>) -> Vec<Vert> {
    let mut v = vec![];
    for t in all {
        let Some(k) = kinds.get(&t.kind) else { continue };
        let (w, h) = (k.size[0] * t.scale / 2.0, k.size[1] * t.scale);
        for turn in [0.0, std::f32::consts::FRAC_PI_2] {
            let (s, c) = (t.yaw + turn).sin_cos();
            let p = |x: f32, z: f32| -> Vert {
                ([t.pos[0] + c * w * x, t.pos[1] + s * w * x, t.pos[2] + h * z], [k.from[0] + (k.to[0] - k.from[0]) * (x + 1.0) / 2.0, k.to[1] + (k.from[1] - k.to[1]) * z], [1.0, 1.0, 1.0, 0.0])
            };
            let q = [p(-1.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(-1.0, 1.0)];
            v.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trees_are_read_and_stand_on_the_ground() {
        let put = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let lst = [1u32.to_le_bytes().to_vec(), 7u32.to_le_bytes().to_vec(), put(&[100.0, 300.0, 0.5, 0.25, 0.75, 0.5, 0.0])].concat();
        let mut btt = [1u32.to_le_bytes().to_vec(), 7u32.to_le_bytes().to_vec(), 2u32.to_le_bytes().to_vec(), put(&[10.0, 20.0, 30.0, 0.0, 2.0, 0.0, 0.0, 0.0]), put(&[1.0, 2.0, 3.0, 1.0, 1.0, 0.0, 0.0, 0.0])].concat();
        let (k, t) = (kinds(&lst), trees(&btt));
        assert_eq!((t.len(), t[0].pos, k[&7].size), (2, [10.0, 20.0, 30.0], [100.0, 300.0]));
        let v = crossed(&t[..1], &k);
        assert_eq!((v.len(), v[0].0, v[2].0, v[0].1, v[2].1), (12, [-90.0, 20.0, 30.0], [110.0, 20.0, 630.0], [0.5, 0.5], [0.75, 0.25]));
        assert_eq!((write_trees(&t).len(), trees(&write_trees(&t))), (btt.len(), t.clone()));
        assert_eq!(write_kinds(&[k[&7]])[8..], lst[8..]);
        btt.truncate(60);
        assert_eq!(trees(&btt).len(), 1, "обрезанный файл читается до обрыва");
    }
}
