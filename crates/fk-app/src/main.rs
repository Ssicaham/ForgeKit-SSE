#![windows_subsystem = "windows"]
//! Запуск окна. Параметры: `ForgeKit.exe [--data <папка>] [--active <плагин> | --new <плагин>]`.
#[macro_use]
extern crate fk_lang;
fn main() -> eframe::Result {
    std::panic::set_hook(Box::new(|i| {
        let dir = fk_core::env::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let t = format!("ForgeKit {}\n{i}\n{}\n", env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let _ = std::fs::write(dir.join("crash.log"), &t);
        fk_core::log::error(tf!("внутренняя ошибка: {i}"));
        eprintln!("{t}");
    }));
    let args: Vec<String> = std::env::args().collect();
    let opt = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    fk_lang::set(match opt("--lang").as_deref() { Some("ru") => fk_lang::Lang::Russian, Some("en") => fk_lang::Lang::English, _ => fk_core::env::language() });
    fk_core::log::init(&fk_core::env::config_dir());
    fk_core::log::info(format!("{}{}", t!("запуск ForgeKit "), env!("CARGO_PKG_VERSION")));
    let (data, active, new) = (opt("--data"), opt("--active"), opt("--new"));
    let o = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1480.0, 900.0]).with_min_inner_size([900.0, 560.0]).with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()),
        ..Default::default()
    };
    eframe::run_native("ForgeKit", o, Box::new(move |_| {
        Ok(Box::new(fk_app::App::new(data, active, new)))
    }))
}
