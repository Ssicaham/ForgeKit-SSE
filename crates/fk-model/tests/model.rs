//! Маленькие модели собираются прямо в тесте; настоящие — из папки `FORGEKIT_CORPUS`, если она задана.
use fk_model::assets::{Assets, Source};
use fk_model::dds::{Format, Texture};
use fk_model::nif::{half, Block, Nif, Transform};
use fk_model::scene::{Material, Scene};

#[derive(Default)]
struct W(Vec<u8>);
impl W {
    fn u8(mut self, v: u8) -> W { self.0.push(v); self }
    fn u16(mut self, v: u16) -> W { self.0.extend(v.to_le_bytes()); self }
    fn u32(mut self, v: u32) -> W { self.0.extend(v.to_le_bytes()); self }
    fn i(self, v: i32) -> W { self.u32(v as u32) }
    fn u64(mut self, v: u64) -> W { self.0.extend(v.to_le_bytes()); self }
    fn f(mut self, v: &[f32]) -> W { v.iter().for_each(|x| self.0.extend(x.to_le_bytes())); self }
    fn s(mut self, v: &str) -> W { self = self.u32(v.len() as u32); self.0.extend(v.as_bytes()); self }
    fn raw(mut self, v: &[u8]) -> W { self.0.extend(v); self }
}
const NAMES: [&str; 3] = ["Корень", "Плоскость", "Узел"];
fn av(name: u32, flags: u32, t: [f32; 3], s: f32) -> W {
    W::default().u32(name).u32(0).i(-1).u32(flags).f(&t).f(&[0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]).f(&[s]).i(-1)
}
fn nif(bs: u32, blocks: &[(&str, W)]) -> Vec<u8> {
    let mut w = W::default().raw(b"Gamebryo File Format, Version 20.2.0.7\n").u32(0x1402_0007).u8(1).u32(12).u32(blocks.len() as u32).u32(bs).u8(1).u8(0).u8(1).u8(0).u8(1).u8(0).u16(blocks.len() as u16);
    for b in blocks { w = w.s(b.0) }
    for i in 0..blocks.len() { w = w.u16(i as u16) }
    for b in blocks { w = w.u32(b.1 .0.len() as u32) }
    w = w.u32(NAMES.len() as u32).u32(32);
    for n in NAMES { w = w.s(n) }
    w = w.u32(0);
    for b in blocks { w = w.raw(&b.1 .0) }
    w.u32(1).i(0).0
}
/// Квадрат в формате Special Edition с материалом и двумя текстурами.
fn square(flags: u32) -> Vec<(&'static str, W)> {
    let desc: u64 = 7 | 4 << 8 | 5 << 16 | 6 << 20 | (1 | 2 | 8 | 16) << 44;
    let mut v = W::default();
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        v = v.f(&[x, y, 0.0, 1.0]).u16(if x > 0.0 { 0x3C00 } else { 0 }).u16(0x3800).raw(&[128, 128, 255, 128]).raw(&[255, 128, 128, 128]);
    }
    let v = v.u16(0).u16(1).u16(2).u16(0).u16(2).u16(3);
    vec![
        ("BSFadeNode", av(0, 14, [0.0, 0.0, 10.0], 2.0).u32(1).i(1).u32(0)),
        ("BSTriShape", av(1, flags, [1.0, 0.0, 0.0], 1.0).f(&[0.0; 4]).i(-1).i(2).i(4).u64(desc).u16(2).u16(4).u32(v.0.len() as u32).raw(&v.0).u32(0)),
        ("BSLightingShaderProperty", W::default().u32(1).u32(u32::MAX).u32(0).i(-1).u32(0x8240_0301).u32(0x8021).f(&[0.0, 0.0, 1.0, 1.0]).i(3).f(&[0.0, 0.0, 0.0, 1.0]).u32(3).f(&[1.0, 0.0, 80.0, 1.0, 1.0, 1.0, 1.5, 0.3, 2.0, 0.75])),
        ("BSShaderTextureSet", W::default().u32(2).s("textures\\a.dds").s("textures\\a_n.dds")),
        ("NiAlphaProperty", W::default().u32(u32::MAX).u32(0).i(-1).u16(4844).u8(128)),
        ("НезнакомыйБлок", W::default().u32(7)),
    ]
}

