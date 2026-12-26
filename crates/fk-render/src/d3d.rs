use crate::air::{self, Beam, Film, Tones};
use crate::camera::Camera;
use crate::effect;
use crate::fxp::{Pack, EFFECT, LIGHTING, WATER};
use crate::strokes::{Sheet, Strokes};
use crate::water;
use fk_core::land::{Land, HALF, SIDE};
use fk_core::water::Water;
use crate::lighting::{self, flag, kind, Buffers, Lamp, Light, Technique, LAMPS};
use anyhow::{Context, Result};
use fk_model::dds::{Format, Texture};
use fk_model::nif::{Effect, Lighting, Transform};
use fk_model::particles::inverse;
use fk_model::scene::{Billboard, Material, Scene, REFRACTION};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use windows::core::{s, Interface, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::{Direct3D::Fxc::D3DCompile, Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::IDXGIDevice};

/// Запасной шейдер: цвет, карта нормалей, один источник света. Работает, когда шейдеров игры нет
/// или нужный вариант ещё не поддержан.
const HLSL: &str = "
cbuffer Frame : register(b0) { row_major float4x4 vp; float4 light; float4 par; };
Texture2D base : register(t0); Texture2D nmap : register(t1); Texture2D scene : register(t2); SamplerState smp : register(s0); SamplerState edge : register(s1);
struct A { float4 p : POSITION; float2 uv : TEXCOORD; float4 n : NORMAL; float4 t : BINORMAL; float4 c : COLOR; };
struct V { float4 p : SV_Position; float3 n : N; float3 t : T; float3 b : B; float2 uv : U; float4 c : C; };
V vs(A a) { V v; v.p = mul(vp, float4(a.p.xyz, 1)); v.n = a.n.xyz * 2 - 1; v.t = a.t.xyz * 2 - 1; v.b = float3(a.p.w, a.n.w * 2 - 1, a.t.w * 2 - 1); v.uv = a.uv; v.c = a.c; return v; }
float4 ps(V v) : SV_Target {
  float4 c = base.Sample(smp, v.uv) * v.c;
  clip(c.a - par.x);
  float3 k = nmap.Sample(smp, v.uv).xyz * 2 - 1;
  float3 n = normalize(par.y > 0 ? k.x * normalize(v.t) + k.y * normalize(v.b) + k.z * normalize(v.n) : v.n);
  return float4(c.rgb * (0.35 + 0.75 * saturate(dot(n, light.xyz))), c.a);
}
float4 haze(V v) : SV_Target {
  float2 size; scene.GetDimensions(size.x, size.y);
  float2 k = nmap.Sample(smp, v.uv + par.zw).xy * 2 - 1;
  return float4(scene.SampleLevel(edge, v.p.xy / size + k * light.w * v.c.a, 0).rgb, 1);
}
struct L { float4 p : SV_Position; float4 c : COLOR; };
L stroke(float3 p : POSITION, float4 c : COLOR) { L l; l.p = mul(vp, float4(p, 1)); l.c = c; return l; }
float4 ink(L l) : SV_Target { return l.c; }";

/// Вершина в том же составе, что и в игре: третий вектор разложен по четвёртым числам.
#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex {
    p: [f32; 4],
    uv: [f32; 2],
    /// Нормаль и касательная переведены в 0…1, как байты в файле.
    n: [f32; 4],
    t: [f32; 4],
    c: [f32; 4],
    /// Для глаз: правый или левый.
    right: f32,
    /// Веса костей и их номера в наборе этой части.
    w: [f32; 4],
    k: [u8; 4],
}
/// Точка земли: начало то же, а вместо костей — доли шести слоёв.
#[repr(C)]
#[derive(Clone, Copy)]
struct Soil {
    p: [f32; 4],
    uv: [f32; 2],
    n: [f32; 4],
    t: [f32; 4],
    c: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
}
/// Столько слоёв смешивает шейдер земли.
const LAYERS: usize = 6;
/// Сколько раз текстура повторяется на четверти ячейки. Предположение: шейдер делит эти координаты на 96, и столько
/// их приходится на четыре ячейки дальней земли.
const TILES: f32 = 12.0;

#[repr(C)]
struct Frame {
    vp: [[f32; 4]; 4],
    light: [f32; 4],
    par: [f32; 4],
}

type View = ID3D11ShaderResourceView;

enum Surface {
    Lighting(Technique, Box<Lighting>, bool),
    Effect(Box<Effect>),
    Water(Box<Water>, bool),
}
/// Смешивание с постоянной долей: таких номеров в файлах игры нет.
const BY_FACTOR: u16 = 1 | 11 << 1 | 12 << 5;
/// Поверх всего, без смешивания, но в свою очередь: после непрозрачного.
const OVER: u16 = 1 | 1 << 5;
/// Матрица кадра для формы, которую сдвинули с места.
fn onto(vp: &[[f32; 4]; 4], t: &Transform) -> [[f32; 4]; 4] {
    let m = lighting::rows(t);
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| vp[i][k] * m[k * 4 + j]).sum::<f32>() + if j == 3 { vp[i][3] } else { 0.0 }))
}
/// Виден ли шар: хотя бы частью внутри всех шести границ кадра.
fn inside(vp: &[[f32; 4]; 4], p: [f32; 3], r: f32) -> bool {
    [(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0), (2, -1.0), (2, 0.0)].iter().all(|&(i, k)| {
        // «w ± x ≥ 0» и «z ≥ 0».
        let n: [f32; 4] = std::array::from_fn(|j| if k == 0.0 { vp[i][j] } else { vp[3][j] + vp[i][j] * k });
        let long = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
        (n[0] * p[0] + n[1] * p[1] + n[2] * p[2] + n[3]) / long >= -r
    })
}
fn warp(p: &Lighting) -> [f32; 3] {
    [p.refraction * 0.05, p.uv_offset[0], p.uv_offset[1]]
}
/// Поверхность, которую рисует шейдер игры.
struct Game {
    surface: Surface,
    /// Группа шейдеров и номера в ней.
    group: usize,
    vs: u32,
    ps: u32,
    world: Transform,
    /// Поворот к камере; место тогда считается для каждого кадра.
    face: Option<Billboard>,
    /// Места костей этой части; пусто — без скелета.
    bones: Vec<Transform>,
    /// Имя каждой из этих костей и место формы относительно неё.
    joints: Vec<(String, Transform)>,
    /// Текстуры по гнёздам шейдера.
    tex: [Option<View>; 16],
}
/// Часть рисунка: чем рисовать, от какой вершины до какой и как смотреть на глубину.
type Run = (D3D_PRIMITIVE_TOPOLOGY, usize, usize, usize);
/// Больше костей за один раз шейдер игры не принимает.
const PALETTE: usize = 80;

struct Part {
    /// Размер одной вершины.
    stride: u32,
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    count: u32,
    base: View,
    normal: Option<View>,
    game: Option<Game>,
    clamp: usize,
    /// Порог прозрачности; ноль — не проверять.
    cut: f32,
    /// Как смешивать: флаги `NiAlphaProperty`; `None` — непрозрачно.
    blend: Option<u16>,
    two_sided: bool,
    /// 0 — проверять глубину и писать, 1 — только проверять, 2 — не смотреть на неё.
    depth: usize,
    center: [f32; 3],
    /// Предмет на кости: её имя и место предмета относительно неё.
    hang: Option<(String, Transform)>,
    /// Номер формы в сцене.
    mesh: usize,
    /// Метка редактора.
    sign: bool,
    hidden: bool,
    /// Вершины уже стоят на местах, сдвигать форму нельзя.
    fixed: bool,
    /// Рисовать только рёбра, поверх всего.
    wire: bool,
    /// Для запасного шейдера: где форма стояла при загрузке и куда её с тех пор сдвинуть.
    rest: Transform,
    shift: Option<Transform>,
    /// Доля, с которой ложится вода.
    fade: f32,
    /// Марево: сила и сдвиг текстуры. Рисует свой шейдер, сила подобрана на глаз.
    haze: Option<[f32; 3]>,
    /// Частицы: сколько прямоугольников помещается в буфер.
    cloud: Option<usize>,
}

/// Текстуры, общие для многих моделей. `None` — файла нет или он не читается.
#[derive(Default)]
pub struct Shelf(HashMap<String, Result<View, String>>);
impl Shelf {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn has(&self, path: &str) -> bool {
        self.0.contains_key(&path.to_lowercase())
    }
    /// Оставить только текстуры этих моделей.
    pub fn keep<'a>(&mut self, models: impl Iterator<Item = &'a Model>) {
        let used: std::collections::HashSet<&String> = models.flat_map(|m| &m.uses).collect();
        self.0.retain(|k, _| used.contains(k));
    }
}

/// Одна модель на своём месте в кадре.
#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub model: &'a Model,
    pub at: Transform,
    /// Меньше единицы — полупрозрачна целиком.
    pub fade: f32,
    /// Показывать и метки редактора.
    pub signs: bool,
}

#[repr(C)]
struct Dot {
    p: [f32; 3],
    c: [f32; 4],
}

/// Модель, загруженная в видеопамять.
pub struct Model {
    parts: Vec<Part>,
    /// Пути текстур на общей полке.
    uses: Vec<String>,
    /// Шар, в который модель помещается: середина и радиус.
    pub ball: ([f32; 3], f32),
    /// По этому времени течёт вода.
    time: f32,
    /// Текстуры, которых нет или которые не читаются.
    pub missing: Vec<String>,
    /// Поверхности, нарисованные запасным шейдером, и почему.
    pub plain: Vec<String>,
}

impl Model {
    /// Переставить кости и предметы на них. Кости, которых в `at` нет, остаются на месте.
    /// Фигуры с костями, нарисованные без шейдера игры, не двигаются.
    pub fn pose(&mut self, at: &std::collections::HashMap<String, Transform>) {
        for p in &mut self.parts {
            let held = p.hang.as_ref().and_then(|(n, local)| Some(at.get(n)?.then(local)));
            if let (Some(t), true) = (held, p.game.is_none() && !p.fixed) {
                p.shift = Some(t.then(&inverse(&p.rest)));
            }
            let Some(g) = &mut p.game else { continue };
            for (b, (n, offset)) in g.bones.iter_mut().zip(&g.joints) {
                if let Some(t) = at.get(n) {
                    *b = t.then(offset);
                }
            }
            if let Some((bone, t)) = p.hang.as_ref().and_then(|(n, local)| Some((at.get(n)?, local))) {
                let new = bone.then(t);
                (0..3).for_each(|i| p.center[i] += new.t[i] - g.world.t[i]);
                g.world = new;
            }
        }
    }
}

/// Сглаживание краёв.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Smooth {
    Off,
    /// Только контуры формы: до восьми проб на точку.
    Edges,
    /// Ещё и края, вырезанные прозрачностью (солома, листва, решётки), и мелкие блики: кадр рисуется
    /// вдвое крупнее, по четыре пробы на точку, и уменьшается. Шейдеры игры при этом не меняются.
    #[default]
    Full,
}

