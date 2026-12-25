//! Как часто навмеш рвётся на узких местах: лестницы, проёмы, мостки в случайных положениях и поворотах.
use fk_core::grow::{grow, Recipe, Terrain};
use fk_core::nav::Home;
use rayon::prelude::*;
type V3 = [f32; 3];

fn block(t: &mut Terrain, lo: V3, hi: V3) {
    let c: Vec<V3> = (0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] })).collect();
    t.add(&c, &[[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
}
/// Два места, между которыми должен быть путь.
fn scene(kind: usize, wide: f32) -> (Terrain, V3, V3) {
    let mut t = Terrain::default();
    let w = wide / 2.0;
    match kind {
        // Лестница: ступень 20 на 24, открытая с боков или со стенами.
        0 | 1 => {
            block(&mut t, [-500.0, -300.0, -20.0], [0.0, 300.0, 0.0]);
            for i in 0..12 { let x = i as f32 * 24.0; block(&mut t, [x, -w, 0.0], [x + 24.0, w, 20.0 * (i + 1) as f32]) }
            block(&mut t, [288.0, -300.0, 220.0], [800.0, 300.0, 240.0]);
            if kind == 1 { for s in [-1.0f32, 1.0] { let (a, b) = (s * w, s * (w + 16.0)); block(&mut t, [0.0, a.min(b), 0.0], [288.0, a.max(b), 500.0]) } }
            (t, [-250.0, 0.0, 0.0], [500.0, 0.0, 240.0])
        }
        // Проём в стене; порог 8.
        2 => {
            block(&mut t, [-500.0, -300.0, -20.0], [500.0, 300.0, 0.0]);
            block(&mut t, [-12.0, -300.0, 0.0], [12.0, -w, 300.0]);
            block(&mut t, [-12.0, w, 0.0], [12.0, 300.0, 300.0]);
            block(&mut t, [-12.0, -w, 0.0], [12.0, w, 8.0]);
            block(&mut t, [-12.0, -w, 140.0], [12.0, w, 300.0]);
            (t, [-250.0, 0.0, 0.0], [250.0, 0.0, 0.0])
        }
        // Мосток над пропастью.
        3 => {
            block(&mut t, [-500.0, -300.0, -20.0], [0.0, 300.0, 0.0]);
            block(&mut t, [0.0, -w, -20.0], [400.0, w, 0.0]);
            block(&mut t, [400.0, -300.0, -20.0], [900.0, 300.0, 0.0]);
            (t, [-250.0, 0.0, 0.0], [650.0, 0.0, 0.0])
        }
        // Крутая лестница под потолком: ступень 32 на 32.
        _ => {
            block(&mut t, [-500.0, -300.0, -20.0], [0.0, 300.0, 0.0]);
            for i in 0..8 { let x = i as f32 * 32.0; block(&mut t, [x, -w, 0.0], [x + 32.0, w, 32.0 * (i + 1) as f32]); block(&mut t, [x, -w, 32.0 * (i + 1) as f32 + 140.0], [x + 32.0, w, 32.0 * (i + 1) as f32 + 160.0]) }
            block(&mut t, [256.0, -300.0, 236.0], [800.0, 300.0, 256.0]);
            (t, [-250.0, 0.0, 0.0], [500.0, 0.0, 256.0])
        }
    }
}
fn main() {
    // Сколько стоит большое подземелье: 90 комнат 900 на 900 с колоннами.
    let mut big = Terrain::default();
    for i in 0..90 { let (x, y) = ((i % 10) as f32 * 2800.0, (i / 10) as f32 * 2800.0); block(&mut big, [x, y, -20.0], [x + 2800.0, y + 2800.0, 0.0]); for k in 0..40 { let (a, b) = (x + (k % 8) as f32 * 340.0 + 90.0, y + (k / 8) as f32 * 540.0 + 90.0); block(&mut big, [a, b, 0.0], [a + 60.0, b + 90.0, 250.0]) } }
    big.seeds.push([20.0, 20.0, 0.0]);
    let x = std::time::Instant::now();
    match grow(&big, &Recipe { cell: 8.0, radius: 16.0, ..Default::default() }, None, Home::Cell(None)) { Ok(g) => println!("28000×25200: треугольников {}, кусков {}, {:.1} с", g.draft.faces.len(), g.parts, x.elapsed().as_secs_f32()), Err(e) => println!("{e:#}, {:.1} с", x.elapsed().as_secs_f32()) }
    let base = Recipe { islands: true, least: 100.0, ..Default::default() };
    let r8 = Recipe { cell: 8.0, radius: 16.0, climb: 36.0, height: 100.0, slope: 50.0, ..base };
    let tries: Vec<(&str, Recipe)> = vec![("как было", base), ("8/16/36/100/50", r8), ("то же, рост 110", Recipe { height: 110.0, ..r8 }), ("то же, ступень 32", Recipe { climb: 32.0, ..r8 })];
    let kinds = ["лестница открытая", "лестница в стенах", "проём", "мосток", "крутая под потолком"];
    print!("{:<34}", "");
    for k in kinds { for w in [64, 80, 96] { print!("{:>6}", w); } print!(" | {k:.10}  "); }
    println!();
    for (n, r) in &tries {
        print!("{n:<34}");
        for k in 0..kinds.len() {
            for wide in [64.0, 80.0, 96.0] {
                let (t, a, b) = scene(k, wide);
                let ok: usize = (0..100).into_par_iter().map(|i| {
                    let (s, c) = (i as f32 * 0.7).sin_cos();
                    let sh = [(i * 37 % 101) as f32 * 0.31, (i * 53 % 97) as f32 * 0.29, (i * 17 % 89) as f32 * 0.13];
                    let turn = |p: V3| [p[0] * c - p[1] * s + sh[0], p[0] * s + p[1] * c + sh[1], p[2] + sh[2]];
                    let t = Terrain { verts: t.verts.iter().map(|p| turn(*p)).collect(), ..t.clone() };
                    let Ok(g) = grow(&t, r, None, Home::Cell(None)) else { return 0 };
                    let (Some(x), Some(y)) = (g.draft.under(turn(a)), g.draft.under(turn(b))) else { return 0 };
                    g.draft.connected(&[x]).binary_search(&y).is_ok() as usize
                }).sum();
                print!("{:>5}%", ok);
            }
            print!(" |             ");
        }
        println!();
    }
}
