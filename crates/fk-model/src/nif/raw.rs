//! NIF без разбора содержимого: заголовок, строки и байты блоков. Нужен, чтобы собрать новый файл из готовых блоков.
use super::Ref;
use anyhow::{ensure, Context, Result};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Raw {
    pub bs: u32,
    /// Три подписи из заголовка: автор, программа, вывод.
    pub marks: [Vec<u8>; 3],
    pub strings: Vec<Vec<u8>>,
    /// Порядок видов в заголовке прочитанного файла; в новом виды идут по мере появления.
    pub kinds: Vec<String>,
    pub groups: Vec<u32>,
    /// Вид блока и его байты.
    pub blocks: Vec<(String, Vec<u8>)>,
    pub roots: Vec<Ref>,
}
const HEAD: &[u8] = b"Gamebryo File Format, Version 20.2.0.7\n";

impl Raw {
    pub fn read(b: &[u8]) -> Result<Raw> {
        let mut o = b.iter().take(128).position(|x| *x == b'\n').context(t!("это не NIF"))? + 1;
        let mut take = |n: usize| -> Result<&[u8]> {
            let s = o.checked_add(n).and_then(|e| b.get(o..e)).context(t!("модель обрезана"))?;
            o += n;
            Ok(s)
        };
        let u32 = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        ensure!(u32(take(4)?) == 0x1402_0007 && take(1)? == [1] && u32(take(4)?) == 12, t!("модель не от Skyrim"));
        let n = u32(take(4)?) as usize;
        let mut r = Raw { bs: u32(take(4)?), ..Default::default() };
        ensure!((80..=100).contains(&r.bs), t!("модель не от Skyrim"));
        for m in &mut r.marks {
            let l = take(1)?[0] as usize;
            *m = take(l)?.to_vec();
        }
        let nt = take(2)?;
        let nt = u16::from_le_bytes([nt[0], nt[1]]);
        for _ in 0..nt {
            let l = u32(take(4)?) as usize;
            r.kinds.push(String::from_utf8_lossy(take(l)?).to_string());
        }
        let index = take(n.checked_mul(2).context(t!("модель повреждена"))?)?.to_vec();
        let sizes = take(n.checked_mul(4).context(t!("модель повреждена"))?)?.to_vec();
        let ns = u32(take(4)?);
        take(4)?;
        for _ in 0..ns {
            let l = u32(take(4)?) as usize;
            r.strings.push(take(l)?.to_vec());
        }
        for _ in 0..u32(take(4)?) {
            r.groups.push(u32(take(4)?));
        }
        for i in 0..n {
            let k = u16::from_le_bytes([index[i * 2], index[i * 2 + 1]]) & 0x7FFF;
            let kind = r.kinds.get(k as usize).context(t!("нет такого вида блока"))?.clone();
            r.blocks.push((kind, take(u32(&sizes[i * 4..i * 4 + 4]) as usize)?.to_vec()));
        }
        for _ in 0..u32(take(4)?) {
            r.roots.push(u32(take(4)?) as Ref);
        }
        Ok(r)
    }
    pub fn write(&self) -> Vec<u8> {
        let mut o = HEAD.to_vec();
        let p = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
        p(&mut o, 0x1402_0007);
        o.push(1);
        for v in [12, self.blocks.len() as u32, self.bs] { p(&mut o, v) }
        for m in &self.marks {
            o.push(m.len() as u8);
            o.extend(m);
        }
        let mut kinds: Vec<&str> = self.kinds.iter().map(|k| k.as_str()).collect();
        for (k, _) in &self.blocks {
            if !kinds.contains(&k.as_str()) { kinds.push(k) }
        }
        o.extend((kinds.len() as u16).to_le_bytes());
        for k in &kinds {
            p(&mut o, k.len() as u32);
            o.extend(k.as_bytes());
        }
        for (k, _) in &self.blocks {
            o.extend((kinds.iter().position(|x| x == k).unwrap() as u16).to_le_bytes());
        }
        self.blocks.iter().for_each(|b| p(&mut o, b.1.len() as u32));
        p(&mut o, self.strings.len() as u32);
        p(&mut o, self.strings.iter().map(|s| s.len()).max().unwrap_or(0) as u32);
        for s in &self.strings {
            p(&mut o, s.len() as u32);
            o.extend(s);
        }
        p(&mut o, self.groups.len() as u32);
        self.groups.iter().for_each(|g| p(&mut o, *g));
        self.blocks.iter().for_each(|b| o.extend(&b.1));
        p(&mut o, self.roots.len() as u32);
        self.roots.iter().for_each(|r| p(&mut o, *r as u32));
        o
    }
    pub fn text(&self, i: u32) -> Option<&[u8]> {
        self.strings.get(i as usize).map(|s| s.as_slice())
    }
    /// Номер строки; новая добавляется в конец.
    pub fn word(&mut self, s: &[u8]) -> u32 {
        self.strings.iter().position(|x| x == s).unwrap_or_else(|| {
            self.strings.push(s.to_vec());
            self.strings.len() - 1
        }) as u32
    }
}