/// У материалов PBR светится то, у чего есть карта свечения; остальные признаки читаются как в файле.
#[test]
fn pbr_material_glows_by_its_map() {
    let look = |flags: u32, glow: &str| {
        let mut b = square(14);
        b[2].1 = W::default().u32(0).u32(u32::MAX).u32(0).i(-1).u32(0x8240_0301).u32(flags).f(&[0.0, 0.0, 1.0, 1.0]).i(3).f(&[1.0, 1.0, 1.0, 1.0]).u32(3).f(&[1.0, 0.0, 0.04, 1.0, 1.0, 1.0, 1.0, 1.0, 0.25]);
        b[3].1 = W::default().u32(3).s("textures\\pbr\\a.dds").s("textures\\pbr\\a_n.dds").s(glow);
        let s = Scene::new(&Nif::read(&nif(100, &b)).unwrap());
        let Material::Lighting { p, .. } = &s.meshes[0].material else { panic!() };
        (p.pbr(), p.flags[1], p.glossiness)
    };
    assert_eq!(look(0x0080_8021, "textures\\pbr\\a_g.dds"), (true, 0x0080_8061, 0.04));
    assert_eq!(look(0x0080_8021, ""), (true, 0x0080_8021, 0.04));
    assert_eq!(look(0x8021, "textures\\a_g.dds"), (false, 0x8021, 0.04));
}

#[test]
fn special_edition_shape_is_read() {
    let n = Nif::read(&nif(100, &square(14))).unwrap();
    assert!(n.unread.is_empty() && n.broken.is_empty() && matches!(n.blocks[5], Block::Other), "{:?} {:?}", n.unread, n.broken);
    let s = Scene::new(&n);
    assert!(s.notes.is_empty(), "{:?}", s.notes);
    let m = &s.meshes[0];
    assert_eq!((m.name.as_str(), m.tris.as_slice(), m.alpha), ("Плоскость", &[[0, 1, 2], [0, 2, 3]][..], Some((4844, 128))));
    assert_eq!((m.verts.uv[1], m.verts.bitangent[0][0], m.verts.tangent[0][0], m.verts.normal[0][2]), ([1.0, 0.5], 1.0, 1.0, 1.0));
    // У корня поворот, масштаб 2 и подъём на 10, но их игра не читает; у формы свои сдвиг и поворот на 90° вокруг Z.
    assert_eq!(m.placed()[0], [1.0, 0.0, 0.0]);
    assert_eq!(m.placed()[1], [1.0, 1.0, 0.0]);
    let Material::Lighting { p, textures } = &m.material else { panic!() };
    assert_eq!((p.kind, p.glossiness, p.specular_mult, p.extra.as_slice(), textures.len()), (1, 80.0, 1.5, &[0.75][..], 2));
    // Скрытое в самом файле не показывается.
    assert!(Scene::new(&Nif::read(&nif(100, &square(15))).unwrap()).meshes.is_empty());
}

/// Стадию разрушения выбирает её номер, а не флаг: у баррикад игры скрыты все, у бревна лесопилки — только разбитые.
#[test]
fn the_whole_stage_is_shown_whatever_the_flag_says() {
    let look = |flags: u32, stages: [u8; 3]| {
        let mut v = square(14);
        v[0].1 = av(0, 14, [0.0; 3], 1.0).u32(1).i(6).u32(0);
        v.push(("BSDamageStage", av(2, flags, [0.0; 3], 1.0).u32(1).i(1).u32(0).raw(&stages)));
        let n = Nif::read(&nif(100, &v)).unwrap();
        assert!(n.broken.is_empty() && n.unread.len() <= 1, "{:?} {:?}", n.unread, n.broken);
        Scene::new(&n).meshes.len()
    };
    assert_eq!([look(15, [0, 0, 0]), look(14, [0, 0, 0]), look(15, [0, 1, 0])], [1; 3]);
    assert_eq!([look(15, [1, 1, 0]), look(14, [1, 3, 0])], [0; 2]);
}

