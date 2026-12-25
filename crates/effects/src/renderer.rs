//! D3D11: zeichnet das verformte Fensterbild in eine beliebige Zielfläche. Die Farbe bestimmt der Shader des Effekts.
use crate::{effect::Look, mesh::{POINTS, Vertex, indices}, system::some};
use windows::Win32::Foundation::{E_INVALIDARG, HMODULE, POINT};
use windows::Win32::Graphics::{Direct3D::Fxc::*, Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::*};
use windows::core::{Error, Interface, PCSTR, Result, s};

/// Steht vor jedem Shader
pub const COMMON: &str = "
cbuffer C : register(b0) {
  float2 origin; float2 target;
  float2 image; float radius; float opacity;
  float shadow; float scale; float progress; float time;
};
Texture2D tex : register(t0);
SamplerState take : register(s0);
struct E { float2 pos : POS; float2 at : AT; float glow : GLOW; };
struct P { float4 pos : SV_Position; float2 at : AT; float glow : GLOW; };
float rounded(float2 p, float2 half_, float r) {
  float2 q = abs(p) - half_ + r;
  return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}
// Fensterbild mit runden Ecken, Kante auch bei Verzerrung weich
float4 body(P p) {
  float d = rounded(p.at - image * 0.5, image * 0.5, radius);
  float2 gx = ddx(p.at), gy = ddy(p.at);
  float pixel = max(sqrt(max(dot(gx, gx), dot(gy, gy))), 1e-3);
  float mask = saturate(0.5 - d / pixel);
  float3 c = tex.Sample(take, p.at / image).rgb;
  return float4(saturate(c * (1 + p.glow) + max(p.glow, 0) * 0.25) * mask, mask);
}
float shade(P p) {
  float d = rounded(p.at - image * 0.5 - float2(0, 10 * scale), image * 0.5, max(radius, 6 * scale) + 6 * scale);
  float s = saturate(1 - (d + 8 * scale) / (56 * scale));
  return shadow * s * s * s;
}
";
const VERTEX: &str = "
P vs(E e) {
  P p;
  float2 n = (e.pos - origin) / target * 2 - 1;
  p.pos = float4(n.x, -n.y, 0, 1); p.at = e.at; p.glow = e.glow;
  return p;
}";
const PIXEL: &str = "
float4 ps(P p) : SV_Target { return paint(p) * opacity; }";

#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    origin: [f32; 2],
    target: [f32; 2],
    image: [f32; 2],
    radius: f32,
    opacity: f32,
    shadow: f32,
    scale: f32,
    progress: f32,
    time: f32,
}

/// Fensterbild auf der Grafikkarte
pub struct Image {
    view: ID3D11ShaderResourceView,
    pub w: u32,
    pub h: u32,
}
impl Image {
    pub fn size(&self) -> (f64, f64) {
        (self.w as f64, self.h as f64)
    }
}

/// Zielfläche und welcher Bildschirmpixel links oben liegt
pub struct Target<'a> {
    pub view: &'a ID3D11RenderTargetView,
    pub origin: (i32, i32),
    pub size: (u32, u32),
}

/// Ein Netz mit seinem Aussehen
pub struct Layout<'a> {
    pub shader: &'static str,
    pub mesh: &'a [Vertex],
    pub size: (f64, f64),
    pub look: Look,
    /// in Pixeln
    pub radius: f64,
    pub scale: f64,
    pub time: f64,
}

pub struct Renderer {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    vertex: ID3D11VertexShader,
    /// Übersetzte Shader, je Effekt einer
    pixel: Vec<(&'static str, ID3D11PixelShader)>,
    form: ID3D11InputLayout,
    points: ID3D11Buffer,
    index: ID3D11Buffer,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    count: u32,
}

/// Grafikkarte, an der der Bildschirm mit diesem Punkt hängt (wichtig bei zwei Karten)
pub fn adapter_at(factory: &IDXGIFactory2, p: POINT) -> Result<IDXGIAdapter1> {
    unsafe {
        for a in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for o in (0..).map_while(|j| a.EnumOutputs(j).ok()) {
                let r = o.GetDesc()?.DesktopCoordinates;
                if p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom {
                    return Ok(a);
                }
            }
        }
        factory.EnumAdapters1(0)
    }
}

