//! Стык двух моделей без шва в освещении: в точках, где модели сходятся, нормали и касательные делаются общими.
//! В CK это «Align tangent space at NIF intersection». Как именно считает CK, неизвестно; здесь берётся среднее.
use super::raw::Raw;
use super::{Nif, Transform};
use crate::scene;
use anyhow::{ensure, Result};
use std::collections::HashMap;

type V3 = [f32; 3];
/// Точки ближе этого считаются одной: наборы игры сходятся по сетке, остаток — погрешность чисел.
const NEAR: f32 = 0.1;
/// Углы остаются углами: общими становятся только направления, между которыми меньше 60 градусов.
const SMOOTH: f32 = 0.5;

fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: V3) -> Option<V3> { let l = dot(a, a).sqrt(); (l > 1e-4).then(|| a.map(|x| x / l)) }
fn sum(a: V3, b: V3) -> V3 { std::array::from_fn(|i| a[i] + b[i]) }
fn byte(x: f32) -> u8 { ((x.clamp(-1.0, 1.0) + 1.0) / 2.0 * 255.0).round() as u8 }
fn real(b: u8) -> f32 { b as f32 / 255.0 * 2.0 - 1.0 }
/// Повернуть обратно: матрица поворота обращается перестановкой строк и столбцов.
fn back(t: &Transform, v: V3) -> V3 { std::array::from_fn(|i| (0..3).map(|j| t.r[j][i] * v[j]).sum()) }
/// Разница меньше шага, с которым направления лежат в файле, — не шов.
fn close(a: V3, b: V3) -> bool { (0..3).all(|i| (a[i] - b[i]).abs() < 1.0 / 127.0) }