#[test]
fn old_strips_become_triangles() {
    let pos: Vec<f32> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]].concat();
    let data = W::default().i(0).u16(4).u16(0).u8(1).f(&pos).u16(1).u32(0).u8(0).f(&[0.0; 4]).u8(0).f(&[0.0; 8]).u16(0).i(-1).u16(2).u16(1).u16(4).u8(1).u16(0).u16(1).u16(2).u16(3);
    let shape = av(1, 14, [0.0; 3], 1.0).i(1).i(-1).u32(0).i(-1).u8(0).i(-1).i(-1);
    let n = Nif::read(&nif(83, &[("NiTriStrips", shape), ("NiTriStripsData", data)])).unwrap();
    assert!(n.unread.is_empty() && n.broken.is_empty(), "{:?} {:?}", n.unread, n.broken);
    // Обход у обоих треугольников одинаковый.
    let Block::Geometry { tris, .. } = &n.blocks[1] else { panic!() };
    assert_eq!(*tris, [[0, 1, 2], [2, 1, 3]]);
    // Форма без материала — служебная, её не видно.
    let s = Scene::new(&n);
    assert!(s.meshes.is_empty() && s.notes.is_empty());
}

#[test]
fn damaged_models_do_not_panic() {
    // Петля из узлов и ссылка в никуда.
    let looped = nif(100, &[("NiNode", av(0, 14, [0.0; 3], 1.0).u32(2).i(0).i(77).u32(0))]);
    assert!(Scene::new(&Nif::read(&looped).unwrap()).meshes.is_empty());
    let good = nif(100, &square(14));
    for i in 0..good.len() {
        let _ = Nif::read(&good[..i]).map(|n| Scene::new(&n));
        for x in [0, 1, 0x7F, 0xFF] {
            let mut b = good.clone();
            b[i] = x;
            let _ = Nif::read(&b).map(|n| Scene::new(&n).meshes.iter().map(|m| m.placed().len()).sum::<usize>());
        }
    }
    assert!(Nif::read(b"").is_err() && Nif::read(b"Gamebryo File Format, Version 20.2.0.7\n").is_err());
}

#[test]
fn numbers_and_transforms() {
    assert_eq!([0x3C00, 0xBC00, 0x3800, 0x0001, 0x7BFF, 0].map(half), [1.0, -1.0, 0.5, 5.960_464_5e-8, 65504.0, 0.0]);
    assert!(half(0x7C00).is_infinite() && half(0x7E00).is_nan());
    let a = Transform { t: [1.0, 2.0, 3.0], r: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], s: 2.0 };
    let b = Transform { t: [5.0, 0.0, 0.0], r: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]], s: 0.5 };
    let p = [0.5, -1.0, 4.0];
    assert_eq!(a.then(&b).point(p), a.point(b.point(p)));
}

fn dds(w: u32, h: u32, mips: u32, pf: u32, cc: &[u8; 4], bits: u32, masks: [u32; 4], caps2: u32, body: &[u8]) -> Vec<u8> {
    let mut d = W::default().raw(b"DDS ").u32(124).u32(0x1007).u32(h).u32(w).u32(0).u32(0).u32(mips).raw(&[0; 44]).u32(32).u32(pf).raw(cc).u32(bits);
    for m in masks { d = d.u32(m) }
    d.u32(0x1000).u32(caps2).raw(&[0; 12]).raw(body).0
}

