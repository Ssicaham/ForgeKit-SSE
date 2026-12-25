//! Тела модели: какое у узла тело, из каких простых форм оно состоит и с чем сочленено.
use crate::nif::havok::{Form, Joint, Rigid};
use crate::nif::{Block, Nif, Ref, Transform};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Solid {
    /// Блок узла и его имя в нижнем регистре.
    pub node: usize,
    pub name: String,
    /// Место узла в модели.
    pub home: Transform,
    pub rigid: Rigid,
    /// Простые формы в пространстве тела.
    pub forms: Vec<(Transform, Form)>,
}
#[derive(Debug, Clone, Default)]
pub struct Solids {
    pub all: Vec<Solid>,
    /// Номера двух тел и сочленение между ними.
    pub joints: Vec<(usize, usize, Joint)>,
}

impl Solids {
    /// `at` — места узлов, как их возвращает [`crate::scene::walk`].
    pub fn new(nif: &Nif, at: &[Option<Transform>]) -> Solids {
        let mut out = Solids::default();
        let mut by_block: HashMap<Ref, usize> = HashMap::new();
        for (node, b) in nif.blocks.iter().enumerate() {
            let av = match b {
                Block::Node { av, .. } => av,
                Block::Shape(x) => &x.av,
                _ => continue,
            };
            let (Some(Block::Hit { body, .. }), Some(home)) = (nif.get(av.collision), at[node]) else { continue };
            let Some(Block::Rigid(r)) = nif.get(*body) else { continue };
            let mut forms = vec![];
            leaves(nif, r.shape, Transform::default(), 0, &mut forms);
            if forms.is_empty() || by_block.contains_key(body) {
                continue;
            }
            by_block.insert(*body, out.all.len());
            out.all.push(Solid { node, name: av.o.name.to_lowercase(), home, rigid: (**r).clone(), forms });
        }
        let mut seen = std::collections::HashSet::new();
        for r in out.all.iter().flat_map(|s| &s.rigid.joints) {
            // Одно сочленение бывает записано у обоих тел.
            let Some(Block::Joint(j)) = nif.get(*r).filter(|_| seen.insert(*r)) else { continue };
            if let (Some(a), Some(b)) = (by_block.get(&j.bodies[0]), by_block.get(&j.bodies[1])) {
                out.joints.push((*a, *b, (**j).clone()));
            }
        }
        out
    }
    /// Есть ли чему падать.
    pub fn free(&self) -> bool {
        self.all.iter().any(|s| s.rigid.free())
    }
    pub fn mass(&self) -> f32 {
        self.all.iter().filter(|s| s.rigid.free()).map(|s| s.rigid.mass).sum()
    }
}

/// Развернуть вложенные формы до простых.
fn leaves(nif: &Nif, r: Ref, at: Transform, deep: usize, out: &mut Vec<(Transform, Form)>) {
    // В файле может быть петля.
    let Some(Block::Form(f)) = nif.get(r).filter(|_| deep < 16) else { return };
    match &**f {
        Form::List(all) => all.iter().for_each(|r| leaves(nif, *r, at, deep + 1, out)),
        Form::Placed(r, t) => leaves(nif, *r, at.then(t), deep + 1, out),
        Form::Inside(r) => leaves(nif, *r, at, deep + 1, out),
        Form::Strips(all) => {
            let (mut v, mut tris) = (vec![], vec![]);
            for r in all {
                if let Some(Block::Geometry { verts, tris: t }) = nif.get(*r) {
                    let first = v.len() as u32;
                    v.extend(&verts.pos);
                    tris.extend(t.iter().map(|t| t.map(|i| first + i as u32)));
                }
            }
            out.push((at, Form::Mesh(v, tris)));
        }
        f => out.push((at, f.clone())),
    }
}
