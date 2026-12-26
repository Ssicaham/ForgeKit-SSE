//! Сетка дальней земли в файл `.obj` и обратно: её можно поправить в Blender. В CK это «Export Terrain Mesh» и «Re-Import
//! Terrain Mesh».
use crate::lodland::{Lump, Lumps, Tile, WIDE};
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fmt::Write;

/// Единицы — игровые, начало — юго-западный угол плитки, Z вверх.
pub fn write(t: Tile, world: &str, l: &Lumps) -> String {
    let mut o = format!("# ForgeKit terrain LOD: {} (level {}, cell {}, {})\n# Z up, units of the game, origin at the south-west corner\n", t.name(world), t.level, t.x, t.y);
    let mut first = 1;
    for (name, m) in std::iter::once(("land".to_string(), &l.land)).chain(l.water.iter().enumerate().map(|(i, w)| (format!("water{i}"), w))) {
        let _ = writeln!(o, "o {name}");
        for p in &m.v { let p = p.map(|x| x * t.level as f32); let _ = writeln!(o, "v {} {} {}", p[0], p[1], p[2]); }
        for f in &m.tris { let f = f.map(|i| i as usize + first); let _ = writeln!(o, "f {} {} {}", f[0], f[1], f[2]); }
        first += m.v.len();
    }
    o
}
/// Прочитать сетку плитки. Части, чьё имя начинается с `water`, — вода, остальное — земля.
pub fn read(t: Tile, text: &str) -> Result<Lumps> {
    let side = WIDE * t.level as f32;
    let mut all: Vec<[f32; 3]> = vec![];
    let mut parts: Vec<(bool, HashMap<usize, u16>, Lump)> = vec![(false, HashMap::new(), Lump::default())];
    for (n, line) in text.lines().enumerate() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("v") => {
                let v: Vec<f32> = w.take(3).filter_map(|x| x.parse().ok()).filter(|x: &f32| x.is_finite()).collect();
                let [x, y, z] = v[..] else { bail!(tf!("строка {}: у точки нужны три числа", n + 1)) };
                ensure!((-1.0..=side + 1.0).contains(&x) && (-1.0..=side + 1.0).contains(&y), tf!("строка {}: точка вне плитки. Плитка — от 0 до {side} по X и Y, вверх смотрит Z", n + 1));
                // Край плитки должен лечь ровно на границу: по нему стыкуются соседи.
                let snap = |x: f32| if x < 1.0 { 0.0 } else if x > side - 1.0 { side } else { x };
                all.push([snap(x), snap(y), z].map(|x| x / t.level as f32));
            }
            Some("o" | "g") => {
                let wet = w.next().unwrap_or("").to_lowercase().starts_with("water");
                parts.push((wet, HashMap::new(), Lump::default()));
            }
            Some("f") => {
                let ids: Vec<usize> = w.map(|x| {
                    let i: i64 = x.split('/').next().unwrap_or("").parse().with_context(|| tf!("строка {}: номер точки не читается", n + 1))?;
                    let i = if i < 0 { all.len() as i64 + i } else { i - 1 };
                    ensure!((0..all.len() as i64).contains(&i), tf!("строка {}: точки {} нет", n + 1, i + 1));
                    Ok(i as usize)
                }).collect::<Result<_>>()?;
                ensure!(ids.len() > 2, tf!("строка {}: у грани меньше трёх точек", n + 1));
                let (_, map, m) = parts.last_mut().unwrap();
                let v: Vec<u16> = ids.iter().map(|i| {
                    if let Some(x) = map.get(i) { return Ok(*x) }
                    ensure!(m.v.len() < 65_000, t!("в одной части больше 65 000 точек"));
                    m.v.push(all[*i]);
                    map.insert(*i, m.v.len() as u16 - 1);
                    Ok(m.v.len() as u16 - 1)
                }).collect::<Result<_>>()?;
                for i in 1..v.len() - 1 {
                    let f = [v[0], v[i], v[i + 1]];
                    let c = f.map(|i| m.v[i as usize]);
                    let a = (c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[1][1] - c[0][1]) * (c[2][0] - c[0][0]);
                    // Земля и вода смотрят вверх, как бы программа ни записала обход. Стенки не нужны: юбку ForgeKit делает сам.
                    if a.abs() < 1e-4 { continue }
                    m.tris.push(if a > 0.0 { f } else { [f[0], f[2], f[1]] });
                }
            }
            _ => {}
        }
    }
    let mut o = Lumps::default();
    for (wet, _, m) in parts {
        if m.tris.is_empty() { continue }
        if wet { o.water.push(m) } else {
            let n = o.land.v.len();
            ensure!(n + m.v.len() < 65_000 && o.land.tris.len() + m.tris.len() < 60_000, t!("сетка земли слишком большая: не больше 65 000 точек и 60 000 треугольников"));
            o.land.v.extend(m.v);
            o.land.tris.extend(m.tris.into_iter().map(|f| f.map(|i| i + n as u16)));
        }
    }
    ensure!(!o.land.tris.is_empty(), t!("в файле нет земли"));
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tile_goes_to_a_file_and_back() {
        let t = Tile { level: 8, x: 0, y: 8 };
        let land = Lump { v: vec![[0.0, 0.0, 1.0], [4096.0, 0.0, 2.0], [4096.0, 4096.0, 3.5], [0.0, 4096.0, 4.0]], tris: vec![[0, 1, 2], [0, 2, 3]] };
        let l = Lumps { water: vec![Lump { v: land.v.iter().map(|p| [p[0], p[1], 9.0]).collect(), tris: land.tris.clone() }], land };
        assert_eq!(read(t, &write(t, "MyWorld", &l)).unwrap(), l);
    }
    #[test]
    fn other_programs_write_it_their_own_way() {
        let t = Tile { level: 4, x: 0, y: 0 };
        // Четырёхугольник, обход в другую сторону, координаты текстур, номера с конца, край с погрешностью.
        let l = read(t, "mtllib a.mtl\no land.001\nv 0.4 0 10\nv 16383.7 0 10\nv 16384 16384 10\nv 0 16384 10\nvt 0 0\ns off\nf 4/1/1 3/1/1 2/1/1 1/1/1\no Water_plane\nv 0 0 50\nv 100 0 50\nv 0 100 50\nf -3 -2 -1\n").unwrap();
        assert_eq!((l.land.v.len(), l.land.tris.len(), l.water.len()), (4, 2, 1));
        assert!(l.land.v.iter().all(|p| [0.0, 4096.0].contains(&p[0]) && [0.0, 4096.0].contains(&p[1]) && p[2] == 2.5), "{:?}", l.land.v);
        for f in &l.land.tris { let c = f.map(|i| l.land.v[i as usize]); assert!((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[1][1] - c[0][1]) * (c[2][0] - c[0][0]) > 0.0) }
        for bad in ["v 1 2\n", "v 0 0 0\nf 1 2 3\n", "v 20000 0 0\n", "o land\n", "v 0 0 0\nv 1 0 0\nf 1 2\n"] { assert!(read(t, bad).is_err(), "{bad}") }
    }
}