#[test]
fn textures_are_read() {
    let t = Texture::read(&dds(8, 4, 4, 4, b"DXT5", 0, [0; 4], 0, &[7; 32 + 16 + 16 + 16])).unwrap();
    assert_eq!((t.format, t.mips, t.levels().iter().map(|l| (l.0, l.1, l.3.len())).collect::<Vec<_>>()), (Format::Bc3, 4, vec![(8, 4, 32), (4, 2, 16), (2, 1, 16), (1, 1, 16)]));
    // Обещано четыре уровня, а в файле два целых.
    assert_eq!(Texture::read(&dds(8, 4, 4, 4, b"DXT5", 0, [0; 4], 0, &[7; 50])).unwrap().mips, 2);
    // 24 бита, порядок синий-зелёный-красный; серая 8 бит; 16 бит 5-6-5.
    assert_eq!(Texture::read(&dds(1, 1, 0, 0x40, &[0; 4], 24, [0xFF_0000, 0xFF00, 0xFF, 0], 0, &[1, 2, 3])).unwrap().data, [3, 2, 1, 255]);
    assert_eq!(Texture::read(&dds(1, 1, 1, 0x2_0000, &[0; 4], 8, [0xFF, 0, 0, 0], 0, &[9])).unwrap().data, [9, 9, 9, 255]);
    assert_eq!(Texture::read(&dds(1, 1, 1, 0x40, &[0; 4], 16, [0xF800, 0x7E0, 0x1F, 0], 0, &[0xFF, 0xFF])).unwrap().data, [255; 4]);
    let cube = Texture::read(&dds(4, 4, 1, 4, b"DXT1", 0, [0; 4], 0xFE00, &[1; 48])).unwrap();
    assert_eq!((cube.faces, cube.levels().len()), (6, 6));
    for bad in [dds(0, 4, 1, 4, b"DXT1", 0, [0; 4], 0, &[]), dds(4, 4, 1, 4, b"DXT1", 0, [0; 4], 0, &[1; 7]), dds(4, 4, 1, 4, b"XXXX", 0, [0; 4], 0, &[1; 64]), b"DDS ".to_vec()] {
        assert!(Texture::read(&bad).is_err());
    }
}

/// Архив версии 105 без сжатия.
fn bsa(files: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let (names, dirs): (usize, usize) = (files.iter().map(|f| f.1.len() + 1).sum(), files.iter().map(|f| f.0.len() + 2).sum());
    let mut data = 36 + files.len() * 24 + dirs + files.len() * 16 + names;
    let mut w = W::default().raw(b"BSA\0").u32(105).u32(36).u32(3).u32(files.len() as u32).u32(files.len() as u32).u32(0).u32(names as u32).u32(0);
    for _ in files { w = w.u64(0).u32(1).u32(0).u64(0) }
    for f in files { w = w.u8(f.0.len() as u8 + 1).raw(f.0.as_bytes()).u8(0).u64(0).u32(f.2.len() as u32).u32(data as u32); data += f.2.len() }
    for f in files { w = w.raw(f.1.as_bytes()).u8(0) }
    for f in files { w = w.raw(f.2) }
    w.0
}

#[test]
fn loose_files_win_and_later_archives_win() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let put = |n: &str, b: &[u8]| { let p = d.join(n); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, b).unwrap() };
    put("Skyrim - Meshes0.bsa", &bsa(&[("meshes", "a.nif", b"game"), ("meshes\\x", "b.nif", b"game")]));
    put("Second.bsa", &bsa(&[("meshes", "a.nif", b"second")]));
    put("First - Textures.bsa", &bsa(&[("meshes", "a.nif", b"first"), ("textures", "t.dds", b"first")]));
    put("Unused.bsa", &bsa(&[("meshes", "a.nif", b"unused")]));
    put("Broken.bsa", b"BSA\0");
    put("Meshes/X/C.NIF", b"loose");
    let a = Assets::open(d, &["First.esp".into(), "Second.esp".into(), "Broken.esp".into()]);
    let read = |p: &str| a.read(p).unwrap().map(|b| String::from_utf8(b).unwrap());
    assert_eq!(read("meshes\\a.nif").as_deref(), Some("second"));
    assert_eq!(read("meshes\\x\\b.nif").as_deref(), Some("game"));
    assert_eq!(read("meshes\\x\\c.nif").as_deref(), Some("loose"));
    assert_eq!((read("meshes\\no.nif"), read("meshes\\..\\..\\etc")), (None, None));
    assert_eq!(a.find("textures\\t.dds"), Some(Source::Archive("First - Textures.bsa".into())));
    assert_eq!(a.warnings.len(), 1);
    assert_eq!(a.list("meshes\\x\\", ".nif"), ["meshes\\x\\b.nif", "meshes\\x\\c.nif"]);
    assert!(a.list("meshes\\нет\\", ".nif").is_empty());
    for (p, want) in [("Architecture/Farm.NIF", "meshes\\architecture\\farm.nif"), ("Data\\Meshes\\a.nif", "meshes\\a.nif"), ("c:\\games\\Data\\meshes\\a.nif", "meshes\\a.nif")] {
        assert_eq!(Assets::normal(p, "meshes"), want);
    }
}

