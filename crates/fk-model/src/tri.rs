//! Файлы морфов `FRTRI003`: насколько сдвинута каждая вершина головы у расы, при мимике и от ползунков.
use anyhow::{ensure, Context, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Morph {
    pub name: String,
    pub scale: f32,
    /// Сдвиг вершины — эти числа, умноженные на `scale`.
    pub moves: Vec<[i16; 3]>,
}
impl Morph {
    pub fn at(&self, i: usize) -> [f32; 3] {
        self.moves.get(i).map_or([0.0; 3], |m| m.map(|x| x as f32 * self.scale))
    }
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tri {
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    pub morphs: Vec<Morph>,
}

impl Tri {
    pub fn read(b: &[u8]) -> Result<Tri> {
        ensure!(b.starts_with(b"FRTRI003"), t!("это не файл морфов"));
        let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).context(t!("файл морфов обрезан"));
        let n = |i: usize| u(8 + i * 4).map(|x| x as usize);
        let (nv, nt, nq, nuv, tex, nm, nk, nx) = (n(0)?, n(1)?, n(2)?, n(5)?, n(6)?, n(7)?, n(8)?, n(9)?);
        let mut o = 64usize;
        let mut take = |k: usize| -> Result<&[u8]> {
            let s = o.checked_add(k).and_then(|e| b.get(o..e)).context(t!("файл морфов обрезан"))?;
            o += k;
            Ok(s)
        };
        let f = |x: &[u8]| f32::from_le_bytes(x.try_into().unwrap());
        // Числа из заголовка проверяются самим файлом: столько данных в нём должно быть.
        let much = |a: usize, k: usize| a.checked_mul(k).context(t!("файл морфов повреждён"));
        let verts = take(much(nv + nx, 12)?)?.chunks_exact(12).take(nv).map(|v| [f(&v[..4]), f(&v[4..8]), f(&v[8..])]).collect();
        let tris = take(much(nt, 12)?)?.chunks_exact(12).map(|t| std::array::from_fn(|i| u32::from_le_bytes(t[i * 4..i * 4 + 4].try_into().unwrap()))).collect();
        take(much(nq, 16)?)?;
        if tex & 1 != 0 {
            take(much(nuv, 8)?)?;
            take(much(nt, 12)?)?;
            take(much(nq, 16)?)?;
        }
        let mut morphs = vec![];
        for i in 0..nm + nk {
            let l = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
            let name = take(l)?;
            let name = String::from_utf8_lossy(name.split(|c| *c == 0).next().unwrap_or(name)).to_string();
            if i < nm {
                let scale = f(take(4)?);
                let moves = take(much(nv, 6)?)?.chunks_exact(6).map(|m| std::array::from_fn(|i| i16::from_le_bytes([m[i * 2], m[i * 2 + 1]]))).collect();
                morphs.push(Morph { name, scale, moves });
            } else {
                let k = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
                take(much(k, 4)?)?;
            }
        }
        Ok(Tri { verts, tris, morphs })
    }
    pub fn get(&self, name: &str) -> Option<&Morph> {
        self.morphs.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }
}
