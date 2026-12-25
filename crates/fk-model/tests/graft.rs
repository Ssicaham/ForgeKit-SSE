//! Несколько моделей в одной: вид и столкновения частей те же, что у моделей порознь.
#[allow(dead_code)]
mod common;
use fk_model::nif::graft::{join, solid, split, stray, unfit, Part};
use fk_model::nif::raw::Raw;
use fk_model::nif::{Nif, Transform};
use fk_model::scene::{Material, Scene};
use fk_model::solid::Solids;

fn turned(z: f32, t: [f32; 3], s: f32) -> Transform {
    let (sin, cos) = z.sin_cos();
    Transform { t, r: [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]], s }
}
/// Точки форм в общем пространстве и их текстуры.
fn look(b: &[u8], at: &Transform) -> Vec<([f32; 3], usize, Vec<String>)> {
    Scene::new(&Nif::read(b).unwrap()).meshes.iter().filter(|m| !m.at.wire).map(|m| {
        let w = at.then(&m.world);
        let p = m.verts.pos.iter().map(|v| w.point(*v)).fold([0.0; 3], |a: [f32; 3], p| std::array::from_fn(|i| a[i] + p[i] / m.verts.pos.len() as f32));
        (p, m.tris.len(), if let Material::Lighting { textures, .. } = &m.material { textures.clone() } else { vec![] })
    }).collect()
}
fn bodies(b: &[u8], at: &Transform) -> Vec<([f32; 3], usize)> {
    let n = Nif::read(b).unwrap();
    let places = fk_model::scene::walk(&n, &Default::default(), &Default::default(), &Default::default()).0;
    Solids::new(&n, &places).all.iter().map(|s| (at.then(&s.home).t, s.forms.len())).collect()
}
fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= 0.02 + b[i].abs() * 1e-4)
}
fn same(one: &[u8], two: &[u8]) {
    let (a, b) = (Raw::read(one).unwrap(), Raw::read(two).unwrap());
    let (x, y) = (turned(0.7, [100.0, -50.0, 8.0], 1.0), turned(-2.0, [-300.0, 20.0, 0.0], 1.5));
    let r = join("Together", &[Part { model: &a, name: "One".into(), at: x }, Part { model: &b, name: "Two".into(), at: y }, Part { model: &a, name: "Three".into(), at: y }]).unwrap();
    let file = r.write();
    let back = Raw::read(&file).unwrap();
    assert!(back.blocks == r.blocks && back.strings == r.strings && back.roots == r.roots);
    assert_eq!(stray(&r), [0usize; 0]);
    let n = Nif::read(&file).unwrap();
    assert!(n.broken.is_empty() && n.unread.is_empty(), "{:?} {:?}", n.broken, n.unread);
    let want: Vec<_> = [look(one, &x), look(two, &y), look(one, &y)].concat();
    let got = look(&file, &Transform::default());
    assert_eq!(got.len(), want.len());
    // Порядок обхода у общей модели может быть другим.
    let mut left = want.clone();
    for g in &got {
        let i = left.iter().position(|w| near(g.0, w.0) && g.1 == w.1 && g.2 == w.2).unwrap_or_else(|| panic!("лишняя форма {g:?}, ждали {left:?}"));
        left.remove(i);
    }
    let (want, got) = ([bodies(one, &x), bodies(two, &y), bodies(one, &y)].concat(), bodies(&file, &Transform::default()));
    assert_eq!(got.len(), want.len());
    assert!(want.iter().all(|w| got.iter().any(|g| near(g.0, w.0) && g.1 == w.1)));
    // Имена и места частей читаются обратно.
    let s = split(&r);
    assert_eq!(s.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["One", "Two", "Three"]);
    assert!(s.iter().zip([x, y, y]).all(|(s, t)| s.1 == t));
    assert_eq!(solid(&r), solid(&a) || solid(&b));
    let bodies = r.blocks.iter().filter(|b| b.0 == "bhkCollisionObject").count();
    let bsx = u32::from_le_bytes(r.blocks[1].1[4..8].try_into().unwrap());
    assert!(r.blocks[1].0 == "BSXFlags" && (bodies < 2 || bsx & 0x88 == 8), "тел {bodies}, флаги {bsx}");
}

#[test]
fn two_slabs_become_one_model() {
    let b = common::slab();
    same(&b, &b);
    // Одинаковый набор текстур хранится один раз.
    let r = Raw::read(&b).unwrap();
    let j = join("X", &[Part { model: &r, name: "a".into(), at: Transform::default() }, Part { model: &r, name: "b".into(), at: Transform::default() }]).unwrap();
    assert_eq!(j.blocks.iter().filter(|b| b.0 == "BSShaderTextureSet").count(), 1);
    assert!(join("X", &[]).is_err());
}
#[test]
fn models_that_would_lose_something_are_refused() {
    let mut r = Raw::read(&common::slab()).unwrap();
    assert_eq!(unfit(&r), None);
    r.bs = 83;
    let new = Raw::read(&common::slab()).unwrap();
    assert!(join("X", &[Part { model: &r, name: "a".into(), at: Transform::default() }, Part { model: &new, name: "b".into(), at: Transform::default() }]).is_err(), "разные форматы");
    r.bs = 34;
    assert!(unfit(&r).is_some());
    r.bs = 100;
    r.blocks.push(("NiParticleSystem".into(), vec![0; 8]));
    assert!(unfit(&r).unwrap().contains("NiParticleSystem"));
    r.blocks.pop();
    // Ссылка на блок, которого нет.
    r.blocks[2].1[20..24].copy_from_slice(&99u32.to_le_bytes());
    let n = r.blocks[2].1.len();
    r.blocks[2].1[(n.min(40) - 4)..n.min(40)].copy_from_slice(&99u32.to_le_bytes());
    let _ = unfit(&r);
    r.blocks[0].1.truncate(30);
    assert!(unfit(&r).is_some(), "обрезанный блок не роняет программу");
}
/// Модели модов: у каждой подходящей все блоки достижимы, и в сборке она выглядит так же.
#[test]
fn corpus_models_survive_joining() {
    let Ok(dir) = std::env::var("FORGEKIT_CORPUS") else { return };
    let (mut todo, mut all) = (vec![std::path::PathBuf::from(dir)], vec![]);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { todo.push(p) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) { all.push(p) }
        }
    }
    all.sort();
    let slab = common::slab();
    let (mut fit, mut hard, mut why) = (0, 0, std::collections::BTreeMap::<String, usize>::new());
    for p in all {
        let b = std::fs::read(&p).unwrap();
        let Ok(r) = Raw::read(&b) else { continue };
        if let Some(w) = unfit(&r) { *why.entry(w).or_default() += 1; continue }
        fit += 1;
        hard += solid(&r) as usize;
        same(&b, if r.bs == 100 { &slab } else { &b });
    }
    println!("подошло {fit}, со столкновениями {hard}; отказы {why:#?}");
    // Столько их в корпусе: меньше — значит, что-то перестало подходить.
    assert!(fit >= 284 && hard >= 250, "подошло {fit}, со столкновениями {hard}");
}
