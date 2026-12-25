//! Сборка фигуры: модели тела, одежды и головы на одном скелете.
use crate::hkx::{self, Clip};
use crate::nif::{Block, Nif, Ref, Transform};
use crate::scene::{Material, Mesh, Scene};
use std::collections::HashMap;

/// Узел скелета: имя без учёта регистра, родитель и место относительно него.
#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Transform,
}

/// Места узлов в модели по именам.
pub type Places = HashMap<String, Transform>;

/// Скелет из модели; родители стоят раньше потомков.
#[derive(Default, Debug, Clone)]
pub struct Skeleton {
    pub nodes: Vec<Node>,
    pub rest: Places,
}

impl Skeleton {
    pub fn new(nif: &Nif) -> Skeleton {
        let mut nodes = vec![];
        let mut done = vec![false; nif.blocks.len()];
        let mut todo: Vec<(Ref, Option<usize>)> = nif.roots.iter().map(|r| (*r, None)).collect();
        while let Some((r, parent)) = todo.pop() {
            let Some(Block::Node { av, children, .. }) = nif.get(r) else { continue };
            // Повторный заход означает петлю в файле.
            if std::mem::replace(&mut done[r as usize], true) {
                continue;
            }
            todo.extend(children.iter().map(|c| (*c, Some(nodes.len()))));
            nodes.push(Node { name: av.o.name.to_lowercase(), parent, local: av.tr });
        }
        let mut s = Skeleton { nodes, rest: HashMap::new() };
        s.rest = s.places(&HashMap::new(), &HashMap::new());
        s
    }
    /// Поза, в которой часть узлов держит физика: `held` — их места в модели.
    pub fn fallen(&self, held: &Places) -> Places {
        self.places(&HashMap::new(), held)
    }
    /// Места узлов, у части которых своё положение относительно родителя.
    fn places(&self, moved: &Places, held: &Places) -> Places {
        let mut at: Vec<Transform> = Vec::with_capacity(self.nodes.len());
        let mut out = HashMap::new();
        for n in &self.nodes {
            let local = moved.get(&n.name).unwrap_or(&n.local);
            let w = held.get(&n.name).copied().unwrap_or_else(|| n.parent.map_or(*local, |p| at[p].then(local)));
            at.push(w);
            out.entry(n.name.clone()).or_insert(w);
        }
        out
    }
    /// Поза из движения. Узлы, которых в нём нет, следуют за родителями.
    pub fn pose(&self, bones: &hkx::Skeleton, clip: &Clip, time: f32) -> Places {
        let mut moved = HashMap::new();
        for (p, k) in clip.at(time).iter().zip(&clip.bones) {
            let Some(b) = bones.bones.get(*k) else { continue };
            // Добавочное движение прибавляется к обычной позе.
            let p = if clip.additive { hkx::add(&b.rest, p) } else { *p };
            moved.insert(b.name.to_lowercase(), p.into());
        }
        self.places(&moved, &HashMap::new())
    }
    /// Поставить модель на скелет. Возвращает имена костей, которых в скелете нет: они остаются на местах из модели.
    pub fn dress(&self, s: &mut Scene) -> Vec<String> {
        let mut lost = vec![];
        let hang = s.hangs_on.as_ref().and_then(|n| {
            let t = self.rest.get(&n.to_lowercase());
            if t.is_none() {
                lost.push(n.clone());
            }
            t
        });
        for m in &mut s.meshes {
            if m.bones.is_empty() {
                if let Some(t) = hang {
                    m.hang = s.hangs_on.clone().map(|n| (n, m.world));
                    m.world = t.then(&m.world);
                    if let Some(b) = &mut m.billboard {
                        b.node = t.then(&b.node);
                    }
                }
            }
            for b in &mut m.bones {
                match self.rest.get(&b.name.to_lowercase()) {
                    Some(t) => b.rest = Some(*t),
                    None => lost.push(b.name.clone()),
                }
            }
        }
        lost.sort();
        lost.dedup();
        lost
    }
}

/// Слот тела, к которому относится часть из файла. Части 130 и дальше — та же нумерация для головы и её украшений.
pub fn slot(part: u16) -> Option<u32> {
    match part {
        30..=61 => Some(part as u32 - 30),
        130..=161 => Some(part as u32 - 130),
        _ => None,
    }
}

