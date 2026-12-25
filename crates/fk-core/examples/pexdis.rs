//! Дизассемблер .pex. `pexdis check <файлы>` — проверить, что чтение и запись взаимно обратны.
use fk_core::pexfile::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "check" {
        let (mut ok, mut size) = (0, 0);
        for f in &a[1..] {
            let b = std::fs::read(f).unwrap();
            let p = read(&b).unwrap_or_else(|e| panic!("{f}: {e:#}"));
            let w = write(&p).unwrap();
            assert!(read(&w).unwrap() == p, "{f}");
            ok += 1;
            size += (w.len() == b.len()) as usize;
        }
        println!("совпало {ok}, из них того же размера {size}");
        return;
    }
    for f in a {
        let p = read(&std::fs::read(&f).unwrap()).unwrap();
        let o = &p.object;
        println!("{} : {} auto={:?} flags={} userflags={:?} debug={}", o.name, o.parent, o.auto_state, o.uflags, p.user_flags, p.debug.is_some());
        o.vars.iter().for_each(|v| println!("  var {} {} {} {:?}", v.ty, v.name, v.uflags, v.init));
        let fun = |n: &str, f: &Func| {
            println!("  func {n}({:?}) -> {} flags={}\n    locals {:?}", f.params, f.ret, f.flags, f.locals);
            disasm(f).iter().enumerate().for_each(|(i, l)| println!("    {i:3} {l}"));
        };
        for x in &o.props {
            println!("  prop {} {} f={} u={} {:?}", x.ty, x.name, x.flags, x.uflags, x.auto_var);
            x.get.iter().for_each(|f| fun("get", f));
            x.set.iter().for_each(|f| fun("set", f));
        }
        for (n, fs) in &o.states {
            println!(" state {n:?}");
            fs.iter().for_each(|(n, f)| fun(n, f));
        }
    }
}
