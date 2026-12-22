//! D3D11: zeichnet das verformte Fensterbild samt Schatten in eine beliebige Zielflaeche.
use crate::netz::{Ecke, PUNKTE, indizes};
use windows::Win32::Graphics::{Direct3D::Fxc::*, Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::*};
use windows::Win32::Foundation::{HMODULE, POINT};
use windows::core::{PCSTR, Result, s};

const SHADER: &str = r#"
cbuffer C : register(b0) {
  float2 ursprung; float2 ausgabe;
  float2 bild; float radius; float deckkraft;
  float schatten; float skala; float2 frei;
};
Texture2D tex : register(t0);
SamplerState lese : register(s0);
struct E { float2 ort : ORT; float2 lokal : LOKAL; float glanz : GLANZ; };
struct P { float4 pos : SV_Position; float2 lokal : LOKAL; float glanz : GLANZ; };
P vs(E e) {
  P p;
  float2 n = (e.ort - ursprung) / ausgabe * 2 - 1;
  p.pos = float4(n.x, -n.y, 0, 1); p.lokal = e.lokal; p.glanz = e.glanz;
  return p;
}
float rund(float2 p, float2 halb, float r) {
  float2 q = abs(p) - halb + r;
  return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}
float4 ps(P p) : SV_Target {
  float2 m = p.lokal - bild * 0.5;
  float d = rund(m, bild * 0.5, radius);
  // Pixelbreite im Fensterbild, auch bei Verzerrung weiche Kante
  float2 gx = ddx(p.lokal), gy = ddy(p.lokal);
  float breite = max(sqrt(max(dot(gx, gx), dot(gy, gy))), 1e-3);
  float maske = saturate(0.5 - d / breite);
  float3 farbe = tex.Sample(lese, p.lokal / bild).rgb;
  farbe = saturate(farbe * (1 + p.glanz) + max(p.glanz, 0) * 0.25);
  float ds = rund(m - float2(0, 10 * skala), bild * 0.5, 14 * skala);
  float s = saturate(1 - (ds + 8 * skala) / (56 * skala));
  float sch = schatten * s * s * s;
  float a = maske + sch * (1 - maske);
  return float4(farbe * maske, a) * deckkraft;
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct Festwerte {
    ursprung: [f32; 2],
    ausgabe: [f32; 2],
    bild: [f32; 2],
    radius: f32,
    deckkraft: f32,
    schatten: f32,
    skala: f32,
    frei: [f32; 2],
}

/// Fensterbild auf der Grafikkarte
pub struct Bild {
    srv: ID3D11ShaderResourceView,
    pub b: u32,
    pub h: u32,
}

pub struct Zeichner {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub adapter: IDXGIAdapter1,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    form: ID3D11InputLayout,
    ecken: ID3D11Buffer,
    index: ID3D11Buffer,
    werte: ID3D11Buffer,
    lese: ID3D11SamplerState,
    misch: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    anzahl: u32,
}

/// Grafikkarte, an der der Bildschirm mit diesem Punkt haengt (wichtig bei zwei GPUs)
pub fn adapter_bei(fabrik: &IDXGIFactory2, p: POINT) -> Result<IDXGIAdapter1> {
    unsafe {
        let mut i = 0;
        while let Ok(a) = fabrik.EnumAdapters1(i) {
            let mut j = 0;
            while let Ok(o) = a.EnumOutputs(j) {
                let r = o.GetDesc()?.DesktopCoordinates;
                if p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom {
                    return Ok(a);
                }
                j += 1;
            }
            i += 1;
        }
        fabrik.EnumAdapters1(0)
    }
}

pub fn geraet(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )?;
    }
    Ok((d.unwrap(), c.unwrap()))
}

fn uebersetzen(eingang: PCSTR, ziel: PCSTR) -> Result<ID3DBlob> {
    let (mut code, mut fehler) = (None, None);
    unsafe {
        let r = D3DCompile(SHADER.as_ptr() as _, SHADER.len(), None, None, None, eingang, ziel, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut fehler));
        if let (Err(e), Some(f)) = (&r, &fehler) {
            let t = std::slice::from_raw_parts(f.GetBufferPointer() as *const u8, f.GetBufferSize());
            return Err(windows::core::Error::new(e.code(), String::from_utf8_lossy(t)));
        }
        r?;
    }
    Ok(code.unwrap())
}
fn bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

