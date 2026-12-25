//! Лист образцов: `sheet <Data> <картинка.png> <столбцов> <модель>…`. Отсутствующие модели пропускаются.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use fk_model::{assets::Assets, nif::Nif, scene::Scene};
    let a: Vec<String> = std::env::args().collect();
    let data = Assets::open(std::path::Path::new(&a[1]), &[]);
    let cols: usize = a[3].parse()?;
    let bsa = std::path::Path::new(&a[1]).join("Skyrim - Shaders.bsa");
    let pack = fk_core::bsa::Bsa::open(&bsa)?.read("shadersfx\\shaders011.fxp")?.context("нет shaders011.fxp")?;
    let mut r = fk_render::Renderer::new(false, Some(std::sync::Arc::new(fk_render::fxp::Pack::read(pack)?)))?;
    let (w, h) = (360usize, 300usize);
    let mut cells = vec![];
    for name in &a[4..] {
        let Some(b) = data.read(&Assets::normal(name, "meshes"))? else {
            println!("нет: {name}");
            continue;
        };
        let n = Nif::read(&b)?;
        let mut s = Scene::new(&n);
        if std::env::var("DETAILS").is_ok() {
            use fk_model::nif::Block;
            let (at, _) = fk_model::scene::walk(&n, &Default::default(), &Default::default(), &Default::default());
            let who = |r: i32| match n.get(r) {
                Some(Block::Node { av, .. }) => format!("узел «{}»", av.o.name),
                Some(Block::Shape(x)) => format!("форма «{}» вершин {}", x.av.o.name, x.verts.pos.len()),
                Some(Block::Particles(x)) => format!("частицы «{}»", x.av.o.name),
                _ => "—".into(),
            } + &at.get(r as usize).copied().flatten().map_or(String::new(), |t| format!(" {:.0?} ось Z {:.1?}", t.t, t.rot([0.0, 0.0, 1.0])));
            for (i, b) in n.blocks.iter().enumerate() {
                match b {
                    Block::Particles(p) => {
                        println!("      {} в мире {} лента {} данные {:?}", who(i as i32), p.world, p.strip, n.get(p.data).map(|d| format!("{d:?}").chars().take(90).chain("…".chars()).chain(format!("{d:?}").chars().rev().take(90).collect::<Vec<_>>().into_iter().rev()).collect::<String>()));
                        for r in &p.mods {
                            if let Some(Block::Mod(m)) = n.get(*r) {
                                let t = format!("{:?}", m.kind);
                                let refs: Vec<String> = t.match_indices("node: ").chain(t.match_indices("Box(")).chain(t.match_indices("Cylinder(")).chain(t.match_indices("Sphere(")).chain(t.match_indices("shapes: [")).filter_map(|(i, k)| t[i + k.len()..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).map(who).collect();
                                println!("        {} {} {} {}", m.name, m.active, t.chars().take(420).collect::<String>(), refs.join(" | "));
                            }
                        }
                    }
                    Block::Ctl(c) if !matches!(c.what, fk_model::nif::anim::What::Move | fk_model::nif::anim::What::Effect(_)) => println!("      {:?} {:?} → {} значение {:?}", c.what, c.time, who(c.target), n.get(c.interp)),
                    _ => {}
                }
            }
        }
        let mut player = fk_model::play::Player::new(n, &mut s);
        let mut m = r.load(&s, |p| data.read(&Assets::normal(p, "textures")).ok().flatten())?;
        println!("{:>3} {name}: форм {}{}", cells.len() + 1, s.meshes.len(), s.notes.iter().chain(&m.missing).chain(&m.plain).map(|x| format!("\n      {x}")).collect::<String>());
        if std::env::var("DETAILS").is_ok() {
            println!("      размеры {:?}", fk_render::camera::bounds(&s));
            for x in &s.meshes {
                match &x.material {
                    fk_model::scene::Material::Effect(e) => println!("      «{}» вершин {} цвета {} нормали {} эффект флаги {:08X?} α {:X?} цвет {:?}×{} спад {:?} мягкость {} свет {} «{}» палитра «{}»", x.name, x.verts.pos.len(), x.verts.color.len(), x.verts.normal.len(), e.flags, x.alpha, e.color, e.color_mult, e.falloff, e.soft_depth, e.lighting, e.source, e.greyscale),
                    fk_model::scene::Material::Lighting { p, .. } => println!("      «{}» вершин {} обычный вид {} флаги {:08X?} α {:X?}", x.name, x.verts.pos.len(), p.kind, p.flags, x.alpha),
                    fk_model::scene::Material::Water { uv, .. } => println!("      «{}» вода, рябь по модели {uv}", x.name),
                    fk_model::scene::Material::Sky { .. } => println!("      «{}» небо", x.name),
                    fk_model::scene::Material::None(k) => println!("      «{}» {k}", x.name),
                }
            }
        }
        let c = fk_render::camera::Camera::around(&s);
        if let Some(p) = &mut player {
            println!("      последовательности {:?}, живёт сама {}", p.sequences().iter().map(|x| x.1).collect::<Vec<_>>(), p.free());
            // TIME=секунды, PLAY=последовательность.
            p.choose(std::env::var("PLAY").ok().as_deref());
            let t = std::env::var("TIME").ok().and_then(|t| t.parse().ok()).unwrap_or(p.once().unwrap_or(0.0) * 0.4);
            r.play(&mut m, &p.at(t, c.axes()), &c)?;
        }
        cells.push(r.frame(&m, &c, &fk_render::lighting::Light::behind(&c), w as u32, h as u32, [0.16, 0.17, 0.19, 1.0])?);
    }
    let rows = cells.len().div_ceil(cols).max(1);
    let mut out = vec![20u8; cols * w * rows * h * 4];
    for (i, c) in cells.iter().enumerate() {
        for y in 0..h {
            let at = ((i / cols * h + y) * cols * w + i % cols * w) * 4;
            out[at..at + w * 4].copy_from_slice(&c[y * w * 4..][..w * 4]);
        }
    }
    out.chunks_mut(4).for_each(|p| p[3] = 255);
    image::save_buffer(&a[2], &out, (cols * w) as u32, (rows * h) as u32, image::ExtendedColorType::Rgba8)?;
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    println!("рисование работает только в Windows");
}
