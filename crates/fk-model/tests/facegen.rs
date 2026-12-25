//! Сборка головы по записи: морфы, текстуры, кости, окраска.
mod common;
use common::{part, tri};
use fk_core::face::{Bit, Face, Layer};
use fk_model::assets::Assets;
use fk_model::dds::{Format, Texture};
use fk_model::facegen::{apart, pack, pack_plain, weights, Shop, SIDE};
use fk_model::nif::{Block, Nif};

const POINTS: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

fn face() -> Face {
    let set = |a: &str| Some(["a", "n", "", "sk", "detail", "", "", "s"].map(|x| format!("{a}\\{x}.dds")));
    Face {
        plugin: "My.esp".into(), id: 0x800, weight: 25.0, race: "NordRaceVampire".into(), kin: "NordRace".into(), vampire: true, shapes: [2, -1, 0, -1],
        bits: vec![
            Bit { name: "MyHead".into(), kind: 1, path: "my\\head.nif".into(), morphs: ["my\\races.tri".into(), "my\\head.tri".into(), "my\\chargen.tri".into()], textures: set("face"), ..Default::default() },
            Bit { name: "MyHair".into(), kind: 3, path: "my\\hair.nif".into(), textures: set("hair"), ..Default::default() },
        ],
        // Нос короче наполовину, челюсть вниз на четверть; девятнадцатое число — метка «не задано».
        sliders: { let mut v = vec![0.0; 19]; (v[0], v[2], v[18]) = (-0.5, 0.25, f32::MAX); v },
        layers: vec![Layer { index: 1, kind: 6, mask: "none.dds".into(), color: [200, 100, 50, 0], value: 1.0, preset: 0 }, Layer { index: 2, kind: 7, mask: "my\\mask.dds".into(), color: [0, 0, 0, 0], value: 0.5, preset: 0 }],
        hair: Some([51, 0, 102]), ..Default::default()
    }
}
fn data() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let put = |p: &str, b: &[u8]| { let p = t.path().join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, b).unwrap() };
    put("meshes/my/head.nif", &part(4, &POINTS));
    put("meshes/my/hair.nif", &part(6, &POINTS));
    put("meshes/my/races.tri", &tri(3, &[("OrcRace", [9000, 0, 0]), ("NordRace", [100, 0, 0])]));
    put("meshes/my/head.tri", &tri(3, &[("Aah", [9000, 0, 0]), ("SkinnyMorph", [0, 100, 0])]));
    put("meshes/my/chargen.tri", &tri(3, &[("NoseShort", [0, 0, 100]), ("NoseLong", [9000, 0, 0]), ("JawDown", [0, 0, 1000]), ("JawUp", [9000, 0, 0]), ("NoseType2", [0, 10, 0]), ("NoseType3", [9000, 0, 0]), ("MyHead-VampireMorph", [1000, 0, 0])]));
    // Маска: левая половина белая, правая чёрная.
    put("textures/my/mask.dds", &pack_plain(&(0..SIDE * SIDE).map(|i| [if i % SIDE < SIDE / 2 { 255 } else { 0 }; 4]).collect::<Vec<_>>()));
    t
}

