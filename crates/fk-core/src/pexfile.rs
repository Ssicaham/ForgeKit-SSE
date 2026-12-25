//! Полное представление файла .pex: чтение и запись.
use anyhow::{bail, ensure, Context, Result};
use rustc_hash::FxHashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum V {
    None,
    Id(String),
    Str(String),
    Int(i32),
    Float(f32),
    Bool(bool),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Instr {
    pub op: u8,
    pub args: Vec<V>,
    /// Аргументы вызова сверх постоянных операндов.
    pub extra: Vec<V>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Func {
    pub ret: String,
    pub doc: String,
    pub uflags: u32,
    /// 1 — глобальная, 2 — нативная.
    pub flags: u8,
    pub params: Vec<(String, String)>,
    pub locals: Vec<(String, String)>,
    pub code: Vec<Instr>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Property {
    pub name: String,
    pub ty: String,
    pub doc: String,
    pub uflags: u32,
    /// 1 — чтение, 2 — запись, 4 — автоматическое.
    pub flags: u8,
    pub auto_var: Option<String>,
    pub get: Option<Func>,
    pub set: Option<Func>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub name: String,
    pub ty: String,
    pub uflags: u32,
    pub init: V,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    pub name: String,
    pub parent: String,
    pub doc: String,
    pub uflags: u32,
    pub auto_state: String,
    pub vars: Vec<Var>,
    pub props: Vec<Property>,
    /// Пустое имя — состояние по умолчанию.
    pub states: Vec<(String, Vec<(String, Func)>)>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DebugFn {
    pub object: String,
    pub state: String,
    pub name: String,
    /// 0 — обычная функция, 1 — чтение свойства, 2 — запись.
    pub kind: u8,
    pub lines: Vec<u16>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pex {
    pub time: u64,
    pub source: String,
    pub user: String,
    pub machine: String,
    pub debug: Option<(u64, Vec<DebugFn>)>,
    pub user_flags: Vec<(String, u8)>,
    pub object: Object,
}

pub const OPS: [(&str, u8); 0x24] = [
    ("nop", 0), ("iadd", 3), ("fadd", 3), ("isub", 3), ("fsub", 3), ("imul", 3), ("fmul", 3), ("idiv", 3), ("fdiv", 3), ("imod", 3),
    ("not", 2), ("ineg", 2), ("fneg", 2), ("assign", 2), ("cast", 2), ("cmp_eq", 3), ("cmp_lt", 3), ("cmp_le", 3), ("cmp_gt", 3), ("cmp_ge", 3),
    ("jmp", 1), ("jmpt", 2), ("jmpf", 2), ("callmethod", 3), ("callparent", 2), ("callstatic", 3), ("return", 1), ("strcat", 3),
    ("propget", 3), ("propset", 3), ("array_create", 2), ("array_length", 2), ("array_get", 3), ("array_set", 3), ("array_find", 4), ("array_rfind", 4),
];
pub fn op(n: &str) -> u8 {
    OPS.iter().position(|x| x.0 == n).unwrap_or_else(|| panic!("{}", tf!("нет команды {n}"))) as u8
}

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
    t: Vec<String>,
}
/// Числа хранятся от старшего байта.
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.o.checked_add(n).and_then(|e| self.b.get(self.o..e)).context(t!("файл скрипта обрезан"))?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn raw(&mut self) -> Result<String> {
        let n = self.u16()? as usize;
        Ok(crate::strings::decode(self.take(n)?))
    }
    fn s(&mut self) -> Result<String> {
        let i = self.u16()? as usize;
        self.t.get(i).cloned().context(t!("номер строки вне таблицы"))
    }
    fn list<T>(&mut self, f: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let n = self.u16()?;
        (0..n).map(|_| f(self)).collect()
    }
    fn v(&mut self) -> Result<V> {
        Ok(match self.u8()? {
            0 => V::None,
            1 => V::Id(self.s()?),
            2 => V::Str(self.s()?),
            3 => V::Int(self.u32()? as i32),
            4 => V::Float(f32::from_bits(self.u32()?)),
            5 => V::Bool(self.u8()? != 0),
            t => bail!(tf!("неизвестный тип значения {t}")),
        })
    }
    fn func(&mut self) -> Result<Func> {
        let pair = |r: &mut Self| Ok((r.s()?, r.s()?));
        Ok(Func {
            ret: self.s()?,
            doc: self.s()?,
            uflags: self.u32()?,
            flags: self.u8()?,
            params: self.list(pair)?,
            locals: self.list(pair)?,
            code: self.list(|r| {
                let op = r.u8()?;
                let n = OPS.get(op as usize).with_context(|| tf!("неизвестная команда {op:#X}"))?.1;
                let args = (0..n).map(|_| r.v()).collect::<Result<Vec<_>>>()?;
                let mut extra = vec![];
                if matches!(op, 0x17..=0x19) {
                    let V::Int(k) = r.v()? else { bail!(t!("нет числа аргументов вызова")) };
                    for _ in 0..k {
                        extra.push(r.v()?);
                    }
                }
                Ok(Instr { op, args, extra })
            })?,
        })
    }
}

/// Все слова скрипта: среди них имена других скриптов, которые ему нужны.
pub fn words(b: &[u8]) -> Result<Vec<String>> {
    let mut r = Rd { b, o: 0, t: vec![] };
    ensure!(r.u32()? == 0xFA57_C0DE, t!("это не скрипт Skyrim"));
    r.take(12)?;
    for _ in 0..3 {
        r.raw()?;
    }
    r.list(|r| r.raw())
}
pub fn read(b: &[u8]) -> Result<Pex> {
    let mut r = Rd { b, o: 0, t: vec![] };
    ensure!(r.u32()? == 0xFA57_C0DE, t!("это не скрипт Skyrim"));
    r.take(4)?;
    let mut p = Pex { time: r.u64()?, source: r.raw()?, user: r.raw()?, machine: r.raw()?, ..Default::default() };
    r.t = r.list(|r| r.raw())?;
    if r.u8()? != 0 {
        let t = r.u64()?;
        p.debug = Some((t, r.list(|r| Ok(DebugFn { object: r.s()?, state: r.s()?, name: r.s()?, kind: r.u8()?, lines: r.list(|r| r.u16())? }))?));
    }
    p.user_flags = r.list(|r| Ok((r.s()?, r.u8()?)))?;
    ensure!(r.u16()? == 1, t!("в файле должен быть ровно один скрипт"));
    let o = &mut p.object;
    o.name = r.s()?;
    r.u32()?;
    o.parent = r.s()?;
    o.doc = r.s()?;
    o.uflags = r.u32()?;
    o.auto_state = r.s()?;
    o.vars = r.list(|r| Ok(Var { name: r.s()?, ty: r.s()?, uflags: r.u32()?, init: r.v()? }))?;
    o.props = r.list(|r| {
        let mut p = Property { name: r.s()?, ty: r.s()?, doc: r.s()?, uflags: r.u32()?, flags: r.u8()?, ..Default::default() };
        if p.flags & 4 != 0 {
            p.auto_var = Some(r.s()?);
        } else {
            if p.flags & 1 != 0 {
                p.get = Some(r.func()?);
            }
            if p.flags & 2 != 0 {
                p.set = Some(r.func()?);
            }
        }
        Ok(p)
    })?;
    o.states = r.list(|r| Ok((r.s()?, r.list(|r| Ok((r.s()?, r.func()?)))?)))?;
    Ok(p)
}

#[derive(Default)]
struct Wr {
    b: Vec<u8>,
    t: Vec<String>,
    ix: FxHashMap<String, u16>,
}
impl Wr {
    fn u16(&mut self, v: usize) -> Result<()> {
        self.b.extend(u16::try_from(v).context(t!("скрипт слишком велик для формата .pex"))?.to_be_bytes());
        Ok(())
    }
    fn s(&mut self, s: &str) -> Result<()> {
        let i = match self.ix.get(s) {
            Some(i) => *i,
            None => {
                let i = u16::try_from(self.t.len()).context(t!("слишком много разных строк в скрипте"))?;
                self.t.push(s.to_string());
                self.ix.insert(s.to_string(), i);
                i
            }
        };
        self.b.extend(i.to_be_bytes());
        Ok(())
    }
    fn v(&mut self, v: &V) -> Result<()> {
        match v {
            V::None => self.b.push(0),
            V::Id(s) => {
                self.b.push(1);
                self.s(s)?;
            }
            V::Str(s) => {
                self.b.push(2);
                self.s(s)?;
            }
            V::Int(i) => {
                self.b.push(3);
                self.b.extend(i.to_be_bytes());
            }
            V::Float(f) => {
                self.b.push(4);
                self.b.extend(f.to_bits().to_be_bytes());
            }
            V::Bool(x) => self.b.extend([5, *x as u8]),
        }
        Ok(())
    }
    fn func(&mut self, f: &Func) -> Result<()> {
        self.s(&f.ret)?;
        self.s(&f.doc)?;
        self.b.extend(f.uflags.to_be_bytes());
        self.b.push(f.flags);
        for l in [&f.params, &f.locals] {
            self.u16(l.len())?;
            for (a, b) in l {
                self.s(a)?;
                self.s(b)?;
            }
        }
        self.u16(f.code.len())?;
        for i in &f.code {
            self.b.push(i.op);
            debug_assert_eq!(i.args.len(), OPS[i.op as usize].1 as usize);
            for a in &i.args {
                self.v(a)?;
            }
            if matches!(i.op, 0x17..=0x19) {
                self.v(&V::Int(i.extra.len() as i32))?;
                for a in &i.extra {
                    self.v(a)?;
                }
            }
        }
        Ok(())
    }
}

pub fn write(p: &Pex) -> Result<Vec<u8>> {
    let mut w = Wr::default();
    match &p.debug {
        None => w.b.push(0),
        Some((t, f)) => {
            w.b.push(1);
            w.b.extend(t.to_be_bytes());
            w.u16(f.len())?;
            for f in f {
                w.s(&f.object)?;
                w.s(&f.state)?;
                w.s(&f.name)?;
                w.b.push(f.kind);
                w.u16(f.lines.len())?;
                f.lines.iter().for_each(|l| w.b.extend(l.to_be_bytes()));
            }
        }
    }
    w.u16(p.user_flags.len())?;
    for (n, i) in &p.user_flags {
        w.s(n)?;
        w.b.push(*i);
    }
    let o = &p.object;
    w.u16(1)?;
    w.s(&o.name)?;
    let at = w.b.len();
    w.b.extend([0; 4]);
    w.s(&o.parent)?;
    w.s(&o.doc)?;
    w.b.extend(o.uflags.to_be_bytes());
    w.s(&o.auto_state)?;
    w.u16(o.vars.len())?;
    for v in &o.vars {
        w.s(&v.name)?;
        w.s(&v.ty)?;
        w.b.extend(v.uflags.to_be_bytes());
        w.v(&v.init)?;
    }
    w.u16(o.props.len())?;
    for x in &o.props {
        w.s(&x.name)?;
        w.s(&x.ty)?;
        w.s(&x.doc)?;
        w.b.extend(x.uflags.to_be_bytes());
        w.b.push(x.flags);
        if let Some(a) = &x.auto_var {
            w.s(a)?;
        }
        for f in [&x.get, &x.set].into_iter().flatten() {
            w.func(f)?;
        }
    }
    w.u16(o.states.len())?;
    for (n, f) in &o.states {
        w.s(n)?;
        w.u16(f.len())?;
        for (n, f) in f {
            w.s(n)?;
            w.func(f)?;
        }
    }
    // Размер объекта включает само поле размера.
    let size = (w.b.len() - at) as u32;
    w.b[at..at + 4].copy_from_slice(&size.to_be_bytes());

    let mut out = 0xFA57_C0DEu32.to_be_bytes().to_vec();
    out.extend([3, 2, 0, 1]);
    out.extend(p.time.to_be_bytes());
    let mut raw = |s: &str| -> Result<()> {
        out.extend(u16::try_from(s.len()).context(t!("слишком длинная строка в скрипте"))?.to_be_bytes());
        out.extend(s.as_bytes());
        Ok(())
    };
    for s in [&p.source, &p.user, &p.machine] {
        raw(s)?;
    }
    let n = w.t.len() as u16;
    let mut head = std::mem::take(&mut out);
    head.extend(n.to_be_bytes());
    for s in &w.t {
        head.extend(u16::try_from(s.len()).context(t!("слишком длинная строка в скрипте"))?.to_be_bytes());
        head.extend(s.as_bytes());
    }
    head.extend(w.b);
    Ok(head)
}

fn show(v: &V) -> String {
    match v {
        V::None => "none".into(),
        V::Id(s) => s.clone(),
        V::Str(s) => format!("{s:?}"),
        V::Int(i) => i.to_string(),
        V::Float(f) => format!("{f:?}"),
        V::Bool(b) => b.to_string(),
    }
}
/// Текстовый вид кода функции: для просмотра и сравнения компиляторов.
pub fn disasm(f: &Func) -> Vec<String> {
    f.code.iter().map(|i| format!("{} {}", OPS[i.op as usize].0, i.args.iter().chain(&i.extra).map(show).collect::<Vec<_>>().join(" "))).collect()
}
