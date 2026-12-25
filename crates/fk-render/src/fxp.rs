//! Набор готовых шейдеров игры: `shadersfx\shaders011.fxp` из `Skyrim - Shaders.bsa`.
//!
//! Файл читается с компьютера пользователя и никуда не копируется. Устройство выведено по самому файлу:
//! группы идут подряд, у каждой число вершинных и пиксельных шейдеров, затем сами шейдеры. Перед байт-кодом
//! Direct3D 11 стоят номер варианта, таблица «константа → место в буфере» и размеры трёх буферов.
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;
use std::ops::Range;

const MAGIC: u32 = 0x1122_3344;

/// Группы, назначение которых известно.
pub const EFFECT: usize = 5;
pub const LIGHTING: usize = 6;
pub const WATER: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Shader {
    pub id: u32,
    /// Состав вершины; только у вершинных шейдеров.
    pub vertex: u64,
    /// Место константы в её буфере, в числах по 4 байта.
    pub table: Vec<u8>,
    /// Размеры буферов «приём», «материал», «предмет» — по 16 байт.
    pub sizes: [u8; 3],
    pub code: Range<usize>,
}
#[derive(Default, Debug)]
pub struct Group {
    pub vs: HashMap<u32, Shader>,
    pub ps: HashMap<u32, Shader>,
}
pub struct Pack {
    data: Vec<u8>,
    pub groups: Vec<Group>,
}

impl Pack {
    pub fn read(data: Vec<u8>) -> Result<Pack> {
        let u = |o: usize| data.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).context(t!("файл шейдеров обрывается"));
        let shader = |o: &mut usize, table: usize, vertex: bool| -> Result<Shader> {
            ensure!(u(*o)? == MAGIC, tf!("нет метки шейдера по адресу {o}"));
            let (size, id) = (u(*o + 4)? as usize, u(*o + 8)?);
            let mut at = *o + 12;
            let desc = if vertex { u(at)? as u64 | (u(at + 4)? as u64) << 32 } else { 0 };
            at += if vertex { 8 } else { 0 };
            let head = data.get(at..at + table + 4).context(t!("файл шейдеров обрывается"))?;
            at += table + 4;
            ensure!(data.get(at..at + size).is_some_and(|c| c.starts_with(b"DXBC")), tf!("шейдер {id:#x} не похож на Direct3D 11"));
            *o = at + size;
            Ok(Shader { id, vertex: desc, table: head[..table].into(), sizes: [head[table], head[table + 1], head[table + 2]], code: at..at + size })
        };
        let (mut o, mut groups) = (0, vec![]);
        while o < data.len() {
            let (a, b) = (u(o)?, u(o + 4)?);
            // Последние группы — вычислительные шейдеры: одно число и другой заголовок. Здесь они не нужны.
            if b == MAGIC {
                o += 4;
                for _ in 0..a {
                    ensure!(u(o)? == MAGIC, tf!("нет метки шейдера по адресу {o}"));
                    o = o.checked_add(48 + u(o + 4)? as usize).context(t!("файл шейдеров обрывается"))?;
                }
                ensure!(o <= data.len(), t!("файл шейдеров обрывается"));
                groups.push(Group::default());
                continue;
            }
            o += 8;
            let mut g = Group::default();
            for _ in 0..a {
                let s = shader(&mut o, 20, true)?;
                g.vs.insert(s.id, s);
            }
            for _ in 0..b {
                let s = shader(&mut o, 64, false)?;
                g.ps.insert(s.id, s);
            }
            groups.push(g);
        }
        ensure!(groups.len() > WATER, tf!("в файле шейдеров только {} групп", groups.len()));
        Ok(Pack { data, groups })
    }
    pub fn code(&self, s: &Shader) -> &[u8] {
        &self.data[s.code.clone()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shader(v: &mut Vec<u8>, id: u32, vertex: bool, mark: u8) {
        let mut code = b"DXBC".to_vec();
        code.push(mark);
        v.extend([MAGIC, code.len() as u32, id].iter().flat_map(|x| x.to_le_bytes()));
        if vertex {
            v.extend(7u64.to_le_bytes());
        }
        v.extend((0..if vertex { 20 } else { 64 }).map(|i| i as u8 + mark));
        v.extend([4, 3, 15, 0]);
        v.extend(code);
    }
    #[test]
    fn groups_are_read_to_the_last_byte() {
        let mut f = vec![];
        for g in 0..=WATER as u8 {
            f.extend([1u32, 2].iter().flat_map(|x| x.to_le_bytes()));
            shader(&mut f, 5, true, g);
            shader(&mut f, 5, false, g + 100);
            shader(&mut f, 6, false, g + 101);
        }
        let last = f.len();
        f.extend(1u32.to_le_bytes());
        f.extend([MAGIC, 3].iter().flat_map(|x| x.to_le_bytes()));
        f.extend([0; 43]);
        let p = Pack::read(f.clone()).unwrap();
        assert_eq!(p.groups.len(), 10);
        let (v, s) = (&p.groups[LIGHTING].vs[&5], &p.groups[LIGHTING].ps[&6]);
        assert_eq!((v.vertex, v.table.len(), v.table[1], v.sizes, p.code(v)), (7, 20, 7, [4, 3, 15], &b"DXBC\x06"[..]));
        assert_eq!((s.vertex, s.table.len(), p.code(s)), (0, 64, &b"DXBC\x6b"[..]));
        // Обрыв в любом месте — сообщение, а не падение.
        for i in 0..f.len() {
            assert_eq!(Pack::read(f[..i].to_vec()).is_ok(), i == last, "{i}");
        }
    }
}
