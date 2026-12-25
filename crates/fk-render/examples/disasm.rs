//! Разобрать шейдер игры в текст: `disasm <Data> <группа> <номер hex> [vs]`. Для проверки, какие константы он читает.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use windows::Win32::Graphics::Direct3D::Fxc::D3DDisassemble;
    let a: Vec<String> = std::env::args().collect();
    let bsa = std::path::Path::new(&a[1]).join("Skyrim - Shaders.bsa");
    let pack = fk_render::fxp::Pack::read(fk_core::bsa::Bsa::open(&bsa)?.read("shadersfx\\shaders011.fxp")?.context("нет shaders011.fxp")?)?;
    let g = &pack.groups[a[2].parse::<usize>()?];
    let id = u32::from_str_radix(&a[3], 16)?;
    let s = if a.get(4).is_some_and(|x| x == "vs") { g.vs.get(&id) } else { g.ps.get(&id) }.context("такого шейдера нет")?;
    println!("размеры {:?} таблица {:?}", s.sizes, s.table);
    let code = pack.code(s);
    // SAFETY: код живёт до конца вызова, текст сразу копируется.
    unsafe {
        let b = D3DDisassemble(code.as_ptr().cast(), code.len(), 0, None)?;
        println!("{}", String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())));
    }
    Ok(())
}
#[cfg(not(windows))]
fn main() {}
