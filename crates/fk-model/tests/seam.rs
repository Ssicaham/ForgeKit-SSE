//! Стык двух плит: у общих вершин нормали и касательные становятся одинаковыми, остальное не меняется ни на байт.
#[allow(dead_code)]
mod common;
use fk_model::nif::raw::Raw;
use fk_model::nif::seam::weld;
use fk_model::nif::{Nif, Transform};
use fk_model::scene::Scene;

type V3 = [f32; 3];
/// Плита, повёрнутая вокруг Y на `a` так, что её левый край встаёт в точку `x`, а верх — на высоту 10.
fn at(x: f32, a: f32) -> Transform {
    let (s, c) = a.sin_cos();
    let r = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
    Transform { t: [x - s * 10.0, 0.0, 10.0 - c * 10.0], r, s: 1.0 }
}
/// Вершины в мире: место, нормаль, касательная, вторая касательная.
fn dots(r: &Raw, t: &Transform) -> Vec<[V3; 4]> {
    let s = Scene::new(&Nif::read(&r.write()).unwrap());
    let m = &s.meshes[0];
    let w = t.then(&m.world);
    (0..4).map(|i| [w.point(m.verts.pos[i]), w.rot(m.verts.normal[i]), w.rot(m.verts.tangent[i]), w.rot(m.verts.bitangent[i])]).collect()
}
fn near(a: V3, b: V3, e: f32) -> bool { (0..3).all(|i| (a[i] - b[i]).abs() < e) }

#[test]
fn a_seam_between_two_slabs_disappears() {
    let slab = Raw::read(&common::slab()).unwrap();
    let a = 40f32.to_radians();
    let (left, right) = (at(0.0, 0.0), at(100.0, a));
    let was = [dots(&slab, &left), dots(&slab, &right)];
    assert!(near(was[0][1][0], was[1][0][0], 0.01) && near(was[0][2][0], was[1][3][0], 0.01), "плиты сходятся краем: {was:?}");
    let w = weld(&[(&slab, left), (&slab, right)]).unwrap();
    assert_eq!(w.points, 2);
    let (l, r) = (w.models[0].as_ref().unwrap(), w.models[1].as_ref().unwrap());
    let now = [dots(l, &left), dots(r, &right)];
    let half = [(a / 2.0).sin(), 0.0, (a / 2.0).cos()];
    for (x, y) in [(1, 0), (2, 3)] {
        let (p, q) = (now[0][x], now[1][y]);
        assert!(near(p[1], half, 0.02) && near(q[1], half, 0.02), "нормаль — посередине: {p:?} {q:?}");
        assert!((1..4).all(|i| near(p[i], q[i], 0.02)), "{p:?} и {q:?}");
        assert!(near(p[3], [0.0, 1.0, 0.0], 0.02), "вторая касательная смотрит туда же, куда раньше");
    }
    // Дальние края и всё, кроме направлений, прежние.
    assert!(now[0][0] == was[0][0] && now[0][3] == was[0][3] && now[1][1] == was[1][1] && now[1][2] == was[1][2]);
    let (x, y) = (slab.write(), l.write());
    assert_eq!(x.len(), y.len());
    assert!(x.iter().zip(&y).filter(|b| b.0 != b.1).count() <= 2 * 12, "кроме двух вершин ничего не тронуто");
    // Повторно сглаживать нечего.
    let twice = weld(&[(l, left), (r, right)]).unwrap();
    assert!((twice.points, twice.even) == (0, 2), "{} {}", twice.points, twice.even);
}
#[test]
fn corners_and_strangers_are_left_alone() {
    let slab = Raw::read(&common::slab()).unwrap();
    // Прямой угол остаётся углом, а далёкая плита ни с чем не сходится.
    for t in [at(100.0, 90f32.to_radians()), at(103.0, 0.0)] {
        let w = weld(&[(&slab, at(0.0, 0.0)), (&slab, t)]).unwrap();
        assert!(w.points == 0 && w.models.iter().all(|m| m.is_none()));
    }
    // У одинаково лежащих плит нормали уже общие: файл не должен измениться.
    let w = weld(&[(&slab, at(0.0, 0.0)), (&slab, at(100.0, 0.0))]).unwrap();
    assert!((w.points, w.even) == (0, 2) && w.models.iter().all(|m| m.is_none()), "ровный стык и так ровный");
}
