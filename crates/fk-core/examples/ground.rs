//! Плагин с новой землёй, навмешем, дверями и регионом и список того, что в нём должно быть: `ground <пустая папка>`.
//! Список сверяется с чтением того же файла независимой программой.
use fk_core::ground::Brush;
use fk_core::nav::{Draft, Home, Nav};
use fk_core::navmap::NAVI;
use fk_core::place::Site;
use fk_core::plugin::*;
use fk_core::session::*;
use fk_core::world::Spot;

fn group(sig: &fk_core::Sig, recs: &[(u32, Vec<Sub>)]) -> Vec<u8> {
    let mut b = vec![];
    for (id, subs) in recs {
        Rec { h: RecHeader { sig: *sig, flags: 0, form_id: *id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }.write(&mut b);
    }
    [b"GRUP".to_vec(), (b.len() as u32 + 24).to_le_bytes().to_vec(), sig.to_vec(), vec![0; 12], b].concat()
}
fn plate(at: [f32; 3], n: u16, m: u16) -> anyhow::Result<Draft> {
    let mut d = Draft::new(Home::Cell(None));
    for y in 0..=m {
        for x in 0..=n {
            d.add_vertex([at[0] + x as f32 * 128.0, at[1] + y as f32 * 128.0, at[2] + (x * y) as f32])?;
        }
    }
    let v = |x: u16, y: u16| y * (n + 1) + x;
    for y in 0..m {
        for x in 0..n {
            d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)])?;
            d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)])?;
        }
    }
    Ok(d)
}

fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("папка"));
    let name = |n: &str| Sub::new(b"EDID", [n.as_bytes(), b"\0"].concat());
    let mut h = Header::new(false, 1.7);
    h.h.flags = F_ESM;
    let mut o = vec![];
    h.write(&mut o);
    o.extend(group(b"LTEX", &[(0x850, vec![name("Snow")]), (0x851, vec![name("Road")])]));
    o.extend(group(b"DOOR", &[(0x802, vec![name("Gate")])]));
    o.extend(group(b"NAVI", &[(NAVI as u32, vec![Sub::new(b"NVER", 12u32.to_le_bytes().to_vec()), Sub::new(b"NVPP", vec![0; 8])])]));
    std::fs::write(d.join("Skyrim.esm"), o)?;
    let mut s = Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "Ground.esp".into(), light: false, version: 1.7 }, "english")?;
    let id = |s: &Session, n: &str| s.resolve(n).unwrap();
    let (snow, road, gate) = (id(&s, "Snow"), id(&s, "Road"), id(&s, "Gate"));
    let room = s.create_cell("MyRoom")?;
    let land = s.create_world("MyIsland")?;
    for g in [(0, 0), (1, 0), (0, -1)] {
        s.create_land(land, g)?;
    }
    let mut g = s.open_ground(land, &[(0, 0), (1, 0), (0, -1)]);
    let b = Brush { at: [4000.0, 60.0], radius: 900.0, falloff: 0.6 };
    g.raise(&b, 700.0);
    g.paint(&b, Some(snow), 1.0, 0.8);
    g.paint(&Brush { radius: 400.0, ..b }, Some(road), 0.7, 0.9);
    g.tint(&b, [120, 200, 80], 0.5);
    g.set_base([500.0, 500.0], Some(road));
    s.save_ground(&g, "проба")?;
    let one = s.create_nav(Site::Cell(room), &plate([-256.0, -256.0, 0.0], 5, 4)?)?;
    s.create_nav(Site::Cell(room), &plate([900.0, 0.0, 40.0], 1, 1)?)?;
    s.create_nav(Site::World(land), &plate([4096.0 - 512.0, 0.0, 0.0], 4, 8)?)?;
    s.create_nav(Site::World(land), &plate([4096.0, 0.0, 0.0], 2, 8)?)?;
    s.edit_navs(&[one], "флаги", |_, d| { d.set_flag(&[0, 1, 5], fk_core::nav::flag::PREFERRED, true); d.set_flag(&[7], fk_core::nav::flag::WATER, true); d.faces[3].cover = 0x3F; Ok(()) })?;
    let at = |x: f32, y: f32| Spot { pos: [x, y, 0.0], ..Default::default() };
    let (a, b) = (s.place(gate, Site::Cell(room), at(0.0, 200.0))?, s.place(gate, Site::World(land), at(3800.0, 500.0))?);
    s.join_doors(a, b)?;
    let cells: Vec<Key> = [(0, 0), (1, 0)].iter().filter_map(|g| s.grid_cell(land, *g)).collect();
    s.join_navs(&cells)?;
    s.create_region(land, "MyRegion", vec![[0.0, 0.0], [5000.0, 0.0], [5000.0, 4000.0]])?;
    s.save(&d.join("bak"), false)?;

    let s = Session::load(&d, &["Skyrim.esm".into(), "Ground.esp".into()], ActiveSpec::Existing("Ground.esp".into()), "english")?;
    let form = |k: Option<Key>| k.map_or("-".into(), |k| format!("{:06X}:{}", key_id(k), s.plugin(key_plugin(k)).name));
    let n = |v: &[f32]| v.iter().map(|x| format!("{:.3}", *x as f64 + 0.0)).collect::<Vec<_>>().join(" ").replace("-0.000", "0.000");
    let mut out = vec![];
    let nav = |k: Key, x: &Nav| {
        let home = match x.home { Home::Cell(c) => format!("ячейка {}", form(c)), Home::World(w, g) => format!("мир {} {} {}", form(Some(w)), g.0, g.1) };
        let mut l = vec![format!("NAVM {} {home} точек {} треугольников {} решётка {} шаг {} границы {} {} клеток байт {}", form(Some(k)), x.verts.len(), x.tris.len(), x.divisor, n(&x.step), n(&x.min), n(&x.max), x.cells.iter().map(|c| 4 + c.len() * 2).sum::<usize>())];
        l.extend(x.verts.iter().enumerate().map(|(i, v)| format!("NAVM {} т{i} {}", form(Some(k)), n(v))));
        l.extend(x.tris.iter().enumerate().map(|(i, t)| format!("NAVM {} △{i} {:?} {:?} {} {}", form(Some(k)), t.v, t.edge, t.flags, t.cover)));
        l.extend(x.links.iter().enumerate().map(|(i, t)| format!("NAVM {} →{i} {} {} {}", form(Some(k)), t.kind, form(t.mesh), t.tri)));
        l.extend(x.doors.iter().map(|t| format!("NAVM {} дверь {} {} {}", form(Some(k)), t.tri, t.crc, form(t.door))));
        l
    };
    for (k, r) in s.active.records.iter() {
        match &r.h.sig {
            b"NAVM" => out.extend(nav(*k, &s.nav(*k)?)),
            b"LAND" => {
                let l = s.soil(*k).unwrap();
                let c = l.colors.as_ref().map_or(0, |c| c.iter().flatten().map(|x| *x as u64).sum::<u64>());
                out.push(format!("LAND {} высоты {} нормали {} цвета {c}", form(Some(*k)), n(&[l.heights[0], l.heights[1088], l.heights.iter().sum::<f32>()]), l.normals.iter().flatten().map(|x| *x as u8 as u64).sum::<u64>()));
                for (q, p) in l.quads.iter().enumerate() {
                    if p.base.is_some() { out.push(format!("LAND {} ч{q} основа {}", form(Some(*k)), form(p.base))) }
                    out.extend(p.coats.iter().enumerate().map(|(i, c)| format!("LAND {} ч{q} слой {i} {} точек {} сумма {:.2}", form(Some(*k)), form(c.texture), c.weight.iter().filter(|w| **w > 0.0).count(), c.weight.iter().map(|w| *w as f64).sum::<f64>())));
                }
            }
            b"REGN" => { let r = s.region(*k).unwrap(); out.push(format!("REGN {} мир {} области {}", form(Some(*k)), form(r.world), r.areas.iter().map(|a| format!("{}: {}", a.0, n(&a.1.concat()))).collect::<Vec<_>>().join("; "))) }
            b"NAVI" => {
                for x in r.subs()?.iter().filter(|x| x.sig == *b"NVMI") {
                    let d = &x.data;
                    let f = |o: usize| f32::from_bits(u32at(d, o));
                    out.push(format!("NAVI {} место {} доля {:.3} соседей {}", form(s.global(s.active.idx, u32at(d, 0))), n(&[f(8), f(12), f(16)]), f(20), u32at(d, 24)));
                }
            }
            _ => {}
        }
    }
    out.sort();
    out.iter().for_each(|l| println!("{l}"));
    Ok(())
}
