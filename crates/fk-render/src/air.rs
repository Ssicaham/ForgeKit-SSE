//! Небо, туман, прожекторы, трава и дальние деревья: то, для чего у окна свои шейдеры, а не шейдеры игры.
//!
//! Устройство неба взято из моделей игры: в куполе красный цвет вершины — доля горизонта, зелёный — нижнего цвета,
//! синий — верхнего; слой облаков погоды с номером N — это N-я форма `clouds.nif`. Туман шейдер поверхностей игры
//! сам не рисует, поэтому он накладывается отдельным проходом по глубине.
use crate::lighting::Fog;

type Rgb = [f32; 3];

/// Цвета неба на этот час.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tones {
    pub upper: Rgb,
    pub lower: Rgb,
    pub horizon: Rgb,
    pub sun: Rgb,
    pub stars: Rgb,
    pub to_sun: Rgb,
    pub day: bool,
    /// Слои облаков: номер, цвет, непрозрачность и сдвиг текстуры.
    pub clouds: Vec<(usize, Rgb, f32, [f32; 2])>,
}
/// Цветокоррекция: насыщенность, яркость, контраст; доля и цвет тонировки. Середина контраста — серый 0,5
/// (предположение: в игре на её месте средняя яркость кадра).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Film {
    pub look: [f32; 3],
    pub tint: [f32; 4],
}
/// Прожектор: светит вдоль своей оси X.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    pub pos: Rgb,
    pub dir: Rgb,
    pub radius: f32,
    /// Полный угол в градусах.
    pub fov: f32,
    pub color: Rgb,
}
impl Beam {
    /// Яркость в точке: по расстоянию — как у обычных ламп игры, по углу — с мягким краем.
    pub fn at(&self, p: Rgb) -> f32 {
        let v: Rgb = std::array::from_fn(|i| p[i] - self.pos[i]);
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-4);
        let far = (1.0 - (l / self.radius.max(1.0)).powi(2)).max(0.0);
        let (outer, inner) = self.cone();
        let c = (0..3).map(|i| v[i] / l * self.dir[i]).sum::<f32>();
        far * ((c - outer) / (inner - outer)).clamp(0.0, 1.0)
    }
    /// Косинусы края и начала спада.
    pub fn cone(&self) -> (f32, f32) {
        let half = (self.fov.clamp(1.0, 179.0) / 2.0).to_radians();
        (half.cos(), (half * 0.8).cos())
    }
}
/// Во что превратился бы цвет точки в тумане.
pub fn fogged(c: Rgb, f: &Fog, far: f32) -> Rgb {
    let k = f.at(far);
    std::array::from_fn(|i| { let t = f.near[i] + (f.far[i] - f.near[i]) * k; c[i] + (t - c[i]) * k })
}

#[cfg(windows)]
pub(crate) const HLSL: &str = "
cbuffer Air : register(b0) { row_major float4x4 vp; float4 a; float4 b; float4 c; float4 d; float4 e; };
Texture2D tex : register(t0); SamplerState smp : register(s0);
struct A { float3 p : POSITION; float2 uv : TEXCOORD; float4 c : COLOR; };
struct S { float4 p : SV_Position; float2 uv : U; float4 c : C; };
S dome(A i) { S o; float4 p = mul(vp, float4(i.p, 1)); o.p = float4(p.xy, p.w * 0.999999, p.w); o.uv = i.uv + d.xy; o.c = i.c; return o; }
float4 heaven(S i) : SV_Target { return float4(a.rgb * i.c.r + b.rgb * i.c.g + c.rgb * i.c.b, i.c.a); }
float4 cloud(S i) : SV_Target { float4 t = tex.Sample(smp, i.uv); return float4(t.rgb * a.rgb, t.a * i.c.a * a.a); }
float4 star(S i) : SV_Target { float4 t = tex.Sample(smp, i.uv); return float4(t.rgb * a.rgb * t.a, 1); }