impl Zeichner {
    pub fn neu(adapter: IDXGIAdapter1) -> Result<Self> {
        let (dev, ctx) = geraet(&adapter)?;
        unsafe {
            let (cv, cp) = (uebersetzen(s!("vs"), s!("vs_5_0"))?, uebersetzen(s!("ps"), s!("ps_5_0"))?);
            let (mut vs, mut ps, mut form) = (None, None, None);
            dev.CreateVertexShader(bytes(&cv), None, Some(&mut vs))?;
            dev.CreatePixelShader(bytes(&cp), None, Some(&mut ps))?;
            let feld = |n, f, o| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: n,
                Format: f,
                AlignedByteOffset: o,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            };
            dev.CreateInputLayout(
                &[
                    feld(s!("ORT"), DXGI_FORMAT_R32G32_FLOAT, 0),
                    feld(s!("LOKAL"), DXGI_FORMAT_R32G32_FLOAT, 8),
                    feld(s!("GLANZ"), DXGI_FORMAT_R32_FLOAT, 16),
                ],
                bytes(&cv),
                Some(&mut form),
            )?;
            let puffer = |groesse: usize, art: D3D11_BIND_FLAG, fest: Option<*const u16>| -> Result<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC {
                    ByteWidth: groesse as u32,
                    Usage: if fest.is_some() { D3D11_USAGE_IMMUTABLE } else { D3D11_USAGE_DYNAMIC },
                    BindFlags: art.0 as u32,
                    CPUAccessFlags: if fest.is_some() { 0 } else { D3D11_CPU_ACCESS_WRITE.0 as u32 },
                    ..Default::default()
                };
                let s = fest.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p as _, ..Default::default() });
                let mut b = None;
                dev.CreateBuffer(&d, s.as_ref().map(|s| s as *const _), Some(&mut b))?;
                Ok(b.unwrap())
            };
            let i = indizes();
            let ecken = puffer(PUNKTE * size_of::<Ecke>(), D3D11_BIND_VERTEX_BUFFER, None)?;
            let index = puffer(i.len() * 2, D3D11_BIND_INDEX_BUFFER, Some(i.as_ptr()))?;
            let werte = puffer(size_of::<Festwerte>(), D3D11_BIND_CONSTANT_BUFFER, None)?;
            let mut lese = None;
            dev.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_ANISOTROPIC,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxAnisotropy: 8,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut lese),
            )?;
            // vormultipliziertes Alpha
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut misch = None;
            dev.CreateBlendState(&bd, Some(&mut misch))?;
            let mut raster = None;
            dev.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() },
                Some(&mut raster),
            )?;
            Ok(Zeichner {
                adapter,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                form: form.unwrap(),
                ecken,
                index,
                werte,
                lese: lese.unwrap(),
                misch: misch.unwrap(),
                raster: raster.unwrap(),
                anzahl: i.len() as u32,
                dev,
                ctx,
            })
        }
    }

    /// BGRA-Pixel hochladen, mit Verkleinerungsstufen fuer den Flaschengeist
    pub fn bild(&self, pixel: *const u8, b: u32, h: u32) -> Result<Bild> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC {
                Width: b,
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
            let (mut t, mut srv) = (None, None);
            self.dev.CreateTexture2D(&d, None, Some(&mut t))?;
            let t = t.unwrap();
            self.ctx.UpdateSubresource(&t, 0, None, pixel as _, b * 4, 0);
            self.dev.CreateShaderResourceView(&t, None, Some(&mut srv))?;
            let srv = srv.unwrap();
            self.ctx.GenerateMips(&srv);
            Ok(Bild { srv, b, h })
        }
    }

    fn schreiben<T>(&self, p: &ID3D11Buffer, daten: &[T]) -> Result<()> {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(p, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(daten.as_ptr(), m.pData as *mut T, daten.len());
            self.ctx.Unmap(p, 0);
        }
        Ok(())
    }

    /// `ursprung`: Bildschirmpixel der linken oberen Ecke von `ziel`
    #[allow(clippy::too_many_arguments)]
    pub fn zeichnen(&self, ziel: &ID3D11RenderTargetView, ursprung: (i32, i32), gr: (u32, u32), leeren: Option<[f32; 4]>, bild: Option<&Bild>, ecken: &[Ecke], blick: Blick) -> Result<()> {
        unsafe {
            if let Some(f) = leeren {
                self.ctx.ClearRenderTargetView(ziel, &f);
            }
            let Some(bild) = bild else { return Ok(()) };
            self.schreiben(&self.ecken, ecken)?;
            self.schreiben(
                &self.werte,
                &[Festwerte {
                    ursprung: [ursprung.0 as f32, ursprung.1 as f32],
                    ausgabe: [gr.0 as f32, gr.1 as f32],
                    bild: [bild.b as f32, bild.h as f32],
                    radius: blick.radius,
                    deckkraft: blick.deckkraft,
                    schatten: blick.schatten,
                    skala: blick.skala,
                    frei: [0.0; 2],
                }],
            )?;
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(ziel.clone())]), None);
            c.OMSetBlendState(&self.misch, None, u32::MAX);
            c.RSSetState(&self.raster);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: gr.0 as f32, Height: gr.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetInputLayout(&self.form);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetVertexBuffers(0, 1, Some(&Some(self.ecken.clone())), Some(&(size_of::<Ecke>() as u32)), Some(&0));
            c.IASetIndexBuffer(&self.index, DXGI_FORMAT_R16_UINT, 0);
            c.VSSetShader(&self.vs, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.werte.clone())]));
            c.PSSetShader(&self.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.werte.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(bild.srv.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.lese.clone())]));
            c.DrawIndexed(self.anzahl, 0, 0);
        }
        Ok(())
    }

    /// Flaeche zum Zeichnen ausserhalb des Bildschirms (Vorschau, Tests)
    pub fn flaeche(&self, b: u32, h: u32) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC {
                Width: b, Height: h, MipLevels: 1, ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let (mut t, mut r) = (None, None);
            self.dev.CreateTexture2D(&d, None, Some(&mut t))?;
            let t = t.unwrap();
            self.dev.CreateRenderTargetView(&t, None, Some(&mut r))?;
            Ok((t, r.unwrap()))
        }
    }
}