/// Убрать куски, чей слот занят другой моделью (`hidden` — биты слотов).
pub fn hide(m: &mut Mesh, hidden: u32) {
    if m.parts.is_empty() || hidden == 0 {
        return;
    }
    let (mut at, mut left) = (0, vec![]);
    m.parts.retain(|(part, n)| {
        let piece = at..at + n;
        at += n;
        let keep = slot(*part).is_none_or(|s| hidden >> s & 1 == 0);
        if keep {
            left.extend_from_slice(&m.tris[piece]);
        }
        keep
    });
    m.tris = left;
}

/// Тело нужного веса: `heavy` сдвигается к `thin`. Формы, у которых вершины не совпали, остаются как есть; их имена возвращаются.
pub fn blend(heavy: &mut Scene, thin: &Scene, weight: f32) -> Vec<String> {
    let mut odd = vec![];
    for (i, m) in heavy.meshes.iter_mut().enumerate() {
        let same = |x: &&Mesh| x.name == m.name && x.verts.pos.len() == m.verts.pos.len();
        // Обычно порядок форм одинаковый; иначе ищем по имени.
        let Some(t) = thin.meshes.get(i).filter(same).or_else(|| thin.meshes.iter().find(same)) else {
            odd.push(m.name.clone());
            continue;
        };
        let mix = |a: &mut Vec<[f32; 3]>, b: &[[f32; 3]], unit: bool| {
            if a.len() != b.len() {
                return;
            }
            for (x, y) in a.iter_mut().zip(b) {
                let v: [f32; 3] = std::array::from_fn(|i| y[i] + (x[i] - y[i]) * weight);
                let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                *x = if unit && l > 1e-6 { v.map(|x| x / l) } else { v };
            }
        };
        mix(&mut m.verts.pos, &t.verts.pos, false);
        mix(&mut m.verts.normal, &t.verts.normal, true);
        mix(&mut m.verts.tangent, &t.verts.tangent, true);
        mix(&mut m.verts.bitangent, &t.verts.bitangent, true);
    }
    odd
}

/// Виды материала: лицо, кожа, волосы.
const FACE: u32 = 4;
const SKIN: u32 = 5;
const HAIR: u32 = 6;

/// Тон кожи, цвет волос и текстуры кожи этого NPC.
pub fn paint(s: &mut Scene, skin: Option<[f32; 3]>, hair: Option<[f32; 3]>, textures: Option<&[String; 8]>) {
    for m in &mut s.meshes {
        let Material::Lighting { p, textures: own } = &mut m.material else { continue };
        let tint = match p.kind {
            SKIN => skin,
            // В готовых головах игры цвет волос ровно вдвое ярче, чем в записи цвета.
            HAIR => hair.map(|c| c.map(|x| x * 2.0)),
            _ => None,
        };
        if let Some(c) = tint {
            p.extra = c.to_vec();
        }
        if let (SKIN | FACE, Some(t)) = (p.kind, textures) {
            put(own, t);
        }
    }
}