/// Форма: чья она, номер блока, место в мире и где в вершине лежат нормаль и касательная.
struct Form {
    side: usize,
    block: usize,
    world: Transform,
    normal: usize,
    tangent: Option<usize>,
}
/// Вершина: форма, начало в блоке и направления в общем пространстве.
struct Dot {
    form: usize,
    at: usize,
    p: V3,
    n: V3,
    t: Option<V3>,
    b: Option<V3>,
}
/// Вершины с нормалями у всех неподвижных форм модели.
fn dots(side: usize, r: &Raw, at: &Transform, forms: &mut Vec<Form>, out: &mut Vec<Dot>) -> Result<()> {
    let nif = Nif::read(&r.write())?;
    let home = scene::walk(&nif, &Default::default(), &Default::default(), &Default::default()).0;
    for (i, (kind, b)) in r.blocks.iter().enumerate() {
        if !matches!(kind.as_str(), "BSTriShape" | "BSMeshLODTriShape" | "BSSubIndexTriShape") { continue }
        let Some(world) = home.get(i).copied().flatten().map(|t| at.then(&t)) else { continue };
        // После имени, списка и контроллера: флаги, место, поворот, размер, столкновения (60), шар (16), три ссылки (12).
        let n = u32::from_le_bytes(b[4..8].try_into()?) as usize;
        let o = 12 + n * 4 + 60 + 16 + 12;
        ensure!(b.len() >= o + 16, t!("блок обрезан"));
        let desc = u64::from_le_bytes(b[o..o + 8].try_into()?);
        let (step, count) = ((desc & 15) as usize * 4, u16::from_le_bytes([b[o + 10], b[o + 11]]) as usize);
        let (normal, tangent) = ((desc >> 16 & 15) as usize * 4, (desc >> 20 & 15) as usize * 4);
        let flags = desc >> 44;
        // Без нормалей (карта в пространстве модели) сглаживать нечего.
        if flags & 8 == 0 || step < 20 || b.len() < o + 16 + step * count { continue }
        let tangent = (flags & 16 != 0).then_some(tangent);
        forms.push(Form { side, block: i, world, normal, tangent });
        for v in 0..count {
            let s = o + 16 + v * step;
            let f = |k: usize| f32::from_le_bytes(b[s + k..s + k + 4].try_into().unwrap());
            let dir = |k: usize| -> V3 { std::array::from_fn(|i| real(b[s + k + i])) };
            let Some(n) = unit(world.rot(dir(normal))) else { continue };
            out.push(Dot {
                form: forms.len() - 1, at: s, n, p: world.point([f(0), f(4), f(8)]),
                t: tangent.and_then(|k| unit(world.rot(dir(k)))),
                // Вторая касательная разложена: X за местом, Y за нормалью, Z за касательной.
                b: tangent.and_then(|k| unit(world.rot([f(12), real(b[s + normal + 3]), real(b[s + k + 3])]))),
            });
        }
    }
    Ok(())
}
/// Направления одной точки, разложенные по близости: пока есть две группы ближе 60 градусов, они сливаются.
/// Поэтому между готовыми группами настоящий угол, а внутри группы направление одно на всех.
fn groups(v: &[(usize, V3)]) -> Vec<(Vec<usize>, V3)> {
    // У каждой модели один голос, сколько бы вершин она здесь ни держала: иначе стык тянуло бы к более дробной.
    let mean = |g: &[usize]| -> V3 {
        let mut by: Vec<(usize, V3)> = vec![];
        for i in g { match by.iter_mut().find(|b| b.0 == v[*i].0) { Some(b) => b.1 = sum(b.1, v[*i].1), None => by.push(v[*i]) } }
        unit(by.into_iter().filter_map(|b| unit(b.1)).fold([0.0; 3], sum)).unwrap_or(v[g[0]].1)
    };
    let mut out: Vec<(Vec<usize>, V3)> = vec![];
    for (i, x) in v.iter().enumerate() {
        match out.iter_mut().find(|g| close(g.1, x.1)) { Some(g) => g.0.push(i), None => out.push((vec![i], x.1)) }
    }
    out.iter_mut().for_each(|g| g.1 = mean(&g.0));
    loop {
        let mut best = (SMOOTH, 0, 0);
        for a in 0..out.len() { for b in a + 1..out.len() { let d = dot(out[a].1, out[b].1); if d >= best.0 && (d > best.0 || best.1 == best.2) { best = (d, a, b) } } }
        if best.1 == best.2 { return out }
        let g = out.remove(best.2);
        out[best.1].0.extend(g.0);
        out[best.1].1 = mean(&out[best.1].0);
    }
}
/// Что вышло: новые модели (`None` — модель ни с кем не сошлась) и сколько точек стало общими.
pub struct Welded {
    pub models: Vec<Option<Raw>>,
    pub points: usize,
    /// Общие точки, где нормали и касательные и так одинаковы.
    pub even: usize,
}
/// Сгладить стыки моделей, стоящих на своих местах.
pub fn weld(sides: &[(&Raw, Transform)]) -> Result<Welded> {
    let (mut forms, mut all) = (vec![], vec![]);
    for (i, (r, t)) in sides.iter().enumerate() {
        ensure!(r.bs == 100, t!("модель старого Skyrim: у неё другая запись вершин"));
        dots(i, r, t, &mut forms, &mut all)?;
    }
    // Точки раскладываются по кубикам со стороной в допуск: соседей нужно искать только рядом.
    let cube = |p: V3| p.map(|x| (x / NEAR).floor() as i64);
    let mut near: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut head: Vec<usize> = (0..all.len()).collect();
    fn top(head: &mut [usize], mut i: usize) -> usize { while head[i] != i { head[i] = head[head[i]]; i = head[i] } i }
    for (i, d) in all.iter().enumerate() {
        let c = cube(d.p);
        for x in -1..=1 { for y in -1..=1 { for z in -1..=1 {
            for j in near.get(&[c[0] + x, c[1] + y, c[2] + z]).into_iter().flatten() {
                if (0..3).map(|k| (all[*j].p[k] - d.p[k]).powi(2)).sum::<f32>() > NEAR * NEAR { continue }
                let (a, b) = (top(&mut head, i), top(&mut head, *j));
                head[a.max(b)] = a.min(b);
            }
        } } }
        near.entry(c).or_default().push(i);
    }
    let mut spots: Vec<Vec<usize>> = vec![vec![]; all.len()];
    for i in 0..all.len() { let t = top(&mut head, i); spots[t].push(i) }
    let mut models: Vec<Option<Raw>> = sides.iter().map(|_| None).collect();
    let (mut points, mut even) = (0, 0);
    let side = |i: usize| forms[all[i].form].side;
    let mixed = |v: &[usize]| v.iter().any(|i| side(*i) != side(v[0]));
    for spot in spots.iter().filter(|v| mixed(v)) {
        let (mut met, mut done) = (false, false);
        for (g, n) in groups(&spot.iter().map(|i| (side(*i), all[*i].n)).collect::<Vec<_>>()) {
            let g: Vec<usize> = g.into_iter().map(|i| spot[i]).collect();
            if !mixed(&g) { continue }
            met = true;
            // Развёртки моделей на стыке бывают повёрнуты: касательная общая только у тех, чьи смотрят в одну сторону.
            let with: Vec<usize> = g.iter().copied().filter(|i| all[*i].t.is_some()).collect();
            let mut tangent: HashMap<usize, V3> = HashMap::new();
            for (h, t) in groups(&with.iter().map(|i| (side(*i), all[*i].t.unwrap())).collect::<Vec<_>>()) {
                let h: Vec<usize> = h.into_iter().map(|i| with[i]).collect();
                let one = mixed(&h);
                for i in h { tangent.insert(i, if one { t } else { all[i].t.unwrap() }); }
            }
            if g.iter().all(|i| close(all[*i].n, n) && tangent.get(i).is_none_or(|t| close(all[*i].t.unwrap(), *t))) { continue }
            done = true;
            for i in g {
                let (d, f) = (&all[i], &forms[all[i].form]);
                let r = models[f.side].get_or_insert_with(|| sides[f.side].0.clone());
                let b = &mut r.blocks[f.block].1;
                let own = back(&f.world, n);
                (0..3).for_each(|i| b[d.at + f.normal + i] = byte(own[i]));
                let (Some(at), Some(t), Some(bi)) = (f.tangent, tangent.get(&i), d.b) else { continue };
                let Some(t) = unit(std::array::from_fn(|i| t[i] - n[i] * dot(n, *t))) else { continue };
                let hand = if dot(cross(n, t), bi) < 0.0 { -1.0 } else { 1.0 };
                let bi = cross(n, t).map(|x| x * hand);
                let (t, bi) = (back(&f.world, t), back(&f.world, bi));
                (0..3).for_each(|i| b[d.at + at + i] = byte(t[i]));
                b[d.at + 12..d.at + 16].copy_from_slice(&bi[0].to_le_bytes());
                b[d.at + f.normal + 3] = byte(bi[1]);
                b[d.at + at + 3] = byte(bi[2]);
            }
        }
        points += done as usize;
        even += (met && !done) as usize;
    }
    Ok(Welded { models, points, even })
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Три направления через 50 градусов: крайние между собой — угол, но через среднее все они один стык или два, а не три разных ответа.
    #[test]
    fn groups_never_leave_neighbours_apart() {
        let at = |a: f32| { let a = a.to_radians(); [a.sin(), 0.0, a.cos()] };
        for angles in [&[0.0f32, 50.0, 100.0][..], &[0.0, 20.0, 90.0, 110.0], &[0.0, 59.0, 118.0, 177.0], &[0.0, 0.0, 61.0]] {
            let v: Vec<(usize, V3)> = angles.iter().enumerate().map(|(i, a)| (i, at(*a))).collect();
            let g = groups(&v);
            assert_eq!(g.iter().map(|g| g.0.len()).sum::<usize>(), v.len());
            for (i, a) in g.iter().enumerate() { for b in &g[i + 1..] { assert!(dot(a.1, b.1) < SMOOTH, "{angles:?}: {g:?}") } }
        }
        assert_eq!(groups(&[(0, at(0.0)), (1, at(20.0)), (2, at(90.0)), (0, at(110.0))]).len(), 2);
        // Голос у модели один: девять её вершин не перетягивают одну чужую.
        let mut v = vec![(0, at(0.0)); 9];
        v.push((1, at(40.0)));
        assert!(close(groups(&v)[0].1, at(20.0)));
    }
}