#[derive(Clone, Copy)]
pub struct Blick {
    pub radius: f32,
    pub deckkraft: f32,
    pub schatten: f32,
    pub skala: f32,
}

/// Textur (Stufe `mip`) in den Speicher holen, dicht gepackt als BGRA
pub fn lesen(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, t: &ID3D11Texture2D, mip: u32) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut d);
        let (b, h) = ((d.Width >> mip).max(1), (d.Height >> mip).max(1));
        let s = D3D11_TEXTURE2D_DESC {
            Width: b, Height: h, MipLevels: 1, ArraySize: 1,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0, MiscFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..d
        };
        let mut z = None;
        dev.CreateTexture2D(&s, None, Some(&mut z))?;
        let z = z.unwrap();
        ctx.CopySubresourceRegion(&z, 0, 0, 0, 0, t, mip, None);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&z, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let mut aus = Vec::with_capacity((b * h * 4) as usize);
        for y in 0..h {
            aus.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), (b * 4) as usize));
        }
        ctx.Unmap(&z, 0);
        Ok((b, h, aus))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{netz, physik::*};

    /// 150 % und 200 %, dazu ein Bildschirm links oberhalb vom Hauptschirm (negative Koordinaten)
    #[test]
    fn auch_skaliert_und_links_vom_hauptschirm_pixelgenau_und_ohne_schattenkante() {
        unsafe {
            let f: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
            let z = Zeichner::neu(adapter_bei(&f, POINT { x: 10, y: 10 }).unwrap()).unwrap();
            let (b, h, bb, hh) = (401u32, 300u32, 900u32, 800u32);
            let pix: Vec<u8> = (0..b * h).flat_map(|i| [(i % b * 7 % 256) as u8, (i / b * 11 % 256) as u8, (i % 2 * 255) as u8, 0]).collect();
            let bild = z.bild(pix.as_ptr(), b, h).unwrap();
            let (t, rtv) = z.flaeche(bb, hh).unwrap();
            for skala in [1.5, 2.0] {
                let ursprung = (-1920, -300);
                let r = Rechteck { x: -1720.0, y: -100.0, b: b as f64, h: h as f64 };
                let mut e = Vec::new();
                let rand = netz::RAND * skala;
                netz::gelee(&mut e, &Gelee::neu(r, Werte::default()), r.b, r.h, rand);
                z.zeichnen(&rtv, ursprung, (bb, hh), Some([0.0; 4]), Some(&bild), &e, Blick { radius: 8.0 * skala as f32, deckkraft: 1.0, schatten: 0.42, skala: skala as f32 }).unwrap();
                let (_, _, aus) = lesen(&z.dev, &z.ctx, &t, 0).unwrap();
                for y in 17..h - 17 {
                    for x in 17..b - 17 {
                        let (i, j) = (((y * b + x) * 4) as usize, (((y + 200) * bb + x + 200) * 4) as usize);
                        assert!((0..3).all(|k| pix[i + k].abs_diff(aus[j + k]) <= 1), "{skala}: {x},{y}");
                    }
                }
                // letzte gezeichnete Reihe unten: kein sichtbarer Abbruch des Schattens
                let y = 200 + h + rand as u32 - 1;
                assert!((0..bb).all(|x| aus[((y * bb + x) * 4) as usize + 3] <= 1), "Kante bei {skala}");
            }
        }
    }

    /// Ohne diese Eigenschaft springt das Bild beim Wechsel zwischen Fenster und Ebene.
    #[test]
    fn in_ruhe_kommt_jedes_pixel_unveraendert_heraus() {
        unsafe {
            let f: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
            let z = Zeichner::neu(adapter_bei(&f, POINT { x: 10, y: 10 }).unwrap()).unwrap();
            let (b, h) = (401u32, 300u32);
            let pix: Vec<u8> = (0..b * h).flat_map(|i| {
                let (x, y) = (i % b, i / b);
                [(x * 7 % 256) as u8, (y * 11 % 256) as u8, if (x + y) % 2 == 0 { 255 } else { 0 }, 0]
            }).collect();
            let bild = z.bild(pix.as_ptr(), b, h).unwrap();
            let (t, rtv) = z.flaeche(700, 600).unwrap();
            let mut e = Vec::new();
            let r = Rechteck { x: 100.0, y: 120.0, b: b as f64, h: h as f64 };
            netz::gelee(&mut e, &Gelee::neu(r, Werte::default()), r.b, r.h, netz::RAND);
            z.zeichnen(&rtv, (0, 0), (700, 600), Some([0.0; 4]), Some(&bild), &e, Blick { radius: 8.0, deckkraft: 1.0, schatten: 0.4, skala: 1.0 }).unwrap();
            let (_, _, aus) = lesen(&z.dev, &z.ctx, &t, 0).unwrap();
            let mut schlimmster = 0;
            for y in 9..h - 9 {
                for x in 0..b {
                    let (i, j) = (((y * b + x) * 4) as usize, (((y + 120) * 700 + x + 100) * 4) as usize);
                    for k in 0..3 {
                        schlimmster = schlimmster.max(pix[i + k].abs_diff(aus[j + k]));
                    }
                    assert_eq!(aus[j + 3], 255, "Loch bei {x},{y}");
                }
            }
            assert!(schlimmster <= 1, "Abweichung {schlimmster}");
            // aussen am Rand muss der Schatten ganz auslaufen
            for x in 0..700 {
                assert_eq!(aus[((120 + 300 + 63) * 700 + x) as usize * 4 + 3], 0);
            }
        }
    }
}