struct Target {
    size: (u32, u32),
    smooth: Smooth,
    /// Во сколько раз кадр крупнее нужного.
    scale: u32,
    samples: u32,
    color: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    dsv: ID3D11DepthStencilView,
    /// Глубина глазами шейдера тумана.
    deep: View,
    /// Кадр после сведения проб; второй уровень — уменьшенный вдвое.
    whole: (ID3D11Texture2D, View),
    /// Он же без уменьшенных уровней: то, что видно сквозь воду и марево.
    scene: View,
    stage: ID3D11Texture2D,
}

pub struct Renderer {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    pub adapter: String,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    haze: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    frame: ID3D11Buffer,
    ink: (ID3D11VertexShader, ID3D11PixelShader, ID3D11InputLayout),
    dots: RefCell<Option<(ID3D11Buffer, usize)>>,
    /// Рисунок, который рисуется под обычными линиями в каждом кадре.
    pub sheet: Option<Sheet>,
    laid: RefCell<Option<(Sheet, ID3D11Buffer, Vec<Run>)>>,
    /// По виду повторения текстуры: 0 — без повтора, 1 — по V, 2 — по U, 3 — по обеим сторонам.
    samplers: [ID3D11SamplerState; 4],
    raster: [ID3D11RasterizerState; 3],
    blends: RefCell<HashMap<Option<u16>, ID3D11BlendState>>,
    depths: [ID3D11DepthStencilState; 3],
    white: View,
    black: View,
    black_cube: View,
    flat: View,
    target: Option<Target>,
    pub smooth: Smooth,
    /// Вместо поверхностей — их рёбра.
    pub wire: bool,
    /// Показывать и изнанку: стены и потолки помещений односторонние, снаружи их не видно.
    pub backs: bool,
    /// Время ветра и облаков в секундах.
    pub time: f32,
    own: Own,
    /// Небо и его цвета на этот час; `None` — ровный фон.
    pub sky: Option<(Arc<Heaven>, Tones)>,
    pub beams: Vec<Beam>,
    pub film: Option<Film>,
    pack: Option<Arc<Pack>>,
    programs: RefCell<HashMap<(usize, bool, u32), Program>>,
    buffers: RefCell<HashMap<u32, ID3D11Buffer>>,
}
/// Свои шейдеры для неба, тумана, прожекторов и травы.
struct Own {
    dome: (ID3D11VertexShader, ID3D11InputLayout),
    heaven: ID3D11PixelShader,
    cloud: ID3D11PixelShader,
    star: ID3D11PixelShader,
    cover: ID3D11VertexShader,
    fogm: ID3D11PixelShader,
    fog1: ID3D11PixelShader,
    film: ID3D11PixelShader,
    lit: (ID3D11VertexShader, ID3D11InputLayout),
    beam: ID3D11PixelShader,
    grow: (ID3D11VertexShader, ID3D11InputLayout),
    leaf: ID3D11PixelShader,
    /// Чуть ближе к камере: свет прожектора ложится на ту же поверхность.
    near: ID3D11RasterizerState,
    buf: ID3D11Buffer,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AirBuf {
    vp: [[f32; 4]; 4],
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    e: [f32; 4],
}
/// Вершина неба и травы: место, координаты текстуры, цвет.
#[repr(C)]
#[derive(Clone, Copy)]
struct Light3 {
    p: [f32; 3],
    uv: [f32; 2],
    c: [f32; 4],
}
struct Cut {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    count: u32,
    tex: Option<View>,
}
/// Модели неба в видеопамяти.
pub struct Heaven {
    dome: Vec<Cut>,
    /// По номерам слоёв погоды.
    clouds: Vec<Option<Cut>>,
    stars: Vec<Cut>,
    sun: Vec<Cut>,
    pub missing: Vec<String>,
}
/// Много мелких растений одной ячейки одним рисунком.
pub struct Flora {
    cuts: Vec<Cut>,
    ball: ([f32; 3], f32),
    /// Порог прозрачности и размах качания на ветру.
    pub cut: f32,
    pub sway: f32,
}
#[derive(Clone)]
enum Program {
    Vertex(ID3D11VertexShader, ID3D11InputLayout),
    Pixel(ID3D11PixelShader),
}

/// Вызов Direct3D, который кладёт созданный объект в переменную.
fn make<T>(f: impl FnOnce(Option<*mut Option<T>>) -> windows::core::Result<()>) -> Result<T> {
    let mut x = None;
    f(Some(&mut x))?;
    x.context(t!("Direct3D не вернул объект"))
}
fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    compile_of(HLSL, entry, target)
}
fn compile_of(text: &str, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut b, mut e) = (None, None);
    // SAFETY: строка живёт до конца вызова, результат сразу копируется.
    unsafe {
        let r = D3DCompile(text.as_ptr().cast(), text.len(), None, None, None, entry, target, 0, 0, &mut b, Some(&mut e));
        let bytes = |b: &ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec();
        if let Err(x) = r {
            anyhow::bail!(tf!("шейдер: {x} {}", e.map(|e| String::from_utf8_lossy(&bytes(&e)).to_string()).unwrap_or_default()));
        }
        Ok(bytes(&b.context(t!("пустой шейдер"))?))
    }
}