/// Подставить непустые пути из набора текстур записи.
pub fn put(own: &mut Vec<String>, set: &[String; 8]) {
    own.resize(own.len().max(8), String::new());
    // Порядок в наборе текстур и в модели разный. Проверено по окончаниям имён в файлах игры (`fk-audit npcs`),
    // кроме высоты (TX04 → 3) и слоя (TX06 → 6): им остались единственные свободные места.
    for (from, to) in [0, 1, 5, 2, 3, 4, 6, 7].into_iter().enumerate() {
        if !set[from].is_empty() {
            own[to] = set[from].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nif::{Lighting, Verts};
    use crate::scene::Bone;

    fn mesh(name: &str) -> Mesh {
        let verts = Verts { pos: vec![[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]], normal: vec![[0.0, 0.0, 1.0]; 3], ..Default::default() };
        Mesh { name: name.into(), world: Transform::default(), verts, tris: vec![[0, 1, 2], [0, 2, 1], [1, 2, 0]], material: Material::Lighting { p: Lighting { kind: SKIN, ..Default::default() }, textures: vec!["тело.dds".into()] }, alpha: None, bones: vec![], parts: vec![(32, 1), (38, 2)], billboard: None, hang: None, at: Default::default() }
    }
    fn at(t: [f32; 3]) -> Transform {
        Transform { t, ..Default::default() }
    }

    #[test]
    fn models_are_put_on_the_skeleton() {
        let sk = Skeleton { nodes: vec![], rest: [("npc spine".to_string(), at([0.0, 0.0, 90.0])), ("shield".to_string(), at([5.0, 0.0, 0.0]))].into() };
        let mut body = mesh("Тело");
        let bone = |n: &str| Bone { name: n.into(), offset: at([0.0, 0.0, -10.0]), rest: Some(at([0.0, 0.0, 10.0])) };
        body.bones = vec![bone("NPC Spine"), bone("Хвост")];
        body.verts.skin = vec![([1.0, 0.0, 0.0, 0.0], [0; 4]), ([1.0, 0.0, 0.0, 0.0], [1, 0, 0, 0]), ([0.5, 0.5, 0.0, 0.0], [0, 1, 0, 0])];
        let mut s = Scene { meshes: vec![body, mesh("Щит")], hangs_on: Some("SHIELD".into()), ..Default::default() };
        assert_eq!(sk.dress(&mut s), ["Хвост"]);
        // Кость из скелета, кость из самой модели, поровну; предмет без костей висит на своём узле.
        assert_eq!(s.meshes[0].placed(), [[1.0, 0.0, 80.0], [0.0, 2.0, 0.0], [0.0, 0.0, 43.0]]);
        assert_eq!(s.meshes[1].placed(), [[6.0, 0.0, 0.0], [5.0, 2.0, 0.0], [5.0, 0.0, 3.0]]);
    }

    #[test]
    fn covered_parts_disappear() {
        let mut m = mesh("Тело");
        hide(&mut m, 1 << 3);
        assert_eq!(m.tris.len(), 3, "слот 33 к этому телу не относится");
        hide(&mut m, 1 << 2);
        assert_eq!((m.tris.clone(), m.parts.clone()), (vec![[0, 2, 1], [1, 2, 0]], vec![(38, 2)]));
        assert_eq!((slot(30), slot(131), slot(230), slot(0)), (Some(0), Some(1), None, None));
    }

    #[test]
    fn weight_moves_between_two_bodies() {
        let (mut heavy, mut thin) = (Scene::default(), Scene::default());
        heavy.meshes = vec![mesh("Тело"), mesh("Пояс")];
        thin.meshes = vec![mesh("Другое"), mesh("Тело")];
        thin.meshes[1].verts.pos = vec![[3.0, 0.0, 0.0], [0.0; 3], [0.0; 3]];
        thin.meshes[1].verts.normal = vec![[1.0, 0.0, 0.0]; 3];
        assert_eq!(blend(&mut heavy, &thin, 0.25), ["Пояс"]);
        assert_eq!(heavy.meshes[0].verts.pos, [[2.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.75]]);
        let n = heavy.meshes[0].verts.normal[0];
        assert!((n.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5 && n[0] > n[2], "нормаль единичная и ближе к худому телу: {n:?}");
    }

    #[test]
    fn skin_gets_its_colour_and_textures() {
        let mut s = Scene { meshes: vec![mesh("Тело"), mesh("Кольчуга")], ..Default::default() };
        if let Material::Lighting { p, .. } = &mut s.meshes[1].material {
            p.kind = 0;
        }
        let set: [String; 8] = ["новая.dds", "", "", "новая_sk.dds", "", "", "", ""].map(String::from);
        paint(&mut s, Some([0.5, 0.4, 0.3]), None, Some(&set));
        let own = |i: usize| if let Material::Lighting { p, textures } = &s.meshes[i].material { (p.extra.clone(), textures[0].clone(), textures.get(2).cloned()) } else { panic!() };
        assert_eq!(own(0), (vec![0.5, 0.4, 0.3], "новая.dds".into(), Some("новая_sk.dds".into())));
        assert_eq!(own(1), (vec![], "тело.dds".into(), None), "одежда не красится");
    }
}