/// Лицо: места вершин лежат в самой форме, всё остальное — в разделах кожи, а раздел знает свою часть тела.
#[test]
fn face_is_put_together_from_two_blocks() {
    let desc: u64 = 6 | 1 << 16 | 2 << 20 | 3 << 28 | (2 | 8 | 16 | 64) << 44;
    let mut v = W::default();
    for i in 0..4u32 {
        v = v.u16(0x3C00).u16(0x3800).raw(&[128, 128, 255, 128]).raw(&[255, 128, 128, 128]).u16(0x3C00).u16(0).u16(0).u16(0).raw(&[(i / 2) as u8, 0, 0, 0]);
    }
    let part = |map: [u16; 3], tri: [u16; 3]| {
        let mut w = W::default().u16(3).u16(1).u16(1).u16(0).u16(1).u16(0).u8(1);
        for m in map { w = w.u16(m) }
        // Весов нет, треугольник внутри раздела, номеров костей нет, затем он же в общей нумерации.
        w = w.u8(0).u8(1).u16(0).u16(1).u16(2).u8(0).u16(0).u64(desc);
        for t in tri { w = w.u16(t) }
        w
    };
    let bone = |z: f32| W::default().f(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).f(&[0.0, 0.0, z]).f(&[1.0]).f(&[0.0; 4]).u16(0);
    let blocks = [
        ("BSFadeNode", av(0, 14, [0.0; 3], 1.0).u32(1).i(1).u32(0)),
        ("BSDynamicTriShape", av(1, 14, [0.0; 3], 1.0).f(&[0.0; 4]).i(2).i(5).i(-1).u64(desc).u16(0).u16(4).u32(0).u32(0).u32(64)
            .f(&[0.0, 0.0, 0.0, 0.5]).f(&[1.0, 0.0, 0.0, 0.5]).f(&[1.0, 1.0, 0.0, 0.5]).f(&[0.0, 1.0, 0.0, 0.5])),
        ("BSDismemberSkinInstance", W::default().i(3).i(4).i(0).u32(2).i(0).i(6).u32(2).u16(257).u16(130).u16(257).u16(143)),
        ("NiSkinData", W::default().raw(&bone(0.0).0[..52]).u32(2).u8(0).raw(&bone(5.0).0).raw(&bone(7.0).0)),
        ("NiSkinPartition", W::default().u32(2).u32(v.0.len() as u32).u32(24).u64(desc).raw(&v.0).raw(&part([0, 1, 2], [0, 1, 2]).0).raw(&part([0, 2, 3], [0, 2, 3]).0)),
        ("BSLightingShaderProperty", W::default().u32(0).u32(u32::MAX).u32(0).i(-1).u32(0x8240_0301).u32(0x8021).f(&[0.0, 0.0, 1.0, 1.0]).i(-1).f(&[0.0, 0.0, 0.0, 1.0]).u32(3).f(&[1.0, 0.0, 80.0, 1.0, 1.0, 1.0, 1.5, 0.3, 2.0])),
        ("NiNode", av(2, 14, [0.0; 3], 1.0).u32(0).u32(0)),
    ];
    let n = Nif::read(&nif(100, &blocks)).unwrap();
    assert!(n.unread.is_empty() && n.broken.is_empty(), "{:?} {:?}", n.unread, n.broken);
    let s = Scene::new(&n);
    let m = &s.meshes[0];
    assert_eq!((m.tris.as_slice(), m.parts.as_slice()), (&[[0, 1, 2], [0, 2, 3]][..], &[(130, 1), (143, 1)][..]));
    assert_eq!((m.verts.pos[2], m.verts.uv.len(), m.verts.normal.len(), m.verts.bitangent[0][0]), ([1.0, 1.0, 0.0], 4, 4, 0.5));
    assert_eq!(m.bones.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Корень", "Узел"]);
    // Первые две вершины держит одна кость, остальные — другая (узел «Узел» стоит вне дерева, место его неизвестно).
    assert_eq!((m.placed()[1][2], m.bones[1].rest.is_none()), (5.0, true));
}

/// Все модели чужих модов: разбор сходится с размером каждого блока.
#[test]
fn corpus_blocks_match_their_sizes() {
    let Ok(d) = std::env::var("FORGEKIT_CORPUS") else { return };
    let mut dirs = vec![std::path::PathBuf::from(d)];
    let (mut files, mut blocks, mut meshes, mut skipped) = (0, 0, 0, vec![]);
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) {
                match Nif::read(&std::fs::read(&p).unwrap()) {
                    Ok(n) => {
                        assert!(n.unread.is_empty() && n.broken.is_empty(), "{}: {:?} {:?}", p.display(), n.unread, n.broken);
                        (files, blocks, meshes) = (files + 1, blocks + n.blocks.len(), meshes + Scene::new(&n).meshes.len());
                    }
                    Err(e) => skipped.push(format!("{}: {e:#}", p.file_name().unwrap().to_string_lossy())),
                }
            }
        }
    }
    println!("моделей {files}, блоков {blocks}, форм {meshes}, пропущено {skipped:?}");
    assert!(files > 1000 && skipped.len() <= 1);
}

