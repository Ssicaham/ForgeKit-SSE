//! Сошёлся ли разбор с размерами блоков и осмысленна ли геометрия: `scan <папка с моделями>`.
use fk_model::{nif::{Block, Nif}, scene::{Material, Scene}};
use std::collections::BTreeMap;
fn main() {
    let mut dirs = vec![std::path::PathBuf::from(std::env::args().nth(1).unwrap())];
    let (mut files, mut known, mut other, mut bad) = (0, 0, 0, BTreeMap::<String, (usize, String)>::new());
    let (mut meshes, mut skinned, mut verts, mut tris, mut normals, mut long, mut turn, mut sum) = (0, 0, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut weights, mut heavy) = (0usize, 0usize);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) {
                files += 1;
                let mut note = |k: String| bad.entry(k).or_insert((0, p.display().to_string())).0 += 1;
                match Nif::read(&std::fs::read(&p).unwrap()) {
                    Ok(n) => {
                        n.blocks.iter().for_each(|b| if matches!(b, Block::Other) { other += 1 } else { known += 1 });
                        n.unread.iter().for_each(|(i, k)| note(format!("{} bs{}: лишних байт {k}", n.kinds[*i], n.bs)));
                        let s = Scene::new(&n);
                        s.notes.iter().for_each(|x| note(format!("bs{} {}", n.bs, x.split('»').next_back().unwrap())));
                        for m in &s.meshes {
                            meshes += 1;
                            verts += m.verts.pos.len();
                            tris += m.tris.len();
                            skinned += !m.verts.skin.is_empty() as usize;
                            if let Material::Lighting { textures, .. } = &m.material { if textures.first().is_none_or(|t| t.is_empty()) { note("нет цветной текстуры".into()) } }
                            let v = &m.verts;
                            for x in &v.normal { normals += 1; let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt(); long += !(0.9..1.1).contains(&l) as usize; }
                            for x in &v.skin { weights += 1; heavy += !(0.98..1.02).contains(&x.0.iter().sum::<f32>()) as usize; }
                            // Нормали должны смотреть туда же, куда обход треугольника.
                            if v.normal.len() == v.pos.len() {
                                for t in &m.tris {
                                    let [a, b, c] = t.map(|i| v.pos[i as usize]);
                                    let (u, w): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
                                    let f = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                                    let q = v.normal[t[0] as usize];
                                    sum += 1;
                                    turn += (f[0] * q[0] + f[1] * q[1] + f[2] * q[2] >= 0.0) as usize;
                                }
                            }
                        }
                    }
                    Err(e) => note(format!("{e:#}")),
                }
            }
        }
    }
    println!("моделей {files}, блоков разобрано {known}, пропущено {other}");
    println!("форм {meshes} (с костями {skinned}), вершин {verts}, треугольников {tris}; нормалей {normals}, не единичных {long}; обход совпал с нормалью {turn} из {sum}; весов {weights}, сумма не 1: {heavy}");
    for (k, (n, p)) in bad.iter().take(30) {
        println!("{n:>6} × {k}  {p}");
    }
}