impl Renderer {
    /// `software` — программная видеокарта Windows: медленно, зато одинаково на любом компьютере.
    /// `pack` — шейдеры игры; без них всё рисует запасной.
    pub fn new(software: bool, pack: Option<Arc<Pack>>) -> Result<Renderer> {
        let (mut dev, mut ctx) = (None, None);
        // SAFETY: все указатели ведут на локальные переменные, живущие до конца вызова.
        unsafe {
            D3D11CreateDevice(None, if software { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE }, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).context(t!("видеокарта не поддерживает Direct3D 11"))?;
            let (dev, ctx) = (dev.context(t!("нет устройства"))?, ctx.context(t!("нет контекста"))?);
            let d = dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.Description;
            let adapter = String::from_utf16_lossy(&d[..d.iter().position(|x| *x == 0).unwrap_or(d.len())]);
            let (vb, pb, hb) = (compile(s!("vs"), s!("vs_5_0"))?, compile(s!("ps"), s!("ps_5_0"))?, compile(s!("haze"), s!("ps_5_0"))?);
            let (sv, sp) = (compile(s!("stroke"), s!("vs_5_0"))?, compile(s!("ink"), s!("ps_5_0"))?);
            let dot = [(s!("POSITION"), DXGI_FORMAT_R32G32B32_FLOAT, 0), (s!("COLOR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 12)].map(|(n, f, o)| D3D11_INPUT_ELEMENT_DESC { SemanticName: n, Format: f, AlignedByteOffset: o, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() });
            let els = elements();
            let own = {
                let vs = |n| compile_of(air::HLSL, n, s!("vs_5_0"));
                let ps = |n| compile_of(air::HLSL, n, s!("ps_5_0")).and_then(|c| make(|o| dev.CreatePixelShader(&c, None, o)));
                let light = [(s!("POSITION"), DXGI_FORMAT_R32G32B32_FLOAT, 0), (s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 12), (s!("COLOR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 20)].map(|(n, f, o)| D3D11_INPUT_ELEMENT_DESC { SemanticName: n, Format: f, AlignedByteOffset: o, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() });
                let program = |n, l: &[D3D11_INPUT_ELEMENT_DESC]| -> Result<_> { let c = vs(n)?; Ok((make(|o| dev.CreateVertexShader(&c, None, o))?, make(|o| dev.CreateInputLayout(l, &c, o))?)) };
                let c = vs(s!("cover"))?;
                Own {
                    dome: program(s!("dome"), &light)?, heaven: ps(s!("heaven"))?, cloud: ps(s!("cloud"))?, star: ps(s!("star"))?,
                    cover: make(|o| dev.CreateVertexShader(&c, None, o))?, fogm: ps(s!("fogm"))?, fog1: ps(s!("fog1"))?, film: ps(s!("film"))?,
                    lit: program(s!("lit"), &els)?, beam: ps(s!("beam"))?, grow: program(s!("grow"), &light)?, leaf: ps(s!("leaf"))?,
                    near: make(|o| dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_BACK, FrontCounterClockwise: true.into(), DepthClipEnable: true.into(), MultisampleEnable: true.into(), DepthBias: -8, SlopeScaledDepthBias: -1.0, ..Default::default() }, o))?,
                    buf: make(|o| dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<AirBuf>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, o))?,
                }
            };
            // Сглаживание линий без смешивания только утолщает их; весь кадр и так сглаживается целиком.
            let edges = make(|o| dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_WIREFRAME, CullMode: D3D11_CULL_NONE, FrontCounterClockwise: true.into(), DepthClipEnable: true.into(), MultisampleEnable: false.into(), ..Default::default() }, o))?;
            let raster = |cull| make(|o| dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: cull, FrontCounterClockwise: true.into(), DepthClipEnable: true.into(), MultisampleEnable: true.into(), ..Default::default() }, o));
            let depth = |test: bool, write: bool| make(|o| dev.CreateDepthStencilState(&D3D11_DEPTH_STENCIL_DESC { DepthEnable: test.into(), DepthWriteMask: if write { D3D11_DEPTH_WRITE_MASK_ALL } else { D3D11_DEPTH_WRITE_MASK_ZERO }, DepthFunc: D3D11_COMPARISON_LESS_EQUAL, ..Default::default() }, o));
            let one = |c: [u8; 4], faces| texture(&dev, &Texture { format: Format::Rgba8, width: 1, height: 1, mips: 1, faces, data: c.repeat(faces) });
            let (wrap, clamp) = (D3D11_TEXTURE_ADDRESS_WRAP, D3D11_TEXTURE_ADDRESS_CLAMP);
            let smp = |u, v| make(|o| dev.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_ANISOTROPIC, MaxAnisotropy: 16, AddressU: u, AddressV: v, AddressW: wrap, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default() }, o));
            Ok(Renderer {
                vs: make(|o| dev.CreateVertexShader(&vb, None, o))?,
                ps: make(|o| dev.CreatePixelShader(&pb, None, o))?,
                haze: make(|o| dev.CreatePixelShader(&hb, None, o))?,
                layout: make(|o| dev.CreateInputLayout(&els, &vb, o))?,
                ink: (make(|o| dev.CreateVertexShader(&sv, None, o))?, make(|o| dev.CreatePixelShader(&sp, None, o))?, make(|o| dev.CreateInputLayout(&dot, &sv, o))?),
                dots: Default::default(), sheet: None, laid: Default::default(),
                frame: make(|o| dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<Frame>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, o))?,
                samplers: [smp(clamp, clamp)?, smp(clamp, wrap)?, smp(wrap, clamp)?, smp(wrap, wrap)?],
                raster: [raster(D3D11_CULL_BACK)?, raster(D3D11_CULL_NONE)?, edges],
                blends: Default::default(),
                depths: [depth(true, true)?, depth(true, false)?, depth(false, false)?],
                white: one([255; 4], 1)?, black: one([0, 0, 0, 255], 1)?, black_cube: one([0, 0, 0, 255], 6)?, flat: one([128, 128, 255, 255], 1)?,
                target: None, smooth: Smooth::default(), wire: false, backs: false, time: 0.0, own, sky: None, beams: vec![], film: None, adapter, dev, ctx, pack, programs: Default::default(), buffers: Default::default(),
            })
        }
    }

    /// Загрузить модель. `read` возвращает содержимое файла текстуры по пути из модели.
    pub fn load(&self, scene: &Scene, read: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Model> {
        self.load_with(scene, &mut Shelf::default(), read)
    }
    /// То же с общими текстурами: уже загруженные второй раз не читаются.
    pub fn load_with(&self, scene: &Scene, shelf: &mut Shelf, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Model> {
        let mut missing: Vec<String> = vec![];
        let mut uses: Vec<String> = vec![];
        let mut tex = |p: &str| -> Option<ID3D11ShaderResourceView> {
            if p.is_empty() {
                return None;
            }
            let k = p.to_lowercase();
            let r = shelf.0.entry(k.clone()).or_insert_with(|| read(p).context(t!("файла нет")).and_then(|b| texture(&self.dev, &Texture::read(&b)?)).map_err(|e| format!("{p}: {e:#}")));
            if !uses.contains(&k) {
                uses.push(k);
                missing.extend(r.as_ref().err().cloned());
            }
            r.as_ref().ok().cloned()
        };
        let mut ends: Option<([f32; 3], [f32; 3])> = None;
        let (mut parts, mut plain) = (vec![], vec![]);
        for (number, m) in scene.meshes.iter().enumerate().filter(|x| !x.1.tris.is_empty()) {
            let v = &m.verts;
            let n = v.pos.len();
            let posed = !v.skin.is_empty();
            let index: Vec<u16> = m.tris.iter().flatten().copied().collect();
            let (flags, cut) = m.alpha.unwrap_or((0, 0));
            let (alpha_test, mut blend) = (flags & 0x200 != 0, (flags & 1 != 0).then_some(flags));
            let (base, normal, flags2, clamp) = match &m.material {
                Material::Lighting { p, textures } => {
                    let t = |i: usize| textures.get(i).map_or("", |s| s.as_str());
                    // Нормали «в пространстве модели» запасной шейдер не умеет.
                    (tex(t(0)), if !lighting::has(p, 12) && v.tangent.len() == n { tex(t(1)) } else { None }, p.flags[1], p.clamp & 3)
                }
                Material::Effect(e) => (tex(&e.source), None, e.flags[1], e.clamp as u32 & 3),
                Material::Water { .. } | Material::Sky { .. } | Material::None(_) => (None, None, 0x10, 3),
            };
            let bones: Vec<Transform> = if posed { m.bones.iter().map(|b| b.rest.unwrap_or(m.world).then(&b.offset)).collect() } else { vec![] };
            let skinned = !bones.is_empty();
            let mut depth = blend.is_some() as usize;
            let mut game = None;
            let mut rigid = false;
            let mut fade = 1.0;
            let mut haze = None;
            let ready: Result<Game> = match &m.material {
                Material::Lighting { p, .. } if p.flags[0] & REFRACTION != 0 => {
                    haze = Some(warp(p));
                    (depth, blend) = (1, Some(OVER));
                    Err(anyhow::anyhow!(""))
                }
                Material::Lighting { p, textures } => {
                    if !lighting::has(p, 31) { depth = 2 } else { depth = !lighting::has(p, 32) as usize }
                    let t = Technique::new(p, v.color.len() == n, alpha_test, skinned);
                    if (v.normal.len() != n || v.tangent.len() != n) && !t.is(flag::MODEL_SPACE_NORMALS) {
                        Err(anyhow::anyhow!(t!("нет нормалей или касательных")))
                    } else {
                        self.programs(LIGHTING, t.vertex(), t.pixel()).map(|_| {
                            let (g, mask) = self.lighting_textures(t, textures, &mut tex);
                            Game { surface: Surface::Lighting(t, Box::new(p.clone()), mask), group: LIGHTING, vs: t.vertex(), ps: t.pixel(), world: m.world, face: if skinned { None } else { m.billboard }, bones: vec![], joints: vec![], tex: g }
                        })
                    }
                }
                Material::Effect(e) => {
                    if !effect::has(e, 31) { depth = 2 } else { depth = !effect::has(e, 32) as usize }
                    let palette = if e.greyscale.is_empty() { None } else { tex(&e.greyscale) };
                    self.pack.as_ref().context(t!("нет файла шейдеров игры")).and_then(|p| effect::technique(&p.groups[EFFECT], e, m.alpha, skinned, palette.is_some()).map_err(|k| anyhow::anyhow!(tf!("в игре нет шейдера эффекта {k:#x}")))).and_then(|(vs, ps)| {
                        if effect::has(e, 6) && v.normal.len() != n {
                            anyhow::bail!(t!("нет нормалей"));
                        }
                        self.programs(EFFECT, vs, ps)?;
                        let mut g: [Option<View>; 16] = Default::default();
                        g[0] = Some(base.clone().unwrap_or_else(|| self.white.clone()));
                        // Глубина сцены: пока «ничего сзади нет».
                        g[3] = Some(self.white.clone());
                        g[4] = palette;
                        // Без шейдера с костями фигура ставится в позу здесь, а шейдер получает готовые места.
                        rigid = skinned && vs & effect::flag::SKINNED == 0;
                        let world = if rigid { Transform::default() } else { m.world };
                        Ok(Game { surface: Surface::Effect(e.clone().into()), group: EFFECT, vs, ps, world, face: if skinned { None } else { m.billboard }, bones: vec![], joints: vec![], tex: g })
                    })
                }
                Material::Water { look, uv } => {
                    let uv = *uv && v.uv.len() == n;
                    self.pack.as_ref().context(t!("нет файла шейдеров игры")).and_then(|p| water::technique(&p.groups[WATER], uv).map_err(|k| anyhow::anyhow!(tf!("в игре нет шейдера воды {k:#x}")))).and_then(|k| {
                        self.programs(WATER, k, k)?;
                        let mut g: [Option<View>; 16] = Default::default();
                        for i in 0..3 {
                            g[4 + i] = Some(tex(&look.textures[i]).unwrap_or_else(|| self.flat.clone()));
                        }
                        // Без преломления в шейдере прозрачность приходится делать смешиванием.
                        (depth, blend, fade) = (1, Some(if k & water::REFRACTION != 0 { OVER } else { BY_FACTOR }), look.opacity.max(0.3));
                        Ok(Game { surface: Surface::Water(look.clone(), uv), group: WATER, vs: k, ps: k, world: m.world, face: None, bones: vec![], joints: vec![], tex: g })
                    })
                }
                Material::Sky { .. } | Material::None(_) => Err(anyhow::anyhow!("")),
            };
            match ready {
                Ok(g) => game = Some(g),
                Err(e) if haze.is_some() || matches!(m.material, Material::Sky { .. } | Material::None(_)) => drop(e),
                Err(e) => plain.push(format!("«{}»: {e:#}", m.name)),
            }
            // Места своих вершин и костей шейдер игры считает сам.
            let own = game.is_some() && !rigid;
            // Запасному шейдеру вершины нужны уже на местах, шейдеру игры — в пространстве предмета.
            let placed = m.placed();
            for p in placed.iter().filter(|p| p.iter().all(|x| x.is_finite())) {
                let (lo, hi) = ends.get_or_insert((*p, *p));
                (0..3).for_each(|i| (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i])));
            }
            let turn = |i: usize, a: &[[f32; 3]]| a.get(i).map(|x| if own { *x } else { m.turned(i, *x) }).unwrap_or_default();
            let soft = |x: [f32; 3], w: f32| [x[0] * 0.5 + 0.5, x[1] * 0.5 + 0.5, x[2] * 0.5 + 0.5, w * 0.5 + 0.5];
            let keep_alpha = match &m.material {
                Material::Lighting { p, .. } => lighting::has(p, 3),
                Material::Effect(e) => effect::has(e, 3),
                Material::Water { .. } | Material::Sky { .. } | Material::None(_) => true,
            } && !scene.grass;
            let verts: Vec<Vertex> = (0..n).map(|i| {
                let p = if own { v.pos[i] } else { placed[i] };
                let b = turn(i, &v.bitangent);
                let mut c = v.color.get(i).copied().unwrap_or([1.0; 4]);
                // Прозрачность вершин действует, только если материал о ней просит.
                if !keep_alpha {
                    c[3] = 1.0;
                }
                Vertex { p: [p[0], p[1], p[2], b[0]], uv: v.uv.get(i).copied().unwrap_or_default(), n: soft(turn(i, &v.normal), b[1]), t: soft(turn(i, &v.tangent), b[2]), c, right: 0.0, w: [1.0, 0.0, 0.0, 0.0], k: [0; 4] }
            }).collect();
            // SAFETY: длины буферов взяты из тех же векторов.
            let buf = |data: *const core::ffi::c_void, bytes: usize, bind: D3D11_BIND_FLAG| unsafe { make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: bind.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: data, ..Default::default() }), o)) };
            // Частицы меняются каждый кадр.
            // SAFETY: то же.
            let live = |data: *const core::ffi::c_void, bytes: usize| unsafe { make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: data, ..Default::default() }), o)) };
            let center = { let mut c = [0.0f32; 3]; placed.iter().for_each(|p| (0..3).for_each(|i| c[i] += p[i] / n as f32)); c };
            // Костей может быть больше, чем принимает шейдер: тогда форма рисуется частями.
            let groups = if own && skinned { split(&m.tris, &v.skin, bones.len(), PALETTE) } else { vec![(index, vec![])] };
            for (index, used) in groups {
                let mut part = verts.clone();
                if !used.is_empty() {
                    let at = |b: u8| used.iter().position(|x| *x == b).unwrap_or(0) as u8;
                    for (x, (w, k)) in part.iter_mut().zip(&v.skin) {
                        // Вершина без весов держится за первую кость набора, а не падает в начало координат.
                        if w.iter().sum::<f32>() > 0.0 {
                            (x.w, x.k) = (*w, std::array::from_fn(|i| if w[i] > 0.0 { at(k[i]) } else { 0 }));
                        }
                    }
                }
                parts.push(Part {
                    stride: size_of::<Vertex>() as u32,
                    vb: if m.at.cloud { live(part.as_ptr().cast(), size_of_val(&part[..]))? } else { buf(part.as_ptr().cast(), size_of_val(&part[..]), D3D11_BIND_VERTEX_BUFFER)? },
                    ib: buf(index.as_ptr().cast(), size_of_val(&index[..]), D3D11_BIND_INDEX_BUFFER)?,
                    count: index.len() as u32,
                    base: base.clone().unwrap_or_else(|| self.white.clone()),
                    normal: normal.clone(),
                    game: game.as_ref().map(|g| Game { surface: match &g.surface { Surface::Lighting(t, p, m) => Surface::Lighting(*t, p.clone(), *m), Surface::Effect(e) => Surface::Effect(e.clone()), Surface::Water(w, uv) => Surface::Water(w.clone(), *uv) }, tex: g.tex.clone(), bones: used.iter().map(|b| bones[*b as usize]).collect(), joints: used.iter().map(|b| (m.bones[*b as usize].name.to_lowercase(), m.bones[*b as usize].offset)).collect(), ..*g }),
                    clamp: clamp as usize,
                    cut: if alpha_test { cut as f32 / 255.0 } else { 0.0 },
                    blend,
                    // Лента из частиц может вывернуться любой стороной.
                    two_sided: flags2 & 0x10 != 0 || m.at.cloud,
                    depth,
                    center,
                    hang: m.hang.as_ref().map(|(n, t)| (n.to_lowercase(), *t)),
                    mesh: number,
                    sign: m.at.sign,
                    hidden: false,
                    fixed: rigid || skinned,
                    wire: m.at.wire,
                    rest: m.world,
                    shift: None,
                    fade,
                    haze,
                    cloud: m.at.cloud.then_some(n / 4),
                });
            }
        }
        let (lo, hi) = ends.unwrap_or_default();
        let ball = (std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0), (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0);
        Ok(Model { parts, uses, ball, time: 0.0, missing, plain })
    }

    /// Земля ячейки: четыре четверти, в каждой до шести слоёв.
    pub fn land(&self, l: &Land, shelf: &mut Shelf, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Model> {
        let (mut missing, mut uses) = (vec![], vec![]);
        let mut tex = |p: &str| -> Option<View> {
            let k = p.to_lowercase();
            let r = shelf.0.entry(k.clone()).or_insert_with(|| read(p).context(t!("файла нет")).and_then(|b| texture(&self.dev, &Texture::read(&b)?)).map_err(|e| format!("{p}: {e:#}")));
            if !uses.contains(&k) {
                uses.push(k);
                missing.extend(r.as_ref().err().cloned());
            }
            r.as_ref().ok().cloned()
        };
        // Точки считаются от угла ячейки: далеко от начала мира дробных знаков уже не хватает.
        let corner = l.point(0, 0);
        let world = Transform { t: [corner[0], corner[1], 0.0], ..Default::default() };
        let (mut parts, mut plain) = (vec![], vec![]);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        l.heights.iter().for_each(|h| (lo, hi) = (lo.min(*h), hi.max(*h)));
        for (q, quad) in l.quads.iter().enumerate().filter(|x| !x.1.hidden) {
            // Лишние слои шейдер не примет: остаются самые заметные, основа — всегда.
            let mut top: Vec<usize> = (1..quad.layers.len()).collect();
            top.sort_by(|a, b| quad.layers[*b].weight.iter().sum::<f32>().total_cmp(&quad.layers[*a].weight.iter().sum::<f32>()));
            top.truncate(LAYERS - 1);
            top.sort_unstable();
            let used: Vec<usize> = std::iter::once(0).chain(top).collect();
            let mut g: [Option<View>; 16] = Default::default();
            let mut gloss = [30.0f32; LAYERS + 2];
            for i in 0..LAYERS {
                let layer = used.get(i).map(|k| &quad.layers[*k]);
                g[i] = Some(layer.and_then(|l| tex(&l.textures[0])).unwrap_or_else(|| self.black.clone()));
                g[7 + i] = Some(layer.and_then(|l| tex(&l.textures[1])).unwrap_or_else(|| self.flat.clone()));
                // У земли из модов PBR маска блика залита целиком, а силы блика у слоёв общая: такой слой остаётся без блика.
                gloss[i] = layer.map_or(30.0, |l| if l.textures[0].to_lowercase().contains("pbr\\") { 1e6 } else { l.gloss });
            }
            let (x0, y0) = ((q % 2) * 16, (q / 2) * 16);
            let soft = |v: [f32; 3], w: f32| [v[0] * 0.5 + 0.5, v[1] * 0.5 + 0.5, v[2] * 0.5 + 0.5, w * 0.5 + 0.5];
            let verts: Vec<Soil> = (0..HALF * HALF).map(|k| {
                let (x, y) = (k % HALF, k / HALF);
                let at = (y0 + y) * SIDE + x0 + x;
                let (n, c) = (l.normals[at], l.colors[at]);
                // Касательные вдоль сторон света, по склону.
                let unit = |v: [f32; 3]| { let k = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6); v.map(|x| x / k) };
                let (t, b) = (unit([n[2], 0.0, -n[0]]), unit([0.0, n[2], -n[1]]));
                let mut w: [f32; 8] = std::array::from_fn(|i| used.get(i).map_or(0.0, |u| quad.layers[*u].weight[k]));
                let sum = w.iter().sum::<f32>().max(1e-6);
                w.iter_mut().for_each(|x| *x /= sum);
                let p = l.point(x0 + x, y0 + y);
                Soil { p: [p[0] - corner[0], p[1] - corner[1], p[2], b[0]], uv: [(x0 + x) as f32 * TILES / 16.0, -((y0 + y) as f32) * TILES / 16.0], n: soft(n, b[1]), t: soft(t, b[2]), c: [c[0], c[1], c[2], 1.0], a: [w[0], w[1], w[2], w[3]], b: [w[4], w[5], 0.0, 0.0] }
            }).collect();
            let index: Vec<u16> = (0..16).flat_map(|j| (0..16).flat_map(move |i| fk_core::land::square(i, j, HALF))).flatten().map(|i| i as u16).collect();
            // SAFETY: длины буферов взяты из тех же векторов.
            let buf = |data: *const core::ffi::c_void, bytes: usize, bind: D3D11_BIND_FLAG| unsafe { make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: bind.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: data, ..Default::default() }), o)) };
            let t = Technique(kind::LAND << 24 | flag::VERTEX_COLOR | flag::SPECULAR);
            let mat = Lighting { flags: [1 | 1 << 31, 1 | 1 << 5], alpha: 1.0, specular: [1.0; 3], specular_mult: 1.0, glossiness: 30.0, uv_scale: [1.0; 2], extra: gloss.to_vec(), ..Default::default() };
            let game = match self.programs(LIGHTING, t.vertex(), t.pixel()) {
                Ok(_) => Some(Game { surface: Surface::Lighting(t, Box::new(mat), false), group: LIGHTING, vs: t.vertex(), ps: t.pixel(), world, face: None, bones: vec![], joints: vec![], tex: g.clone() }),
                Err(e) => {
                    plain.push(tf!("земля: {e:#}"));
                    None
                }
            };
            parts.push(Part {
                stride: size_of::<Soil>() as u32,
                vb: buf(verts.as_ptr().cast(), size_of_val(&verts[..]), D3D11_BIND_VERTEX_BUFFER)?, ib: buf(index.as_ptr().cast(), size_of_val(&index[..]), D3D11_BIND_INDEX_BUFFER)?, count: index.len() as u32,
                base: g[0].clone().unwrap(), normal: None, shift: game.is_none().then_some(world), game, clamp: 3, cut: 0.0, blend: None, two_sided: false, depth: 0,
                center: [corner[0] + x0 as f32 * 128.0 + 1024.0, corner[1] + y0 as f32 * 128.0 + 1024.0, (lo + hi) / 2.0], hang: None, mesh: q, sign: false, hidden: false, fixed: true, wire: false, rest: Transform::default(), fade: 1.0, haze: None, cloud: None,
            });
        }
        let half = [2048.0, 2048.0, (hi - lo) / 2.0];
        let ball = ([corner[0] + 2048.0, corner[1] + 2048.0, (lo + hi) / 2.0], half.iter().map(|x| x * x).sum::<f32>().sqrt());
        Ok(Model { parts, uses, ball, time: 0.0, missing, plain })
    }

    /// Текстуры обычной поверхности по гнёздам и есть ли маска отражения.
    fn lighting_textures(&self, t: Technique, textures: &[String], tex: &mut impl FnMut(&str) -> Option<View>) -> ([Option<View>; 16], bool) {
        let slot = |i: usize| textures.get(i).map_or("", |s| s.as_str());
        let mut g: [Option<View>; 16] = Default::default();
        let black = || self.black.clone();
        g[0] = Some(tex(slot(0)).unwrap_or_else(|| self.white.clone()));
        g[1] = Some(tex(slot(1)).unwrap_or_else(|| self.flat.clone()));
        let mut has_mask = false;
        match t.kind() {
            kind::ENVMAP | kind::EYE | kind::LAYERS => {
                let mask = tex(slot(5));
                has_mask = mask.is_some();
                g[4] = Some(tex(slot(4)).unwrap_or_else(|| self.black_cube.clone()));
                g[5] = Some(mask.unwrap_or_else(|| self.white.clone()));
                if t.kind() == kind::LAYERS {
                    g[8] = Some(tex(slot(6)).unwrap_or_else(black));
                }
            }
            kind::GLOW => g[6] = Some(tex(slot(2)).unwrap_or_else(black)),
            kind::PARALLAX => g[3] = tex(slot(3)),
            kind::FACE => {
                g[3] = Some(tex(slot(6)).unwrap_or_else(black));
                g[4] = Some(tex(slot(3)).unwrap_or_else(black));
            }
            _ => {}
        }
        if t.is(flag::SPECULAR) && t.is(flag::MODEL_SPACE_NORMALS) {
            g[2] = Some(tex(slot(7)).unwrap_or_else(black));
        }
        if t.is(flag::SOFT | flag::RIM) || t.kind() == kind::FACE {
            g[12] = Some(tex(slot(2)).unwrap_or_else(black));
        }
        if t.is(flag::BACK) {
            g[9] = Some(tex(slot(7)).unwrap_or_else(black));
        }
        (g, has_mask)
    }

    /// Шейдеры игры с этими номерами; создаются при первом обращении.
    fn programs(&self, group: usize, vs: u32, ps: u32) -> Result<(ID3D11VertexShader, ID3D11InputLayout, ID3D11PixelShader)> {
        let pack = self.pack.as_ref().context(t!("нет файла шейдеров игры"))?;
        let g = &pack.groups[group];
        let mut all = self.programs.borrow_mut();
        let (v, p) = ((group, true, vs), (group, false, ps));
        let (usual, soil) = (elements(), soil_elements());
        // SAFETY: байт-код живёт в `pack` дольше вызова, Direct3D проверяет его сам.
        unsafe {
            if let std::collections::hash_map::Entry::Vacant(e) = all.entry(v) {
                let c = pack.code(g.vs.get(&vs).with_context(|| tf!("в игре нет вершинного шейдера {vs:#x}"))?);
                e.insert(Program::Vertex(make(|o| self.dev.CreateVertexShader(c, None, o))?, make(|o| self.dev.CreateInputLayout(if group == LIGHTING && Technique(vs).kind() == kind::LAND { &soil[..] } else { &usual[..] }, c, o))?));
            }
            if let std::collections::hash_map::Entry::Vacant(e) = all.entry(p) {
                let c = pack.code(g.ps.get(&ps).with_context(|| tf!("в игре нет пиксельного шейдера {ps:#x}"))?);
                e.insert(Program::Pixel(make(|o| self.dev.CreatePixelShader(c, None, o))?));
            }
        }
        match (&all[&v], &all[&p]) {
            (Program::Vertex(a, l), Program::Pixel(b)) => Ok((a.clone(), l.clone(), b.clone())),
            _ => unreachable!(),
        }
    }
    /// Буфер констант гнезда `key` с этим содержимым.
    fn constants(&self, key: u32, data: &[f32]) -> Result<ID3D11Buffer> {
        let bytes = data.len().max(4) as u32 * 4;
        let mut all = self.buffers.borrow_mut();
        let k = key << 16 | bytes / 16;
        // SAFETY: размер буфера не больше размера данных.
        unsafe {
            if let std::collections::hash_map::Entry::Vacant(e) = all.entry(k) {
                e.insert(make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: bytes, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, o))?);
            }
            if data.len() >= 4 {
                self.ctx.UpdateSubresource(&all[&k], 0, None, data.as_ptr().cast(), 0, 0);
            }
        }
        Ok(all[&k].clone())
    }
    /// Смешивание по флагам `NiAlphaProperty`: биты 1–4 — источник, 5–8 — приёмник.
    /// Прозрачность самого кадра не пишется никогда: он накладывается на окно программы целиком.
    fn blend(&self, flags: Option<u16>) -> Result<ID3D11BlendState> {
        let mut all = self.blends.borrow_mut();
        let on = flags.is_some();
        let flags = flags.map(|f| f >> 1 & 0xFF);
        let k = flags.unwrap_or(1 << 4);
        if let Some(b) = all.get(&flags) {
            return Ok(b.clone());
        }
        let f = |x: u16| [D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_DEST_COLOR, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_DEST_ALPHA, D3D11_BLEND_INV_DEST_ALPHA, D3D11_BLEND_SRC_ALPHA_SAT, D3D11_BLEND_BLEND_FACTOR, D3D11_BLEND_INV_BLEND_FACTOR].get((x & 15) as usize).copied().unwrap_or(D3D11_BLEND_ONE);
        let mut d = D3D11_BLEND_DESC::default();
        d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: on.into(), SrcBlend: f(k), DestBlend: f(k >> 4), BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ZERO, DestBlendAlpha: D3D11_BLEND_ONE, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: 7 };
        // SAFETY: описание живёт до конца вызова.
        let b = unsafe { make(|o| self.dev.CreateBlendState(&d, o))? };
        all.insert(flags, b.clone());
        Ok(b)
    }
    #[allow(clippy::too_many_arguments)]
    fn draw_game(&self, g: &Game, p: &Part, at: &Transform, cam: &Camera, light: &Light, lamps: &[Lamp], time: f32, aspect: f32) -> Result<()> {
        let (vs, layout, ps) = self.programs(g.group, g.vs, g.ps)?;
        let group = &self.pack.as_ref().unwrap().groups[g.group];
        let (vsh, psh) = (&group.vs[&g.vs], &group.ps[&g.ps]);
        // Камера стоит в начале координат, места считаются от неё.
        let eye = cam.eye();
        let near = |t: &Transform| Transform { t: std::array::from_fn(|i| t.t[i] - eye[i]), ..*t };
        let world = near(&g.face.map_or_else(|| at.then(&g.world), |b| cam.face(&Billboard { node: at.then(&b.node), ..b })));
        let (v, x): (Buffers, Buffers) = match &g.surface {
            Surface::Lighting(t, m, mask) => (lighting::vertex_buffers(vsh, *t, m, &world, [0.0; 3], &light.fog), lighting::pixel_buffers(psh, *t, m, &world, light, lamps, *mask)),
            Surface::Effect(e) => (effect::vertex_buffers(vsh, e, &world, &light.fog), effect::pixel_buffers(psh, e, light, p.cut)),
            Surface::Water(w, uv) => {
                let view = cam.centered().matrix(aspect);
                (water::vertex_buffers(vsh, w, *uv, &world, eye, &view, time, &light.fog), water::pixel_buffers(psh, w, light, &world, &view, self.target.as_ref().map_or((1, 1), |t| (t.size.0 * t.scale, t.size.1 * t.scale))))
            }
        };
        let c = &self.ctx;
        // SAFETY: все объекты созданы этим же устройством.
        unsafe {
            c.IASetInputLayout(&layout);
            c.VSSetShader(&vs, None);
            c.PSSetShader(&ps, None);
            for i in 0..3u32 {
                c.VSSetConstantBuffers(i, Some(&[Some(self.constants(i, &v[i as usize])?)]));
                c.PSSetConstantBuffers(i, Some(&[Some(self.constants(i + 3, &x[i as usize])?)]));
            }
            if !g.bones.is_empty() {
                let mut b: Vec<f32> = g.bones.iter().flat_map(|b| lighting::rows(&near(&at.then(b)))).collect();
                b.resize(PALETTE * 12, 0.0);
                let b = Some(self.constants(8, &b)?);
                // Прошлый кадр и текущий: модель стоит на месте.
                c.VSSetConstantBuffers(9, Some(&[b.clone(), b]));
            }
            c.PSSetConstantBuffers(11, Some(&[Some(self.constants(7, &[p.cut, 0.0, 0.0, 0.0])?)]));
            c.PSSetShaderResources(0, Some(&g.tex));
            let s = &self.samplers;
            // Гнездо 4: у обычной поверхности — отражение, оно повторяется; у эффекта — палитра, она не должна
            // замыкаться с последней строки на первую (предположение: режим палитры в файле шейдеров не записан).
            let four = if g.group == EFFECT { 0 } else { 3 };
            let smp: [Option<ID3D11SamplerState>; 16] = std::array::from_fn(|i| Some(s[if i == 4 { four } else { p.clamp }].clone()));
            c.PSSetSamplers(0, Some(&smp));
        }
        Ok(())
    }

    /// Линии и грани без света; `vp` — матрица кадра.
    fn strokes(&self, s: &Strokes, vp: &[[f32; 4]; 4]) -> Result<()> {
        let (v, runs) = Self::ink_of(s);
        if v.is_empty() {
            return Ok(());
        }
        let mut hold = self.dots.borrow_mut();
        let c = &self.ctx;
        // SAFETY: в буфере не меньше места, чем вершин.
        unsafe {
            if hold.as_ref().is_none_or(|h| h.1 < v.len()) {
                let n = v.len().next_power_of_two();
                *hold = Some((make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: (n * size_of::<Dot>()) as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, None, o))?, n));
            }
            let vb = &hold.as_ref().unwrap().0;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(v.as_ptr(), m.pData.cast(), v.len());
            c.Unmap(vb, 0);
            self.draw_ink(vb, runs, vp)
        }
    }
    /// Большой рисунок: в видеопамять он уходит один раз.
    fn draw_sheet(&self, vp: &[[f32; 4]; 4]) -> Result<()> {
        let mut hold = self.laid.borrow_mut();
        if hold.as_ref().map(|h| &h.0) != self.sheet.as_ref() {
            *hold = None;
        }
        let Some(s) = &self.sheet else { return Ok(()) };
        if hold.is_none() {
            let (v, runs) = Self::ink_of(&s.0);
            if v.is_empty() {
                return Ok(());
            }
            // SAFETY: длина буфера взята из того же вектора.
            let vb = unsafe { make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of_val(&v[..]) as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: v.as_ptr().cast(), ..Default::default() }), o))? };
            *hold = Some((s.clone(), vb, runs));
        }
        let (_, vb, runs) = hold.as_ref().unwrap();
        self.draw_ink(vb, runs.clone(), vp)
    }
    /// Вершины рисунка и что из них рисовать: вид, от, до, глубина.
    #[allow(clippy::type_complexity)]
    fn ink_of(s: &Strokes) -> (Vec<Dot>, Vec<Run>) {
        let dots = |v: &mut Vec<Dot>, p: &[[f32; 3]], c: [f32; 4]| v.extend(p.iter().map(|p| Dot { p: *p, c }));
        let mut v = vec![];
        let mut runs = vec![];
        for (lines, faces, depth) in [(&s.lines, &s.faces, 1), (&s.top_lines, &s.top_faces, 2)] {
            let at = v.len();
            faces.iter().for_each(|f| dots(&mut v, &f.0, f.1));
            runs.push((D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, at, v.len(), depth));
            let at = v.len();
            lines.iter().for_each(|l| dots(&mut v, &l.0, l.1));
            runs.push((D3D_PRIMITIVE_TOPOLOGY_LINELIST, at, v.len(), depth));
        }
        (v, runs)
    }
    fn draw_ink(&self, vb: &ID3D11Buffer, runs: Vec<Run>, vp: &[[f32; 4]; 4]) -> Result<()> {
        let c = &self.ctx;
        // SAFETY: буфер создан этим же устройством, а отрезки взяты из его вершин.
        unsafe {
            let f = Frame { vp: *vp, light: [0.0; 4], par: [0.0; 4] };
            c.UpdateSubresource(&self.frame, 0, None, (&f as *const Frame).cast(), 0, 0);
            c.IASetInputLayout(&self.ink.2);
            c.VSSetShader(&self.ink.0, None);
            c.PSSetShader(&self.ink.1, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.frame.clone())]));
            c.IASetVertexBuffers(0, 1, Some(&Some(vb.clone())), Some(&(size_of::<Dot>() as u32)), Some(&0));
            c.RSSetState(&self.raster[1]);
            c.OMSetBlendState(&self.blend(Some(1 | 6 << 1 | 7 << 5))?, None, u32::MAX);
            for (kind, from, to, depth) in runs.into_iter().filter(|r| r.2 > r.1) {
                c.IASetPrimitiveTopology(kind);
                c.OMSetDepthStencilState(&self.depths[depth], 0);
                c.Draw((to - from) as u32, from as u32);
            }
        }
        Ok(())
    }

    fn target(&mut self, w: u32, h: u32) -> Result<()> {
        if self.target.as_ref().is_some_and(|t| t.size == (w, h) && t.smooth == self.smooth) {
            return Ok(());
        }
        let (cf, df) = (DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT);
        let scale = if self.smooth == Smooth::Full && w.max(h) <= 8192 { 2 } else { 1 };
        let want: &[u32] = match self.smooth {
            Smooth::Off => &[],
            Smooth::Edges => &[8, 4, 2],
            Smooth::Full => &[4, 2],
        };
        // SAFETY: описания живут до конца вызова.
        unsafe {
            // Берём столько проб, сколько умеет видеокарта.
            let can = |f, n| self.dev.CheckMultisampleQualityLevels(f, n).is_ok_and(|q| q > 0);
            let samples = want.iter().copied().find(|n| can(cf, *n) && can(df, *n)).unwrap_or(1);
            let desc = |f, k: u32, mips: u32, n: u32, usage, bind: i32, cpu: i32, misc: i32| D3D11_TEXTURE2D_DESC { Width: w * k, Height: h * k, MipLevels: mips, ArraySize: 1, Format: f, SampleDesc: DXGI_SAMPLE_DESC { Count: n, Quality: 0 }, Usage: usage, BindFlags: bind as u32, CPUAccessFlags: cpu as u32, MiscFlags: misc as u32 };
            let tex = |d: D3D11_TEXTURE2D_DESC| make(|o| self.dev.CreateTexture2D(&d, None, o));
            let (rt, usual) = (D3D11_BIND_RENDER_TARGET.0, D3D11_USAGE_DEFAULT);
            let color: ID3D11Texture2D = tex(desc(cf, scale, 1, samples, usual, rt, 0, 0))?;
            let depth: ID3D11Texture2D = tex(desc(DXGI_FORMAT_R24G8_TYPELESS, scale, 1, samples, usual, D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0, 0, 0))?;
            let dsv = D3D11_DEPTH_STENCIL_VIEW_DESC { Format: df, ViewDimension: if samples > 1 { D3D11_DSV_DIMENSION_TEXTURE2DMS } else { D3D11_DSV_DIMENSION_TEXTURE2D }, ..Default::default() };
            let deep = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS, ViewDimension: if samples > 1 { D3D11_SRV_DIMENSION_TEXTURE2DMS } else { D3D11_SRV_DIMENSION_TEXTURE2D }, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
            let whole: ID3D11Texture2D = tex(desc(cf, scale, scale, 1, usual, rt | D3D11_BIND_SHADER_RESOURCE.0, 0, D3D11_RESOURCE_MISC_GENERATE_MIPS.0))?;
            let one = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: cf, ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
            let scene = make(|o| self.dev.CreateShaderResourceView(&whole, Some(&one), o))?;
            let view = make(|o| self.dev.CreateShaderResourceView(&whole, None, o))?;
            let stage = tex(desc(cf, 1, 1, 1, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0, 0))?;
            self.target = Some(Target { size: (w, h), smooth: self.smooth, scale, samples, rtv: make(|o| self.dev.CreateRenderTargetView(&color, None, o))?, dsv: make(|o| self.dev.CreateDepthStencilView(&depth, Some(&dsv), o))?, deep: make(|o| self.dev.CreateShaderResourceView(&depth, Some(&deep), o))?, color, whole: (whole, view), scene, stage });
        }
        Ok(())
    }

    /// Буферы для списка простых вершин.
    fn cuts(&self, v: &[Light3], index: &[u16], tex: Option<View>) -> Result<Cut> {
        // SAFETY: длины буферов взяты из тех же срезов.
        let buf = |data: *const core::ffi::c_void, bytes: usize, bind: D3D11_BIND_FLAG| unsafe { make(|o| self.dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: bind.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: data, ..Default::default() }), o)) };
        Ok(Cut { vb: buf(v.as_ptr().cast(), size_of_val(v), D3D11_BIND_VERTEX_BUFFER)?, ib: buf(index.as_ptr().cast(), size_of_val(index), D3D11_BIND_INDEX_BUFFER)?, count: index.len() as u32, tex })
    }
    /// Небо: купол, облака по слоям, звёзды и солнце. `clouds` — текстура каждого слоя погоды.
    pub fn heaven(&self, dome: Option<&Scene>, layers: Option<&Scene>, stars: Option<&Scene>, clouds: &[(usize, String)], sun: [&str; 2], shelf: &mut Shelf, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Heaven> {
        let mut missing = vec![];
        let mut tex = |p: &str| -> Option<View> {
            if p.is_empty() {
                return None;
            }
            let r = shelf.0.entry(p.to_lowercase()).or_insert_with(|| read(p).context(t!("файла нет")).and_then(|b| texture(&self.dev, &Texture::read(&b)?)).map_err(|e| format!("{p}: {e:#}")));
            missing.extend(r.as_ref().err().cloned());
            r.as_ref().ok().cloned()
        };
        let part = |m: &fk_model::scene::Mesh, t: Option<View>| {
            let v: Vec<Light3> = m.verts.pos.iter().enumerate().map(|(i, p)| Light3 { p: m.world.point(*p), uv: m.verts.uv.get(i).copied().unwrap_or_default(), c: m.verts.color.get(i).copied().unwrap_or([1.0; 4]) }).collect();
            let k: Vec<u16> = m.tris.iter().flatten().copied().collect();
            self.cuts(&v, &k, t)
        };
        let mut h = Heaven { dome: vec![], clouds: vec![], stars: vec![], sun: vec![], missing: vec![] };
        for m in dome.iter().flat_map(|s| &s.meshes) {
            h.dome.push(part(m, None)?);
        }
        for (i, m) in layers.iter().flat_map(|s| &s.meshes).enumerate() {
            let t = clouds.iter().find(|c| c.0 == i).and_then(|c| tex(&c.1));
            h.clouds.push(match t { Some(t) => Some(part(m, Some(t))?), None => None });
        }
        for m in stars.iter().flat_map(|s| &s.meshes) {
            if let fk_model::scene::Material::Sky { texture, .. } = &m.material {
                if let Some(t) = tex(texture) {
                    h.stars.push(part(m, Some(t))?);
                }
            }
        }
        for (i, p) in sun.iter().enumerate() {
            let Some(t) = tex(p) else { continue };
            // Размер солнца в игре задают её настройки; здесь он подобран на глаз.
            let r = [0.045, 0.16][i];
            let v = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|q: [f32; 2]| Light3 { p: [q[0] * r, q[1] * r, 1.0], uv: [(q[0] + 1.0) / 2.0, (1.0 - q[1]) / 2.0], c: [1.0; 4] });
            h.sun.push(self.cuts(&v, &[0, 1, 2, 0, 2, 3], Some(t))?);
        }
        h.missing = missing;
        Ok(h)
    }
    /// Растения одним рисунком: места вершин в мире, координаты текстуры, цвет; четвёртое число цвета — сила ветра.
    #[allow(clippy::type_complexity)]
    pub fn flora(&self, parts: &[(String, Vec<([f32; 3], [f32; 2], [f32; 4])>)], cut: f32, sway: f32, shelf: &mut Shelf, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Flora> {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut cuts = vec![];
        for (path, verts) in parts {
            let r = shelf.0.entry(path.to_lowercase()).or_insert_with(|| read(path).context(t!("файла нет")).and_then(|b| texture(&self.dev, &Texture::read(&b)?)).map_err(|e| format!("{path}: {e:#}")));
            let Ok(t) = r.clone() else { continue };
            verts.iter().for_each(|v| (0..3).for_each(|i| (lo[i], hi[i]) = (lo[i].min(v.0[i]), hi[i].max(v.0[i]))));
            // Номера вершин двухбайтовые: большие списки делятся на части по целым треугольникам.
            for part in verts.chunks(65_535 / 3 * 3) {
                let v: Vec<Light3> = part.iter().map(|v| Light3 { p: v.0, uv: v.1, c: v.2 }).collect();
                let k: Vec<u16> = (0..v.len() as u32).map(|i| i as u16).collect();
                cuts.push(self.cuts(&v, &k, Some(t.clone()))?);
            }
        }
        let ball = if cuts.is_empty() { ([0.0; 3], 0.0) } else { (std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0), (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0) };
        Ok(Flora { cuts, ball, cut, sway })
    }
    #[allow(clippy::too_many_arguments)]
    fn air(&self, seen: &[&Item], flora: &[&Flora], cam: &Camera, light: &Light, vp: &[[f32; 4]; 4], aspect: f32, time: f32) -> Result<()> {
        let (c, o, t) = (&self.ctx, &self.own, self.target.as_ref().unwrap());
        let none: [Option<View>; 3] = Default::default();
        // SAFETY: все объекты созданы этим же устройством, буфер того же размера, что и структура.
        unsafe {
            let fill = |f: &AirBuf| c.UpdateSubresource(&o.buf, 0, None, (f as *const AirBuf).cast(), 0, 0);
            let set = |v: &ID3D11VertexShader, l: Option<&ID3D11InputLayout>, p: &ID3D11PixelShader| {
                c.IASetInputLayout(l);
                c.VSSetShader(v, None);
                c.PSSetShader(p, None);
                c.VSSetConstantBuffers(0, Some(&[Some(o.buf.clone())]));
                c.PSSetConstantBuffers(0, Some(&[Some(o.buf.clone())]));
                c.PSSetSamplers(0, Some(&[Some(self.samplers[3].clone())]));
            };
            let draw = |k: &Cut| {
                if let Some(t) = &k.tex {
                    c.PSSetShaderResources(0, Some(&[Some(t.clone())]));
                }
                c.IASetVertexBuffers(0, 1, Some(&Some(k.vb.clone())), Some(&(size_of::<Light3>() as u32)), Some(&0));
                c.IASetIndexBuffer(&k.ib, DXGI_FORMAT_R16_UINT, 0);
                c.DrawIndexed(k.count, 0, 0);
            };
            // Прожекторы добавляют свет к тому, что уже нарисовано.
            if !self.beams.is_empty() {
                set(&o.lit.0, Some(&o.lit.1), &o.beam);
                c.RSSetState(&o.near);
                c.OMSetBlendState(&self.blend(Some(1))?, None, u32::MAX);
                c.OMSetDepthStencilState(&self.depths[1], 0);
                for b in &self.beams {
                    for i in seen {
                        let (p, r) = (i.at.point(i.model.ball.0), i.model.ball.1 * i.at.s);
                        if i.fade < 1.0 || (0..3).map(|k| (p[k] - b.pos[k]).powi(2)).sum::<f32>().sqrt() > r + b.radius {
                            continue;
                        }
                        for p in i.model.parts.iter().filter(|p| !p.hidden && !p.wire && !p.sign && p.blend.is_none() && p.haze.is_none()) {
                            // Фигуры с костями вершины ставит шейдер игры: здесь их мест нет.
                            let own = match &p.game { Some(g) if !g.bones.is_empty() || g.group != LIGHTING => continue, Some(g) => g.world, None => p.shift.unwrap_or_default() };
                            let w = i.at.then(&own);
                            let back = inverse(&w);
                            let (cos, inner) = b.cone();
                            let at = back.point(b.pos);
                            let dir = back.rot(b.dir);
                            let l = b.radius / w.s.max(1e-6);
                            fill(&AirBuf { vp: onto(vp, &w), a: [at[0], at[1], at[2], 0.0], b: [dir[0], dir[1], dir[2], 1.0 / (l * l)], c: [b.color[0], b.color[1], b.color[2], p.cut], d: [cos, 1.0 / (inner - cos), 0.0, 0.0], ..Default::default() });
                            c.PSSetShaderResources(0, Some(&[Some(p.base.clone())]));
                            c.IASetVertexBuffers(0, 1, Some(&Some(p.vb.clone())), Some(&p.stride), Some(&0));
                            c.IASetIndexBuffer(&p.ib, DXGI_FORMAT_R16_UINT, 0);
                            c.DrawIndexed(p.count, 0, 0);
                        }
                    }
                }
            }
            // Трава и дальние деревья.
            if flora.iter().any(|f| !f.cuts.is_empty()) {
                set(&o.grow.0, Some(&o.grow.1), &o.leaf);
                c.RSSetState(&self.raster[if self.wire { 2 } else { 1 }]);
                c.OMSetBlendState(&self.blend(None)?, None, u32::MAX);
                c.OMSetDepthStencilState(&self.depths[0], 0);
                let up = |k: usize| light.ambient[k][2] + light.ambient[k][3];
                for f in flora.iter().filter(|f| inside(vp, f.ball.0, f.ball.1)) {
                    let sun = light.dir[2].max(0.0) * 0.7;
                    fill(&AirBuf { vp: *vp, a: [up(0), up(1), up(2), 0.0], b: [light.color[0] * sun, light.color[1] * sun, light.color[2] * sun, 0.0], c: [0.0, 0.0, 0.0, f.cut], d: [f.sway, f.sway * 0.4, time * 1.7, 0.0], ..Default::default() });
                    f.cuts.iter().for_each(&draw);
                }
            }
            if let Some((h, s)) = &self.sky {
                // Небо бесконечно далеко: место камеры на него не влияет.
                let turn = Camera { target: cam.forward(), distance: 1.0, fov: if cam.fov > 0.0 { cam.fov } else { 1.0 }, ..*cam };
                let sky = turn.matrix(aspect);
                let rgb = |c: [f32; 3], k: f32| [c[0], c[1], c[2], k];
                c.RSSetState(&self.raster[1]);
                c.OMSetDepthStencilState(&self.depths[1], 0);
                let (mix, add) = (self.blend(Some(1 | 6 << 1 | 7 << 5))?, self.blend(Some(1))?);
                set(&o.dome.0, Some(&o.dome.1), &o.heaven);
                c.OMSetBlendState(&mix, None, u32::MAX);
                fill(&AirBuf { vp: sky, a: rgb(s.horizon, 0.0), b: rgb(s.lower, 0.0), c: rgb(s.upper, 0.0), ..Default::default() });
                h.dome.iter().for_each(&draw);
                c.PSSetShader(&o.star, None);
                c.OMSetBlendState(&add, None, u32::MAX);
                if s.stars.iter().any(|x| *x > 0.01) {
                    fill(&AirBuf { vp: sky, a: rgb(s.stars, 1.0), ..Default::default() });
                    h.stars.iter().for_each(&draw);
                }
                if s.day {
                    // Квадрат солнца повёрнут к камере.
                    let z = s.to_sun;
                    let x = { let v = [-z[1], z[0], 0.0]; let l = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-4); v.map(|k| k / l) };
                    let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
                    let w = Transform { r: std::array::from_fn(|i| [x[i], y[i], z[i]]), t: [0.0; 3], s: 1.0 };
                    fill(&AirBuf { vp: onto(&sky, &w), a: rgb(s.sun, 1.0), ..Default::default() });
                    h.sun.iter().for_each(&draw);
                }
                c.PSSetShader(&o.cloud, None);
                c.OMSetBlendState(&mix, None, u32::MAX);
                for (i, color, alpha, shift) in &s.clouds {
                    if let Some(Some(k)) = h.clouds.get(*i) {
                        fill(&AirBuf { vp: sky, a: rgb(*color, *alpha), d: [shift[0], shift[1], 0.0, 0.0], ..Default::default() });
                        draw(k);
                    }
                }
            }
            if light.fog.on() {
                // Глубину читает шейдер, поэтому писать в неё в это время нельзя.
                c.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), None);
                set(&o.cover, None, if t.samples > 1 { &o.fogm } else { &o.fog1 });
                c.RSSetState(&self.raster[1]);
                // Цвет тумана уже умножен на его долю: так у края предмета усредняются обе стороны.
                c.OMSetBlendState(&self.blend(Some(1 | 7 << 5))?, None, u32::MAX);
                c.OMSetDepthStencilState(&self.depths[2], 0);
                let m = cam.centered().matrix(aspect);
                let f = cam.forward();
                // Глубина от расстояния: z = A + B / w. Без перспективы — A + B·w.
                let (p, q) = (f, f.map(|x| x * 1000.0));
                let depth = |v: [f32; 3]| { let r = |i: usize| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + m[i][3]; r(2) / r(3) };
                let (z1, z2) = (depth(p), depth(q));
                let e = if cam.fov > 0.0 { let k = (z1 - z2) / (1.0 - 1.0 / 1000.0); [z1 - k, k, 1.0, 0.0] } else { let k = (z2 - z1) / 999.0; [z1 - k, k, 0.0, 0.0] };
                let (fog, tan) = (&light.fog, (cam.fov / 2.0).tan());
                fill(&AirBuf { a: [fog.near[0], fog.near[1], fog.near[2], 0.0], b: [fog.far[0], fog.far[1], fog.far[2], 0.0], c: fog.params(), d: [tan * aspect, tan, t.samples as f32, 0.0], e, ..Default::default() });
                c.PSSetShaderResources(if t.samples > 1 { 1 } else { 2 }, Some(&[Some(t.deep.clone())]));
                c.Draw(3, 0);
                c.PSSetShaderResources(0, Some(&none));
                c.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), &t.dsv);
            }
        }
        Ok(())
    }

    /// Привести модель к состоянию проигрывателя.
    pub fn play(&self, model: &mut Model, f: &fk_model::play::Frame, cam: &Camera) -> Result<()> {
        model.pose(&f.nodes);
        model.time = f.time;
        let (_, _, forward) = cam.axes();
        for p in &mut model.parts {
            let Some(s) = f.states.get(p.mesh) else { continue };
            p.hidden = !s.seen;
            if let (Some(c), true) = (s.cut, p.cut > 0.0) {
                p.cut = c.max(1e-4);
            }
            if let (Some(most), Some(q)) = (p.cloud, &s.quads) {
                let q = &q[..q.len().min(most)];
                p.count = q.len() as u32 * 6;
                p.hidden |= q.is_empty();
                if !q.is_empty() {
                    (0..3).for_each(|i| p.center[i] = q.iter().map(|q| (q.p[0][i] + q.p[2][i]) / 2.0).sum::<f32>() / q.len() as f32);
                    let n = forward.map(|x| 0.5 - x * 0.5);
                    let v: Vec<Vertex> = q.iter().flat_map(|q| (0..4).map(move |i| Vertex { p: [q.p[i][0], q.p[i][1], q.p[i][2], 0.0], uv: q.uv[i], n: [n[0], n[1], n[2], 0.5], t: [1.0, 0.5, 0.5, 1.0], c: q.c[i], right: 0.0, w: [1.0, 0.0, 0.0, 0.0], k: [0; 4] })).collect();
                    // SAFETY: в буфере места на `most` прямоугольников, а их не больше.
                    unsafe {
                        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                        self.ctx.Map(&p.vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
                        std::ptr::copy_nonoverlapping(v.as_ptr(), m.pData.cast(), v.len());
                        self.ctx.Unmap(&p.vb, 0);
                    }
                }
            }
            if let (Some(h), Some(Material::Lighting { p: new, .. })) = (&mut p.haze, &s.material) {
                *h = warp(new);
            }
            if p.game.is_none() && p.cloud.is_none() && !p.fixed && p.hang.is_none() {
                p.shift = Some(s.world.then(&inverse(&p.rest)));
            }
            let Some(g) = &mut p.game else { continue };
            if g.bones.is_empty() && p.hang.is_none() && p.cloud.is_none() && !p.fixed {
                (0..3).for_each(|i| p.center[i] += s.world.t[i] - g.world.t[i]);
                g.world = s.world;
                g.face = s.billboard;
            }
            match (&mut g.surface, &s.material) {
                (Surface::Effect(e), Some(Material::Effect(new))) => **e = new.clone(),
                (Surface::Lighting(_, p, _), Some(Material::Lighting { p: new, .. })) => **p = new.clone(),
                _ => {}
            }
        }
        Ok(())
    }

    /// Кадр: `w*h` точек RGBA, строки сверху вниз.
    pub fn frame(&mut self, model: &Model, cam: &Camera, light: &Light, w: u32, h: u32, back: [f32; 4]) -> Result<Vec<u8>> {
        self.world(&[Item { model, at: Transform::default(), fade: 1.0, signs: true }], &[], &[], &Strokes::default(), cam, light, w, h, back)
    }
    /// Кадр из многих моделей. То, что не попадает в кадр, не рисуется.
    #[allow(clippy::too_many_arguments)]
    pub fn world(&mut self, items: &[Item], flora: &[&Flora], lamps: &[Lamp], strokes: &Strokes, cam: &Camera, light: &Light, w: u32, h: u32, back: [f32; 4]) -> Result<Vec<u8>> {
        anyhow::ensure!(w > 0 && h > 0 && w <= 16384 && h <= 16384, tf!("размер кадра {w}×{h}"));
        self.target(w, h)?;
        let t = self.target.as_ref().unwrap();
        let c = &self.ctx;
        let aspect = w as f32 / h as f32;
        let vp = cam.matrix(aspect);
        let eye = cam.eye();
        let time = self.time;
        let b12 = self.constants(6, &lighting::frame_buffer(&cam.centered(), aspect))?;
        let seen: Vec<&Item> = items.iter().filter(|i| {
            let (p, r) = (i.at.point(i.model.ball.0), i.model.ball.1 * i.at.s);
            // Одна модель на весь кадр всегда видна: её камера поставлена по ней.
            items.len() == 1 || inside(&vp, p, r)
        }).collect();
        // Лампы, которые достают до модели, — ближайшие по силе; их места шейдеру нужны от камеры.
        let lit: Vec<Vec<Lamp>> = seen.iter().map(|i| {
            let (p, r) = (i.at.point(i.model.ball.0), i.model.ball.1 * i.at.s);
            let mut v: Vec<(f32, &Lamp)> = lamps.iter().map(|l| (((0..3).map(|i| (l.pos[i] - p[i]).powi(2)).sum::<f32>().sqrt() - r).max(0.0) / l.radius.max(1.0), l)).filter(|x| x.0 < 1.0).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.iter().take(LAMPS).map(|x| Lamp { pos: std::array::from_fn(|i| x.1.pos[i] - eye[i]), ..*x.1 }).collect()
        }).collect();
        // SAFETY: буферы и состояния созданы этим же устройством; чтение идёт строками внутри отображённой памяти.
        unsafe {
            c.ClearRenderTargetView(&t.rtv, &back);
            c.ClearDepthStencilView(&t.dsv, D3D11_CLEAR_DEPTH.0 as u32, 1.0, 0);
            c.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), &t.dsv);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: (w * t.scale) as f32, Height: (h * t.scale) as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetConstantBuffers(12, Some(&[Some(b12.clone())]));
            c.PSSetConstantBuffers(12, Some(&[Some(b12)]));
            // Свести то, что уже нарисовано, в одну картинку.
            let gather = || {
                let none: [Option<View>; 16] = Default::default();
                c.PSSetShaderResources(0, Some(&none));
                if t.samples > 1 {
                    c.ResolveSubresource(&t.whole.0, 0, &t.color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
                } else {
                    c.CopySubresourceRegion(&t.whole.0, 0, 0, 0, 0, &t.color, 0, None);
                }
            };
            // Полупрозрачное — после непрозрачного, от дальнего к ближнему.
            let far = |i: usize, p: &Part| { let q = seen[i].at.point(p.center); (0..3).map(|i| (q[i] - eye[i]).powi(2)).sum::<f32>() };
            let all = || seen.iter().enumerate().flat_map(|(i, x)| x.model.parts.iter().filter(|p| !p.hidden && (x.signs || !p.sign)).map(move |p| (i, p)));
            let clears = |i: usize, p: &Part| p.blend.is_some() || seen[i].fade < 1.0;
            let mut clear: Vec<(usize, &Part)> = all().filter(|(i, p)| clears(*i, p)).collect();
            clear.sort_by(|a, b| far(b.0, b.1).total_cmp(&far(a.0, a.1)));
            let mut copies = 0;
            let solid: Vec<(usize, &Part)> = all().filter(|(i, p)| !clears(*i, p) && !p.wire).collect();
            let after = solid.len();
            for (step, p) in solid.into_iter().chain(clear).chain(all().filter(|(i, p)| p.wire && !clears(*i, p))).map(Some).chain([None]).enumerate() {
                // Между непрозрачным и прозрачным: лучи прожекторов, трава, небо, туман.
                if step == after {
                    self.air(&seen, flora, cam, light, &vp, aspect, time)?;
                }
                let Some((i, p)) = p else { break };
                let item = seen[i];
                let see = p.haze.is_some() || p.game.as_ref().is_some_and(|g| g.group == WATER && g.ps & water::REFRACTION != 0);
                // Копия кадра дорогая: в большой сцене все волны и марево видят один и тот же её снимок.
                if see && (copies == 0 || items.len() == 1) {
                    gather();
                    copies += 1;
                }
                let [strength, u, v] = p.haze.unwrap_or_default();
                let vp = onto(&vp, &p.shift.map_or(item.at, |t| item.at.then(&t)));
                // Нормали запасного шейдера остаются в пространстве модели: поворачиваем к ним свет.
                let l: [f32; 3] = std::array::from_fn(|k| (0..3).map(|j| item.at.r[j][k] * light.dir[j]).sum());
                let f = Frame { vp, light: if p.wire { [0.0; 4] } else { [l[0], l[1], l[2], strength] }, par: [p.cut, p.normal.is_some() as u8 as f32, u, v] };
                c.UpdateSubresource(&self.frame, 0, None, (&f as *const Frame).cast(), 0, 0);
                let (blend, fade) = if item.fade < 1.0 && p.blend.is_none() { (Some(BY_FACTOR), item.fade) } else { (p.blend, p.fade) };
                c.RSSetState(&self.raster[if p.wire || self.wire { 2 } else { (p.two_sided || self.backs) as usize }]);
                c.OMSetBlendState(&self.blend(blend)?, Some(&[fade; 4]), u32::MAX);
                c.OMSetDepthStencilState(&self.depths[if p.wire { 2 } else { p.depth }], 0);
                if let Some(g) = &p.game {
                    self.draw_game(g, p, &item.at, cam, light, &lit[i], item.model.time, aspect)?;
                    if see {
                        c.PSSetShaderResources(1, Some(&[Some(t.scene.clone())]));
                        c.PSSetSamplers(1, Some(&[Some(self.samplers[0].clone())]));
                    }
                } else {
                    c.IASetInputLayout(&self.layout);
                    c.VSSetShader(&self.vs, None);
                    c.PSSetShader(if p.haze.is_some() { &self.haze } else { &self.ps }, None);
                    c.VSSetConstantBuffers(0, Some(&[Some(self.frame.clone())]));
                    c.PSSetConstantBuffers(0, Some(&[Some(self.frame.clone())]));
                    c.PSSetSamplers(0, Some(&[Some(self.samplers[p.clamp].clone()), Some(self.samplers[0].clone())]));
                    // У марева карта нормалей иногда стоит на месте цвета.
                    let warped = p.normal.clone().unwrap_or_else(|| p.base.clone());
                    c.PSSetShaderResources(0, Some(&[Some(p.base.clone()), Some(warped), see.then(|| t.scene.clone())]));
                }
                c.IASetVertexBuffers(0, 1, Some(&Some(p.vb.clone())), Some(&p.stride), Some(&0));
                c.IASetIndexBuffer(&p.ib, DXGI_FORMAT_R16_UINT, 0);
                c.DrawIndexed(p.count, 0, 0);
            }
            if let Some(f) = &self.film {
                gather();
                c.UpdateSubresource(&self.own.buf, 0, None, (&AirBuf { a: [f.look[0], f.look[1], f.look[2], 0.0], b: f.tint, ..Default::default() } as *const AirBuf).cast(), 0, 0);
                c.IASetInputLayout(None);
                c.VSSetShader(&self.own.cover, None);
                c.PSSetShader(&self.own.film, None);
                c.PSSetConstantBuffers(0, Some(&[Some(self.own.buf.clone())]));
                c.PSSetShaderResources(0, Some(&[Some(t.scene.clone())]));
                c.RSSetState(&self.raster[1]);
                c.OMSetBlendState(&self.blend(None)?, None, u32::MAX);
                c.OMSetDepthStencilState(&self.depths[2], 0);
                c.Draw(3, 0);
            }
            self.draw_sheet(&vp)?;
            self.strokes(strokes, &vp)?;
            gather();
            if t.scale > 1 {
                c.GenerateMips(&t.whole.1);
            }
            c.CopySubresourceRegion(&t.stage, 0, 0, 0, 0, &t.whole.0, t.scale - 1, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&t.stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let line = w as usize * 4;
            let mut px = Vec::with_capacity(line * h as usize);
            for y in 0..h as usize {
                px.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), line));
            }
            c.Unmap(&t.stage, 0);
            Ok(px)
        }
    }
}