/// Скрипт, у которого есть только заголовок и таблица слов.
fn words(list: &[&str]) -> Vec<u8> {
    let s = |t: &str| [&(t.len() as u16).to_be_bytes()[..], t.as_bytes()].concat();
    let mut b = 0xFA57_C0DEu32.to_be_bytes().to_vec();
    b.extend([3, 2, 0, 1]);
    b.extend([0; 8]);
    for t in ["a.psc", "", ""] { b.extend(s(t)) }
    b.extend((list.len() as u16).to_be_bytes());
    for t in list { b.extend(s(t)) }
    b
}

#[test]
fn a_mod_is_packed_with_everything_it_needs_and_nothing_else() {
    use fk_core::bsa::{self, Bsa, From};
    use fk_core::plugin::{Header, Rec, RecHeader, Sub, encode_subs, F_ESM};
    use fk_core::session::{key, ActiveSpec, EOp, EVal, Session};
    use fk_core::tree::Val;
    use fk_model::needs::{archives, gather, How};
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    // Мастер с одним NPC и архивы игры.
    let z = |s: &str| [s.as_bytes(), b"\0"].concat();
    let npc = Rec { h: RecHeader { sig: *b"NPC_", flags: 0, form_id: 0x13BBD, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(&[Sub::new(b"EDID", z("Balgruuf")), Sub::new(b"ACBS", vec![0; 24]), Sub::new(b"DNAM", vec![0; 52])]).into() };
    let mut body = vec![];
    npc.write(&mut body);
    let mut h = Header::new(false, 1.7);
    h.h.flags = F_ESM;
    let mut o = vec![];
    h.write(&mut o);
    o.extend(b"GRUP");
    o.extend((body.len() as u32 + 24).to_le_bytes());
    o.extend(b"NPC_");
    o.extend([0; 12]);
    o.extend(body);
    std::fs::write(d.join("Skyrim.esm"), o).unwrap();
    let any = |p: &str| (p.to_string(), From::Bytes(b"x".to_vec()));
    bsa::write(&d.join("Skyrim - Meshes0.bsa"), &[any("meshes\\weapons\\iron\\sword.nif"), any("meshes\\weapons\\iron\\axe.nif"), any("textures\\a_n.dds"), any("scripts\\actor.pex")], true, &|_| true).unwrap();
    bsa::write(&d.join("Mod.bsa"), &[any("meshes\\my\\old.nif"), any("meshes\\my\\sword.nif")], true, &|_| true).unwrap();
    // Отдельные файлы: нужные и посторонние.
    let put = |p: &str, b: &[u8]| {
        let p = d.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    };
    let model = nif(100, &square(14));
    put("meshes/My/Sword.nif", &model);
    put("meshes/weapons/iron/sword.nif", &model);
    put("meshes/lod/my_lod.nif", &model);
    put("meshes/other/stranger.nif", &model);
    put("textures/a.dds", b"dds");
    put("scripts/MyScript.pex", &words(&["Actor", "MyHelper", "onHit"]));
    put("scripts/myhelper.pex", &words(&["MyScript"]));
    put("scripts/Stranger.pex", &words(&[]));
    put("source/scripts/MyScript.psc", b"psc");
    put("sound/voice/Mod.esp/FemaleNord/q_t_00000800_1.fuz", b"fuz");
    // Заготовки рядом с готовым .fuz в архив не идут, а звук без .fuz — идёт.
    put("sound/voice/Mod.esp/FemaleNord/q_t_00000800_1.wav", b"wav");
    put("sound/voice/Mod.esp/FemaleNord/q_t_00000800_1.lip", b"lip");
    put("sound/voice/Mod.esp/FemaleNord/q_t_00000801_1.wav", b"wav");
    put("sound/voice/Other.esp/FemaleNord/q_t_00000800_1.fuz", b"fuz");
    put("meshes/actors/character/facegendata/facegeom/Skyrim.esm/00013BBD.nif", &model);
    put("textures/actors/character/facegendata/facetint/Skyrim.esm/00013BBD.dds", b"dds");
    put("textures/actors/character/facegendata/facetint/Skyrim.esm/00013BBE.dds", b"dds");
    put("textures/book/pic.dds", b"dds");
    put("seq/Mod.seq", &[0, 8, 0, 1]);
    let order = vec!["Skyrim.esm".to_string()];
    let mut s = Session::load(d, &order, ActiveSpec::New { name: "Mod.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let set = |s: &mut Session, k, p: &str, v: &str| s.edit(k, &[EOp::Set(p.into(), EVal::Val(Val::Str(v.into())))]).unwrap();
    let arm = |s: &mut Session, id: &str, m: &str| {
        let k = s.create(*b"WEAP", id).unwrap();
        let _ = s.edit(k, &[EOp::Add("Model".into())]);
        set(s, k, "Model", m);
        k
    };
    let sword = arm(&mut s, "MySword", "My\\Sword.nif");
    s.edit(sword, &[EOp::AddScript("Scripts".into(), "MyScript".into())]).unwrap();
    arm(&mut s, "MyIron", "weapons/iron/Sword.nif");
    arm(&mut s, "MyAxe", "Weapons\\Iron\\Axe.nif");
    arm(&mut s, "MyLost", "My\\Lost.nif");
    let far = s.create(*b"STAT", "MyFar").unwrap();
    let _ = s.edit(far, &[EOp::Add("DistantLOD".into())]);
    let mut path = b"LOD\\My_lod.nif".to_vec();
    path.resize(260, 0);
    s.edit(far, &[EOp::Set("DistantLOD.Level0".into(), EVal::Val(Val::Bytes(path)))]).unwrap();
    let book = s.create(*b"BOOK", "MyBook").unwrap();
    let _ = s.edit(book, &[EOp::Add("Description".into())]);
    set(&mut s, book, "Description", "Текст <img src='img://Textures/Book/pic.dds' width='1'>");
    s.make_override(&[key(0, 0x13BBD)]).unwrap();
    let plugins = vec!["Skyrim.esm".to_string(), "Mod.esp".to_string()];
    let n = gather(&s, d, &plugins, "Mod.esp", true).unwrap();
    let got: Vec<(&str, &How)> = n.list.iter().map(|x| (x.path.as_str(), &x.how)).collect();
    let (loose, over, inside) = (How::Loose, How::Over("Skyrim - Meshes0.bsa".into()), How::Inside("Mod.bsa".into()));
    assert_eq!(got, [
        ("meshes\\actors\\character\\facegendata\\facegeom\\skyrim.esm\\00013bbd.nif", &loose),
        ("meshes\\lod\\my_lod.nif", &loose),
        ("meshes\\my\\old.nif", &inside),
        ("meshes\\my\\sword.nif", &loose),
        ("meshes\\weapons\\iron\\sword.nif", &over),
        ("scripts\\myhelper.pex", &loose),
        ("scripts\\myscript.pex", &loose),
        ("seq\\mod.seq", &loose),
        ("sound\\voice\\mod.esp\\femalenord\\q_t_00000800_1.fuz", &loose),
        ("sound\\voice\\mod.esp\\femalenord\\q_t_00000801_1.wav", &loose),
        ("source\\scripts\\myscript.psc", &loose),
        ("textures\\a.dds", &loose),
        ("textures\\actors\\character\\facegendata\\facetint\\skyrim.esm\\00013bbd.dds", &loose),
        ("textures\\book\\pic.dds", &loose),
    ]);
    assert_eq!(n.missing.len(), 1, "{:?}", n.missing);
    assert!(n.missing[0].0 == "meshes\\my\\lost.nif" && n.missing[0].1.contains("MyLost"));
    assert!(n.notes.is_empty(), "{:?}", n.notes);
    assert_eq!(n.list[3].size, model.len() as u64);
    // Архив пишется поверх прежнего, из которого сам берёт один файл.
    let files: Vec<(String, From)> = n.list.iter().map(|x| (x.path.clone(), x.from.clone())).collect();
    drop(n);
    let to = d.join(&archives("Mod.esp")[0]);
    bsa::write(&to, &files, true, &|_| true).unwrap();
    let b = Bsa::open(&to).unwrap();
    assert_eq!((b.names().count(), b.read("meshes\\my\\old.nif").unwrap().unwrap(), b.read("meshes\\my\\sword.nif").unwrap().unwrap()), (14, b"x".to_vec(), model));
}

#[test]
fn a_model_is_written_back_byte_for_byte() {
    use fk_model::nif::raw::Raw;
    let b = nif(100, &square(14));
    let r = Raw::read(&b).unwrap();
    // Длина самой длинной строки в этом файле записана с запасом, поэтому сравнивается содержимое.
    assert!(Raw::read(&r.write()).unwrap() == r && r.blocks.len() == 6 && r.strings.len() == 3);
    assert!((0..b.len()).step_by(7).all(|n| Raw::read(&b[..n]).is_err()), "обрезанный файл не падает");
    let Ok(dir) = std::env::var("FORGEKIT_CORPUS") else { return };
    let (mut todo, mut all) = (vec![std::path::PathBuf::from(dir)], vec![]);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { todo.push(p) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) { all.push(p) }
        }
    }
    let check = |part: &[std::path::PathBuf]| -> (usize, Vec<std::path::PathBuf>) {
        let (mut same, mut odd) = (0, vec![]);
        for p in part {
            let b = std::fs::read(p).unwrap();
            let Ok(r) = Raw::read(&b) else { continue };
            // CK пишет новый файл поверх более длинного и не обрезает его: за концом модели бывает хвост прежней.
            if b.starts_with(&r.write()) { same += 1 } else { odd.push(p.clone()) }
        }
        (same, odd)
    };
    let (mut same, mut odd) = (0, vec![]);
    std::thread::scope(|t| {
        let run: Vec<_> = all.chunks(all.len() / 8 + 1).map(|c| t.spawn(move || check(c))).collect();
        for r in run { let (s, o) = r.join().unwrap(); same += s; odd.extend(o) }
    });
    println!("переписано без изменений: {same}, отличаются {}: {:?}", odd.len(), odd.iter().take(4).collect::<Vec<_>>());
    assert!(same > 100 && odd.is_empty());
}