struct F { float4 p : SV_Position; float2 n : N; };
F cover(uint i : SV_VertexID) { F o; float2 q = float2(i == 1 ? 3 : -1, i == 2 ? 3 : -1); o.p = float4(q, 0, 1); o.n = q; return o; }
float4 mist(float z, float2 n) {
  if (z >= 1) return 0;
  float w = e.y / (z - e.x);
  float far = e.z > 0 ? w * sqrt(1 + n.x * n.x * d.x * d.x + n.y * n.y * d.y * d.y) : (z - e.x) / e.y;
  float k = min(pow(saturate(far * c.y - c.x), c.z), c.w);
  return float4(lerp(a.rgb, b.rgb, k) * k, k);
}
Texture2DMS<float> many : register(t1); Texture2D<float> one : register(t2);
float4 fogm(F i) : SV_Target { float4 s = 0; int n = int(d.z); for (int k = 0; k < n; k++) s += mist(many.Load(int2(i.p.xy), k), i.n); return s / d.z; }
float4 fog1(F i) : SV_Target { return mist(one.Load(int3(i.p.xy, 0)), i.n); }

float4 film(F i) : SV_Target {
  float3 t = tex.Load(int3(i.p.xy, 0)).rgb; float l = dot(t, float3(0.2125, 0.7154, 0.0721));
  t = lerp(l, t, a.x);
  t = lerp(t, l * b.yzw, b.x);
  return float4(saturate(lerp(0.5, t * a.y, a.z)), 1);
}

struct M { float4 p : POSITION; float2 uv : TEXCOORD; float4 n : NORMAL; };
struct B { float4 p : SV_Position; float2 uv : U; float3 w : W; float3 n : N; };
B lit(M i) { B o; o.p = mul(vp, float4(i.p.xyz, 1)); o.uv = i.uv; o.w = i.p.xyz; o.n = i.n.xyz * 2 - 1; return o; }
float4 beam(B i) : SV_Target {
  float4 t = tex.Sample(smp, i.uv);
  clip(t.a - c.w);
  float3 v = i.w - a.xyz; float l = max(length(v), 1e-4); v /= l;
  float k = saturate(1 - l * l * b.w) * saturate((dot(v, b.xyz) - d.x) * d.y) * saturate(dot(normalize(i.n), -v));
  return float4(t.rgb * c.rgb * k, 0);
}

struct G { float3 p : POSITION; float2 uv : TEXCOORD; float4 c : COLOR; };
struct H { float4 p : SV_Position; float2 uv : U; float4 c : C; };
H grow(G i) { H o; float3 p = i.p; p.xy += d.xy * i.c.a * sin(d.z + (p.x + p.y) * 0.01); o.p = mul(vp, float4(p, 1)); o.uv = i.uv; o.c = i.c; return o; }
float4 leaf(H i) : SV_Target { float4 t = tex.Sample(smp, i.uv); clip(t.a - c.w); return float4(t.rgb * i.c.rgb * (a.rgb + b.rgb), 1); }
";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_beam_lights_only_its_cone() {
        let b = Beam { pos: [0.0, 0.0, 100.0], dir: [0.0, 0.0, -1.0], radius: 200.0, fov: 90.0, color: [1.0; 3] };
        assert!((b.at([0.0, 0.0, 0.0]) - 0.75).abs() < 1e-5);
        assert!(b.at([50.0, 0.0, 0.0]) > 0.5 && b.at([95.0, 0.0, 0.0]) < 0.2 && b.at([120.0, 0.0, 0.0]) == 0.0);
        assert_eq!((b.at([0.0, 0.0, 200.0]), b.at([0.0, 0.0, -150.0])), (0.0, 0.0), "сзади и дальше радиуса");
    }
    #[test]
    fn fog_hides_what_is_far() {
        let f = Fog { near: [0.2; 3], far: [1.0, 0.5, 0.5], range: [0.0, 100.0, 1.0, 1.0] };
        assert_eq!((fogged([0.0; 3], &f, 0.0), fogged([0.0; 3], &f, 100.0)), ([0.0; 3], [1.0, 0.5, 0.5]));
    }
}