/// Состав вершины; лишнее для конкретного шейдера Direct3D пропускает.
fn elements() -> [D3D11_INPUT_ELEMENT_DESC; 8] {
    let (f1, f2, f4) = (DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT);
    [(s!("POSITION"), 0, f4, 0), (s!("TEXCOORD"), 0, f2, 16), (s!("NORMAL"), 0, f4, 24), (s!("BINORMAL"), 0, f4, 40), (s!("COLOR"), 0, f4, 56), (s!("TEXCOORD"), 2, f1, 72), (s!("BLENDWEIGHT"), 0, f4, 76), (s!("BLENDINDICES"), 0, DXGI_FORMAT_R8G8B8A8_UNORM, 92)]
        .map(|(n, i, f, o)| D3D11_INPUT_ELEMENT_DESC { SemanticName: n, SemanticIndex: i, Format: f, AlignedByteOffset: o, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() })
}

fn soil_elements() -> [D3D11_INPUT_ELEMENT_DESC; 7] {
    let (f2, f4) = (DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT);
    [(s!("POSITION"), 0, f4, 0), (s!("TEXCOORD"), 0, f2, 16), (s!("NORMAL"), 0, f4, 24), (s!("BINORMAL"), 0, f4, 40), (s!("COLOR"), 0, f4, 56), (s!("TEXCOORD"), 2, f4, 72), (s!("TEXCOORD"), 3, f4, 88)]
        .map(|(n, i, f, o)| D3D11_INPUT_ELEMENT_DESC { SemanticName: n, SemanticIndex: i, Format: f, AlignedByteOffset: o, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() })
}