#[test]
fn a_head_is_built_by_the_record() {
    let t = data();
    let a = Assets::open(t.path(), &[]);
    let shop = Shop::new(&a);
    let f = face();
    let names: Vec<String> = weights(&f).iter().map(|w| format!("{}:{}={:.2}", w.0, w.1, w.2)).collect();
    assert_eq!(names, ["0:NordRace=1.00", "1:SkinnyMorph=0.75", "2:VampireMorph=1.00", "2:NoseShort=0.50", "2:JawDown=0.25", "2:NoseType2=1.00"]);
    let b = shop.head(&f).unwrap();
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    let n = Nif::read(&b.nif).unwrap();
    assert!(n.unread.is_empty() && n.broken.is_empty(), "{:?} {:?}", n.unread, n.broken);
    assert_eq!(n.names, ["00000800.NIF", "NPC Head [Head]", "BSFaceGenNiNodeSkinned", "MyHead", "MyHair"]);
    let kinds: Vec<&str> = n.kinds.iter().map(|k| k.as_str()).collect();
    let one = ["BSDynamicTriShape", "BSDismemberSkinInstance", "NiSkinData", "NiSkinPartition", "BSLightingShaderProperty", "BSShaderTextureSet"];
    assert_eq!(kinds, [&["BSFadeNode", "NiNode", "NiNode"][..], &one, &one].concat());
    let shapes: Vec<_> = n.blocks.iter().filter_map(|b| if let Block::Shape(s) = b { Some(s) } else { None }).collect();
    // Раса 1, клыки 10, худоба 0,75, нос 0,1 и 0,5, челюсть 2,5.
    let want = [11.0, 0.85, 3.0];
    assert!(shapes[0].verts.pos.iter().zip(POINTS).all(|(p, q)| (0..3).all(|i| (p[i] - q[i] - want[i]).abs() < 1e-4)), "{:?}", shapes[0].verts.pos);
    assert_eq!((shapes[1].verts.pos.as_slice(), shapes[0].side.as_slice(), shapes[0].av.tr.t), (&POINTS[..], &[0.5; 3][..], [0.0, 0.0, 120.0]));
    let Block::SkinInstance { root, bones, parts, .. } = &n.blocks[4] else { panic!() };
    assert_eq!((*root, bones.as_slice(), parts.as_slice()), (2, &[1][..], &[230][..]));
    let (Block::Textures(face), Block::Textures(hair)) = (&n.blocks[8], &n.blocks[14]) else { panic!() };
    assert_eq!(face[..8], ["face\\a.dds", "face\\n.dds", "face\\sk.dds", "face\\detail.dds", "", "", "data\\Textures\\Actors\\Character\\FaceGenData\\FaceTint\\My.esp\\00000800.dds", ""]);
    assert_eq!(hair[..3], ["hair\\a.dds", "textures\\old_n.dds", ""]);
    let Block::Lighting(l) = &n.blocks[13] else { panic!() };
    assert_eq!(l.extra, [0.4, 0.0, 0.8]);
    // Та же запись даёт ту же голову, другой ползунок — другую.
    assert_eq!(apart(&b.nif, &shop.head(&f).unwrap().nif), Some(0.0));
    let mut g = f.clone();
    g.sliders[0] = -1.0;
    assert!((apart(&b.nif, &shop.head(&g).unwrap().nif).unwrap() - 0.5).abs() < 1e-4);
    g.bits.pop();
    assert_eq!(apart(&b.nif, &shop.head(&g).unwrap().nif), None);
}
#[test]
fn lost_files_are_named_and_the_rest_is_built() {
    let t = data();
    std::fs::remove_file(t.path().join("meshes/my/hair.nif")).unwrap();
    std::fs::remove_file(t.path().join("meshes/my/races.tri")).unwrap();
    std::fs::write(t.path().join("meshes/my/head.tri"), tri(5, &[("SkinnyMorph", [1, 1, 1])])).unwrap();
    let a = Assets::open(t.path(), &[]);
    let b = Shop::new(&a).head(&face()).unwrap();
    assert!(b.notes.len() == 3 && b.notes[0].contains("races.tri") && b.notes[1].contains("hair.nif") && b.notes[2].contains("другой модели"), "{:?}", b.notes);
    std::fs::remove_file(t.path().join("meshes/my/head.nif")).unwrap();
    let a = Assets::open(t.path(), &[]);
    assert!(format!("{:#}", Shop::new(&a).head(&face()).err().unwrap()).contains("head.nif"));
}
#[test]
fn the_tint_is_layered_and_packed_like_the_games_own() {
    let t = data();
    let a = Assets::open(t.path(), &[]);
    let (dots, notes) = Shop::new(&a).skin(&face());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!((dots[SIDE - 1], dots[0]), ([200, 100, 50, 255], [100, 50, 25, 255]));
    let b = pack(dots.clone());
    // Девять уровней DXT5 от 512 до 2 точек.
    assert_eq!(b.len(), 128 + (1..=9).map(|i| (1usize << i).div_ceil(4).pow(2) * 16).sum::<usize>());
    let p = Texture::read(&b).unwrap();
    assert_eq!((p.format, p.width, p.mips), (Format::Bc3, SIDE, 9));
    let far = p.pixels().unwrap().iter().zip(&dots).map(|(p, q)| (0..4).map(|i| p[i].abs_diff(q[i])).max().unwrap()).max().unwrap();
    assert!(far <= 6, "сжатие ушло на {far}");
}
