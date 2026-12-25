//! Что запись знает о своей модели: список её текстур (`MODT`) и габариты (`OBND`). Игра по списку загружает текстуры заранее.
//!
//! Правило свёртки имён найдено по записям модов и сверено с записями игры (`fk-audit modt`).
use crate::nif::raw::Raw;
use crate::nif::{graft, Block, Nif};
use crate::scene::Scene;
use anyhow::Result;

/// CRC-32 без начального и конечного обращения битов. Имя — строчными буквами.
pub fn crc(s: &str) -> u32 {
    s.bytes().fold(0, |c, b| (0..8).fold(c ^ b.to_ascii_lowercase() as u32, |c, _| (c >> 1) ^ if c & 1 != 0 { 0xEDB8_8320 } else { 0 }))
}
/// Текстура, как она записана: свёртка имени, расширение, свёртка папки.
pub type Mark = (u32, [u8; 4], u32);
pub fn mark(path: &str) -> Mark {
    let p = crate::assets::Assets::normal(path, "textures");
    let (dir, file) = p.rsplit_once('\\').unwrap_or(("", &p));
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let mut e = [0; 4];
    ext.bytes().take(4).enumerate().for_each(|(i, b)| e[i] = b);
    (crc(stem), e, crc(dir))
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub textures: Vec<Mark>,
    /// Номера узлов, на которые игра вешает лампы и огонь (`ADDN`).
    pub nodes: Vec<u32>,
}
impl Info {
    pub fn read(b: &[u8]) -> Option<Info> {
        let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
        if b.is_empty() { return Some(Info::default()) }
        let n = u(0)? as usize;
        if n > 8 { return None }
        let (t, m) = (if n > 0 { u(4)? } else { 0 } as usize, if n > 1 { u(8)? } else { 0 } as usize);
        let o = 4 + n * 4;
        if b.len() != o + t * 12 + m * 4 { return None }
        Some(Info {
            textures: (0..t).map(|i| Some((u(o + i * 12)?, b[o + i * 12 + 4..o + i * 12 + 8].try_into().ok()?, u(o + i * 12 + 8)?))).collect::<Option<_>>()?,
            nodes: (0..m).map(|i| u(o + t * 12 + i * 4)).collect::<Option<_>>()?,
        })
    }
    pub fn write(&self) -> Vec<u8> {
        let mut o = vec![];
        let p = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
        for v in [2, self.textures.len() as u32, self.nodes.len() as u32] { p(&mut o, v) }
        for (f, e, d) in &self.textures { p(&mut o, *f); o.extend(e); p(&mut o, *d) }
        self.nodes.iter().for_each(|n| p(&mut o, *n));
        o
    }
}
/// Пути текстур модели по порядку блоков, без повторов.
pub fn textures(n: &Nif) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let mut add = |t: &str| if !t.trim().is_empty() { let t = crate::assets::Assets::normal(t, "textures"); if !v.contains(&t) { v.push(t) } };
    // Маску отражения CK записывает только у материалов с отражением окружения и многослойных: у глаз и прочих — нет.
    let masked: Vec<usize> = n.blocks.iter().filter_map(|b| if let Block::Lighting(l) = b { matches!(l.kind, 1 | 11).then_some(l.textures as usize) } else { None }).collect();
    for (at, b) in n.blocks.iter().enumerate() {
        match b {
            Block::Textures(t) => t.iter().enumerate().filter(|(i, _)| *i != 5 || masked.contains(&at)).for_each(|(_, t)| add(t)),
            Block::Effect(e) => { add(&e.source); add(&e.greyscale) }
            _ => {}
        }
    }
    v
}
pub fn info(b: &[u8]) -> Result<Info> {
    let n = Nif::read(b)?;
    // Одна и та же лампа на нескольких узлах записывается один раз.
    let mut nodes: Vec<u32> = vec![];
    graft::values(&Raw::read(b)?).into_iter().for_each(|v| if !nodes.contains(&v) { nodes.push(v) });
    Ok(Info { textures: textures(&n).iter().map(|t| mark(t)).collect(), nodes })
}
/// Габариты по формам модели, как их округляет CK: наружу до целого.
pub fn bounds(b: &[u8]) -> Result<Option<[[i16; 3]; 2]>> {
    let s = Scene::new(&Nif::read(b)?);
    let mut v = [[f32::MAX; 3], [f32::MIN; 3]];
    for m in s.meshes.iter().filter(|m| !m.at.wire && !m.at.sign) {
        for p in &m.verts.pos {
            let p = m.world.point(*p);
            for i in 0..3 { (v[0][i], v[1][i]) = (v[0][i].min(p[i]), v[1][i].max(p[i])) }
        }
    }
    Ok((v[0][0] <= v[1][0]).then(|| [v[0].map(|x| x.floor() as i16), v[1].map(|x| x.ceil() as i16)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_folded_like_in_the_game() {
        // Так эти текстуры записаны у моркови и конфет в плагинах модов.
        assert_eq!(mark("textures\\gray.dds"), (0xA4BB_E0FA, *b"dds\0", 0xC0A5_667F));
        assert_eq!(mark("Data/Textures/Cubemaps/ShinyGlass_e.dds"), (0x093C_35CE, *b"dds\0", 0x3B33_2C26));
        assert_eq!(crc("123456789"), 0x2DFD_2D88, "та же свёртка у архивов BA2");
        let i = Info { textures: vec![mark("a\\b.dds"), mark("Textures/A/C_n.dds")], nodes: vec![7] };
        assert_eq!(i.textures[0].2, i.textures[1].2, "папка одна, как путь ни напиши");
        assert_eq!(Info::read(&i.write()), Some(i.clone()));
        assert_eq!((i.write().len(), Info::read(&i.write()[..20])), (4 + 8 + 24 + 4, None));
        assert_eq!(Info::read(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), Some(Info::default()));
    }
}