/// Разбить форму на части, каждой из которых хватает `limit` костей: (вершины треугольников, кости).
fn split(tris: &[[u16; 3]], skin: &[([f32; 4], [u8; 4])], bones: usize, limit: usize) -> Vec<(Vec<u16>, Vec<u8>)> {
    let mut out: Vec<(Vec<u16>, Vec<u8>)> = vec![];
    for t in tris {
        let mut need: Vec<u8> = t.iter().filter_map(|i| skin.get(*i as usize)).flat_map(|(w, k)| (0..4).filter(|j| w[*j] > 0.0).map(|j| k[j])).filter(|b| (*b as usize) < bones).collect();
        need.sort();
        need.dedup();
        let fits = |used: &Vec<u8>| used.len() + need.iter().filter(|b| !used.contains(b)).count() <= limit;
        let at = out.iter().position(|(_, u)| fits(u)).unwrap_or_else(|| {
            out.push((vec![], vec![]));
            out.len() - 1
        });
        let (i, used) = &mut out[at];
        i.extend(t);
        need.iter().for_each(|b| if !used.contains(b) { used.push(*b) });
    }
    // Совсем без весов: нужна хотя бы одна кость.
    out.iter_mut().filter(|x| x.1.is_empty()).for_each(|x| x.1.push(0));
    out
}