pub fn device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut d, mut c) = (None, None);
    unsafe {
        // Ohne echte Grafikkarte ruckelt es nur
        if adapter.GetDesc1()?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            return Err(DXGI_ERROR_UNSUPPORTED.into());
        }
        D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))?;
    }
    Ok((some(d)?, some(c)?))
}

fn compile(parts: &[&str], entry: PCSTR, model: PCSTR) -> Result<ID3DBlob> {
    let source = parts.concat();
    let (mut code, mut fault) = (None, None);
    unsafe {
        let r = D3DCompile(source.as_ptr() as _, source.len(), None, None, None, entry, model, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut fault));
        if let (Err(e), Some(f)) = (&r, &fault) {
            return Err(Error::new(e.code(), String::from_utf8_lossy(bytes(f))));
        }
        r?;
    }
    some(code)
}
fn bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

impl Renderer {
    pub fn new(adapter: &IDXGIAdapter1) -> Result<Self> {
        let (device, context) = device(adapter)?;
        unsafe {
            let code = compile(&[COMMON, VERTEX], s!("vs"), s!("vs_5_0"))?;
            let (mut vertex, mut form) = (None, None);
            device.CreateVertexShader(bytes(&code), None, Some(&mut vertex))?;
            let field = |name, format, offset| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, Format: format, AlignedByteOffset: offset, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() };
            let fields = [field(s!("POS"), DXGI_FORMAT_R32G32_FLOAT, 0), field(s!("AT"), DXGI_FORMAT_R32G32_FLOAT, 8), field(s!("GLOW"), DXGI_FORMAT_R32_FLOAT, 16)];
            device.CreateInputLayout(&fields, bytes(&code), Some(&mut form))?;
            let buffer = |size: usize, kind: D3D11_BIND_FLAG, fixed: Option<&[u16]>| -> Result<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC {
                    ByteWidth: size as u32,
                    Usage: if fixed.is_some() { D3D11_USAGE_IMMUTABLE } else { D3D11_USAGE_DYNAMIC },
                    BindFlags: kind.0 as u32,
                    CPUAccessFlags: if fixed.is_some() { 0 } else { D3D11_CPU_ACCESS_WRITE.0 as u32 },
                    ..Default::default()
                };
                let data = fixed.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr() as _, ..Default::default() });
                let mut b = None;
                device.CreateBuffer(&d, data.as_ref().map(|s| s as *const _), Some(&mut b))?;
                some(b)
            };
            let i = indices();
            let points = buffer(POINTS * size_of::<Vertex>(), D3D11_BIND_VERTEX_BUFFER, None)?;
            let index = buffer(i.len() * 2, D3D11_BIND_INDEX_BUFFER, Some(&i))?;
            let constants = buffer(size_of::<Constants>(), D3D11_BIND_CONSTANT_BUFFER, None)?;
            let mut sampler = None;
            let d = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_ANISOTROPIC,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxAnisotropy: 8,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&d, Some(&mut sampler))?;
            // vormultipliziertes Alpha
            let one = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&D3D11_BLEND_DESC { RenderTarget: [one; 8], ..Default::default() }, Some(&mut blend))?;
            let mut raster = None;
            device.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut raster))?;
            Ok(Renderer { vertex: some(vertex)?, pixel: Vec::new(), form: some(form)?, points, index, constants, sampler: some(sampler)?, blend: some(blend)?, raster: some(raster)?, count: i.len() as u32, device, context })
        }
    }

    /// Shader eines Effekts übersetzen, falls noch nicht geschehen
    pub fn prepare(&mut self, shader: &'static str) -> Result<ID3D11PixelShader> {
        if let Some((_, p)) = self.pixel.iter().find(|(s, _)| *s == shader) {
            return Ok(p.clone());
        }
        let code = compile(&[COMMON, shader, PIXEL], s!("ps"), s!("ps_5_0"))?;
        let mut p = None;
        unsafe { self.device.CreatePixelShader(bytes(&code), None, Some(&mut p))? };
        let p = some(p)?;
        self.pixel.push((shader, p.clone()));
        Ok(p)
    }

    /// BGRA-Pixel hochladen, mit Verkleinerungsstufen für den Flaschengeist. `pixels` muss `w * h * 4` Bytes haben.
    pub fn image(&self, pixels: *const u8, w: u32, h: u32) -> Result<Image> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 0,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                ..Default::default()
            };
            let (mut t, mut view) = (None, None);
            self.device.CreateTexture2D(&d, None, Some(&mut t))?;
            let t = some(t)?;
            self.context.UpdateSubresource(&t, 0, None, pixels as _, w * 4, 0);
            self.device.CreateShaderResourceView(&t, None, Some(&mut view))?;
            let view = some(view)?;
            self.context.GenerateMips(&view);
            Ok(Image { view, w, h })
        }
    }

    fn write<T: Copy>(&self, b: &ID3D11Buffer, data: &[T]) -> Result<()> {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(b, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), m.pData as *mut T, data.len());
            self.context.Unmap(b, 0);
        }
        Ok(())
    }

    pub fn clear(&self, t: &Target) {
        unsafe { self.context.ClearRenderTargetView(t.view, &[0.0; 4]) };
    }

    pub fn draw(&mut self, to: &Target, image: Option<&Image>, l: &Layout) -> Result<()> {
        if l.mesh.len() != POINTS {
            return Err(E_INVALIDARG.into());
        }
        let shader = self.prepare(l.shader)?;
        self.write(&self.points, l.mesh)?;
        let k = Constants {
            origin: [to.origin.0 as f32, to.origin.1 as f32],
            target: [to.size.0 as f32, to.size.1 as f32],
            image: [l.size.0 as f32, l.size.1 as f32],
            radius: l.radius as f32,
            opacity: l.look.opacity as f32,
            shadow: l.look.shadow as f32,
            scale: l.scale as f32,
            progress: l.look.progress as f32,
            time: l.time as f32,
        };
        self.write(&self.constants, &[k])?;
        let c = &self.context;
        unsafe {
            c.OMSetRenderTargets(Some(&[Some(to.view.clone())]), None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.RSSetState(&self.raster);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: to.size.0 as f32, Height: to.size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetInputLayout(&self.form);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetVertexBuffers(0, 1, Some(&Some(self.points.clone())), Some(&(size_of::<Vertex>() as u32)), Some(&0));
            c.IASetIndexBuffer(&self.index, DXGI_FORMAT_R16_UINT, 0);
            c.VSSetShader(&self.vertex, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShader(&shader, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShaderResources(0, Some(&[image.map(|i| i.view.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.DrawIndexed(self.count, 0, 0);
        }
        Ok(())
    }

    /// Alles Gezeichnete aus dem Grafikspeicher werfen, was niemand mehr hält
    pub fn trim(&self) -> Result<()> {
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            self.device.cast::<IDXGIDevice3>()?.Trim();
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{burn::Burn, effect::*, geometry::*, mesh, snap, wobble::Wobble};
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

    fn renderer() -> Renderer {
        unsafe {
            let f: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
            Renderer::new(&adapter_at(&f, POINT { x: 10, y: 10 }).unwrap()).unwrap()
        }
    }
    fn surface(r: &Renderer, w: u32, h: u32) -> (ID3D11Texture2D, ID3D11RenderTargetView) {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
            let (mut t, mut v) = (None, None);
            r.device.CreateTexture2D(&d, None, Some(&mut t)).unwrap();
            let t = t.unwrap();
            r.device.CreateRenderTargetView(&t, None, Some(&mut v)).unwrap();
            (t, v.unwrap())
        }
    }
    fn read(r: &Renderer, t: &ID3D11Texture2D, w: u32, h: u32) -> Vec<u8> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
            let mut s = None;
            r.device.CreateTexture2D(&d, None, Some(&mut s)).unwrap();
            let s = s.unwrap();
            r.context.CopyResource(&s, t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            r.context.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let out = (0..h).flat_map(|y| std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), (w * 4) as usize).to_vec()).collect();
            r.context.Unmap(&s, 0);
            out
        }
    }
    /// Effekt auf ein buntes Bild anwenden, Ergebnis als BGRA
    fn paint(r: &mut Renderer, e: &dyn Effect, pix: &[u8], size: (u32, u32), origin: (i32, i32), out: (u32, u32), scale: f64) -> Vec<u8> {
        let image = r.image(pix.as_ptr(), size.0, size.1).unwrap();
        let (t, view) = surface(r, out.0, out.1);
        let mut m = Vec::new();
        mesh::of(&mut m, image.size(), mesh::MARGIN * scale, e);
        let to = Target { view: &view, origin, size: out };
        r.clear(&to);
        let look = e.look();
        r.draw(&to, Some(&image), &Layout { shader: e.shader(), mesh: &m, size: image.size(), look: Look { shadow: look.shadow * 0.42, ..look }, radius: 8.0 * scale, scale, time: 0.0 }).unwrap();
        read(r, &t, out.0, out.1)
    }
    fn pattern(w: u32, h: u32) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w * 7 % 256) as u8, (i / w * 11 % 256) as u8, ((i % w + i / w) % 2 * 255) as u8, 0]).collect()
    }

    /// Ohne diese Eigenschaft springt das Bild beim Wechsel zwischen Fenster und Ebene. Auch mit 150 % und 200 %
    /// und auf einem Bildschirm links oberhalb vom Hauptschirm (negative Koordinaten).
    #[test]
    fn in_ruhe_kommt_jedes_pixel_unveraendert_heraus_und_der_schatten_laeuft_aus() {
        let mut r = renderer();
        let ((w, h), out) = ((401u32, 300u32), (900u32, 800u32));
        let pix = pattern(w, h);
        for scale in [1.0, 1.5, 2.0] {
            let rest = Rect { x: -1720.0, y: -100.0, w: w as f64, h: h as f64 };
            let res = paint(&mut r, &Wobble::grab(rest, v(-1700.0, -90.0)), &pix, (w, h), (-1920, -300), out, scale);
            for y in 17..h - 17 {
                for x in 0..w {
                    let (i, j) = (((y * w + x) * 4) as usize, (((y + 200) * out.0 + x + 200) * 4) as usize);
                    assert!((0..3).all(|k| pix[i + k].abs_diff(res[j + k]) <= 1), "{scale}: {x},{y}");
                    assert_eq!(res[j + 3], 255, "Loch bei {x},{y}");
                }
            }
            let y = 200 + h + (mesh::MARGIN * scale) as u32 - 1;
            assert!((0..out.0).all(|x| res[((y * out.0 + x) * 4) as usize + 3] <= 1), "Kante bei {scale}");
        }
    }

    #[test]
    fn verbrennen_beginnt_heil_und_hinterlaesst_nichts() {
        let mut r = renderer();
        let ((w, h), out) = ((401u32, 300u32), (600u32, 500u32));
        let pix = pattern(w, h);
        let rest = Rect { x: 100.0, y: 100.0, w: w as f64, h: h as f64 };
        let mut b = Burn::new(rest, (rest.w, rest.h));
        let at = |res: &[u8], x: u32, y: u32| -> [u8; 4] { res[((y * out.0 + x) * 4) as usize..][..4].try_into().unwrap() };
        let start = paint(&mut r, &b, &pix, (w, h), (0, 0), out, 1.0);
        // Oben ist beim Beginn noch alles unverändert
        for x in 20..w - 20 {
            let i = ((20 * w + x) * 4) as usize;
            assert!((0..3).all(|k| at(&start, x + 100, 120)[k].abs_diff(pix[i + k]) <= 1), "Spalte {x}");
        }
        b.step(0.45);
        let half = paint(&mut r, &b, &pix, (w, h), (0, 0), out, 1.0);
        assert_eq!(at(&half, 300, 130)[3], 255, "oben steht es noch");
        assert!((100..500).all(|x| at(&half, x, 390)[3] < 30), "unten ist es weg");
        assert!((100..500).any(|x| (150..350).any(|y| { let p = at(&half, x, y); p[2] > 230 && p[0] < 120 })), "keine Glut");
        while b.step(0.01) {}
        let end = paint(&mut r, &b, &pix, (w, h), (0, 0), out, 1.0);
        assert!(end.iter().all(|p| *p <= 1), "Rest bleibt stehen");
    }

    #[test]
    fn alle_shader_lassen_sich_uebersetzen_und_nur_einmal() {
        let mut r = renderer();
        for s in SHADERS.into_iter().chain([snap::SHADER]) {
            r.prepare(s).unwrap();
        }
        assert_eq!(r.pixel.len(), 3);
        assert!(r.prepare("float4 paint(P p) { return nix; }").is_err());
    }
}
