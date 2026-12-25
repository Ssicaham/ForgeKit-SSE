//! Снимок модели: `shot <Data> <модель внутри Data> <картинка.png> [ширина высота] [soft] [plain]`.
//! `soft` — программная видеокарта, `plain` — запасной шейдер вместо шейдеров игры,
//! `rough` — без сглаживания, `edges` — только контуры.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use fk_model::{assets::Assets, nif::Nif, scene::Scene};
    let a: Vec<String> = std::env::args().collect();
    let data = Assets::open(std::path::Path::new(&a[1]), &[]);
    let s = Scene::new(&Nif::read(&data.read(&Assets::normal(&a[2], "meshes"))?.context("модели нет")?)?);
    let has = |k: &str| a.iter().any(|x| x == k);
    let t = std::time::Instant::now();
    let bsa = std::path::Path::new(&a[1]).join("Skyrim - Shaders.bsa");
    let pack = if has("plain") || !bsa.is_file() { None } else {
        let f = fk_core::bsa::Bsa::open(&bsa)?.read("shadersfx\\shaders011.fxp")?.context("в архиве нет shaders011.fxp")?;
        Some(std::sync::Arc::new(fk_render::fxp::Pack::read(f)?))
    };
    println!("шейдеры игры: {} за {:.0} мс", if pack.is_some() { "прочитаны" } else { "нет" }, t.elapsed().as_secs_f64() * 1e3);
    let mut r = fk_render::Renderer::new(has("soft"), pack)?;
    r.smooth = if has("rough") { fk_render::Smooth::Off } else if has("edges") { fk_render::Smooth::Edges } else { fk_render::Smooth::Full };
    let m = r.load(&s, |p| data.read(&Assets::normal(p, "textures")).ok().flatten())?;
    let (w, h) = (a.get(4).and_then(|x| x.parse().ok()).unwrap_or(900), a.get(5).and_then(|x| x.parse().ok()).unwrap_or(700));
    let t = std::time::Instant::now();
    let px = r.frame(&m, &fk_render::camera::Camera::around(&s), &Default::default(), w, h, [0.22, 0.24, 0.27, 1.0])?;
    let first = t.elapsed().as_secs_f64() * 1e3;
    // Первый кадр создаёт буферы; дальше важна обычная скорость.
    let t = std::time::Instant::now();
    for _ in 0..50 {
        r.frame(&m, &fk_render::camera::Camera::around(&s), &Default::default(), w, h, [0.22, 0.24, 0.27, 1.0])?;
    }
    println!("{}: форм {}, первый кадр {first:.1} мс, следующие {:.2} мс", r.adapter, s.meshes.len(), t.elapsed().as_secs_f64() * 1e3 / 50.0);
    s.notes.iter().chain(&m.missing).chain(&m.plain).for_each(|x| println!("  {x}"));
    image::save_buffer(&a[3], &px, w, h, image::ExtendedColorType::Rgba8)?;
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    println!("рисование работает только в Windows");
}