fn texture(dev: &ID3D11Device, t: &Texture) -> Result<ID3D11ShaderResourceView> {
    let f = match t.format {
        Format::Bc1 => DXGI_FORMAT_BC1_UNORM,
        Format::Bc2 => DXGI_FORMAT_BC2_UNORM,
        Format::Bc3 => DXGI_FORMAT_BC3_UNORM,
        Format::Bc4 => DXGI_FORMAT_BC4_UNORM,
        Format::Bc4s => DXGI_FORMAT_BC4_SNORM,
        Format::Bc5 => DXGI_FORMAT_BC5_UNORM,
        Format::Bc5s => DXGI_FORMAT_BC5_SNORM,
        Format::Bc6u => DXGI_FORMAT_BC6H_UF16,
        Format::Bc6s => DXGI_FORMAT_BC6H_SF16,
        Format::Bc7 => DXGI_FORMAT_BC7_UNORM,
        Format::Rgba8 => DXGI_FORMAT_R8G8B8A8_UNORM,
    };
    let data: Vec<_> = t.levels().iter().map(|l| D3D11_SUBRESOURCE_DATA { pSysMem: l.3.as_ptr().cast(), SysMemPitch: l.2 as u32, SysMemSlicePitch: 0 }).collect();
    let cube = t.faces == 6;
    let desc = D3D11_TEXTURE2D_DESC { Width: t.width as u32, Height: t.height as u32, MipLevels: t.mips as u32, ArraySize: t.faces as u32, Format: f, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: if cube { D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32 } else { 0 } };
    // SAFETY: `data` содержит по записи на каждый уровень каждой грани, а `levels` сверяет их длину.
    unsafe {
        let x: ID3D11Texture2D = make(|o| dev.CreateTexture2D(&desc, Some(data.as_ptr()), o))?;
        make(|o| dev.CreateShaderResourceView(&x, None, o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_balls_are_drawn() {
        for fov in [1.0, 0.0] {
            let c = Camera { fov, yaw: 0.0, pitch: 0.0, ..Camera::world([0.0; 3], 1000.0) };
            let vp = c.matrix(1.0);
            assert!(inside(&vp, [0.0; 3], 1.0) && inside(&vp, [700.0, 0.0, 0.0], 300.0));
            assert!(!inside(&vp, [2000.0, 0.0, 0.0], 100.0) && !inside(&vp, [0.0, 0.0, -2000.0], 100.0));
        }
        let vp = Camera { yaw: 0.0, pitch: 0.0, ..Camera::world([0.0; 3], 1000.0) }.matrix(1.0);
        assert!(!inside(&vp, [0.0, -2000.0, 0.0], 100.0), "за спиной");
    }
    #[test]
    fn shapes_are_split_by_bones_without_losing_triangles() {
        // Сто треугольников, у каждого своя кость и одна общая.
        let skin: Vec<_> = (0..300).map(|i| ([0.5, 0.5, 0.0, 0.0], [(i / 3) as u8, 200, 77, 0])).collect();
        let tris: Vec<[u16; 3]> = (0..100).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
        let g = split(&tris, &skin, 201, 80);
        assert_eq!((g.len(), g.iter().map(|x| x.0.len()).sum::<usize>()), (2, 300));
        for (index, used) in &g {
            assert!(used.len() <= 80 && used.contains(&200));
            assert!(index.iter().all(|i| used.contains(&skin[*i as usize].1[0])));
        }
        // Кость за пределами списка пропускается, форма без весов остаётся целой.
        assert_eq!(split(&tris[..1], &skin, 5, 80), [(vec![0, 1, 2], vec![0])]);
        assert_eq!(split(&tris[..1], &[], 5, 80), [(vec![0, 1, 2], vec![0])]);
    }
}
