//! Draws the window with Direct3D 11, on the same device that decodes. Pictures of a video are textures like any other
//! for the rest of the program, under the numbers below.

use crate::{
    gpu::Gpu,
    media::{Colors, Curve, Frame, Look, Picture},
};
use egui::{
    epaint::{textures::TexturesDelta, ImageData, Primitive, Vertex},
    ClippedPrimitive, TextureId,
};
use std::collections::HashMap;
use windows::{
    core::{s, Interface, Result},
    Win32::{
        Media::MediaFoundation::IMFSample,
        Foundation::{HWND, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
};

/// The video that is playing.
pub const MAIN: TextureId = TextureId::User(1);
/// The small picture above the time line.
pub const PREVIEW: TextureId = TextureId::User(2);

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

/// A texture of the window itself: text and images.
struct Image {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

type Views = [Option<ID3D11ShaderResourceView>; 2];

/// A picture that is drawn right from the memory of the decoder, which may not use it until the next one is shown.
struct Borrowed {
    views: Views,
    _keep: IMFSample,
}

/// A picture of a video: brightness, colours, and how to read them.
struct Shown {
    texture: Option<ID3D11Texture2D>,
    borrowed: Option<Borrowed>,
    /// The decoder has a few places for pictures and uses them in turn. By texture and number in it.
    known: HashMap<(usize, u32), Views>,
    views: [Option<ID3D11ShaderResourceView>; 2],
    formats: (DXGI_FORMAT, DXGI_FORMAT),
    constants: ID3D11Buffer,
    look: Look,
    size: (u32, u32),
}

pub struct Painter {
    gpu: Gpu,
    /// `None` in tests.
    chain: Option<IDXGISwapChain1>,
    target: Option<ID3D11RenderTargetView>,
    size: (u32, u32),
    vertex: ID3D11VertexShader,
    flat: ID3D11PixelShader,
    video: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    screen: ID3D11Buffer,
    vertices: (Option<ID3D11Buffer>, usize),
    indices: (Option<ID3D11Buffer>, usize),
    images: HashMap<TextureId, Image>,
    shown: HashMap<TextureId, Shown>,
}

/// Calls a function that returns through a pointer.
fn made<T>(f: impl FnOnce(*mut Option<T>) -> Result<()>) -> Result<T> {
    let mut t = None;
    f(&mut t)?;
    Ok(t.expect("no error"))
}

fn buffer(d: &ID3D11Device, bytes: usize, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.next_multiple_of(16) as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    made(|p| unsafe { d.CreateBuffer(&desc, None, Some(p)) })
}

fn texture(d: &ID3D11Device, (w, h): (u32, u32), format: DXGI_FORMAT, usage: D3D11_USAGE, bind: D3D11_BIND_FLAG) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: if usage == D3D11_USAGE_STAGING { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    made(|p| unsafe { d.CreateTexture2D(&desc, None, Some(p)) })
}

fn view(d: &ID3D11Device, t: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } },
    };
    made(|p| unsafe { d.CreateShaderResourceView(t, Some(&desc), Some(p)) })
}

/// One picture out of the many in a decoder's texture.
fn layer_view(d: &ID3D11Device, t: &ID3D11Texture2D, format: DXGI_FORMAT, layer: u32) -> Result<ID3D11ShaderResourceView> {
    let part = D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: layer, ArraySize: 1 };
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DARRAY,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: part },
    };
    made(|p| unsafe { d.CreateShaderResourceView(t, Some(&desc), Some(p)) })
}

/// What the shader multiplies Y, U, V and 1 with to get red, green and blue.
fn colors(l: &Look) -> [[f32; 4]; 3] {
    let (kr, kb) = match l.colors {
        Colors::Bt601 => (0.299, 0.114),
        Colors::Bt709 => (0.2126, 0.0722),
        Colors::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    // Ten bits are kept in the upper part of sixteen.
    let (most, one) = if l.ten_bit { (65535.0, 64.0 * 4.0) } else { (255.0, 1.0) };
    let (black, y, c) = if l.full_range {
        let top = if l.ten_bit { 65535.0 / (1023.0 * 64.0) } else { 1.0 };
        (0.0, top, top)
    } else {
        (16.0 * one / most, most / (219.0 * one), most / (224.0 * one))
    };
    let middle = 128.0 * one / most;
    let row = |u: f32, v: f32| [y, u * c, v * c, -y * black - (u + v) * c * middle];
    [row(0.0, 2.0 * (1.0 - kr)), row(-2.0 * kb * (1.0 - kb) / kg, -2.0 * kr * (1.0 - kr) / kg), row(2.0 * (1.0 - kb), 0.0)]
}

impl Painter {
    pub fn new(gpu: &Gpu, window: HWND, size: (u32, u32)) -> Result<Painter> {
        let chain = unsafe {
            let d = &gpu.device;
            let dxgi: IDXGIDevice1 = d.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0.max(1),
                Height: size.1.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let chain = factory.CreateSwapChainForHwnd(d, window, &desc, None, None)?;
            factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
            chain
        };
        Self::with(gpu, Some(chain), size)
    }

    #[cfg(test)]
    pub fn without_window(gpu: &Gpu) -> Result<Painter> {
        Self::with(gpu, None, (1, 1))
    }

    fn with(gpu: &Gpu, chain: Option<IDXGISwapChain1>, size: (u32, u32)) -> Result<Painter> {
        let d = &gpu.device;
        unsafe {
            let part = |name, format, at| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                Format: format,
                AlignedByteOffset: at,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            };
            let parts = [
                part(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                part(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                part(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
            ];
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let raster = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: true.into(), ..Default::default() };
            let sampler = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            Ok(Painter {
                target: None,
                size,
                vertex: made(|p| d.CreateVertexShader(shader!("vertex"), None, Some(p)))?,
                flat: made(|p| d.CreatePixelShader(shader!("flat"), None, Some(p)))?,
                video: made(|p| d.CreatePixelShader(shader!("video"), None, Some(p)))?,
                layout: made(|p| d.CreateInputLayout(&parts, shader!("vertex"), Some(p)))?,
                blend: made(|p| d.CreateBlendState(&blend, Some(p)))?,
                raster: made(|p| d.CreateRasterizerState(&raster, Some(p)))?,
                sampler: made(|p| d.CreateSamplerState(&sampler, Some(p)))?,
                screen: buffer(d, 16, D3D11_BIND_CONSTANT_BUFFER)?,
                vertices: (None, 0),
                indices: (None, 0),
                images: HashMap::new(),
                shown: HashMap::new(),
                gpu: gpu.clone(),
                chain,
            })
        }
    }

    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        self.target = None;
        self.size = size;
        unsafe {
            self.gpu.context.OMSetRenderTargets(None, None);
            self.chain.as_ref().expect("a window").ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, Default::default())
        }
    }

    fn fill(&self, b: &ID3D11Buffer, bytes: &[u8]) -> Result<()> {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.context.Map(b, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.pData as *mut u8, bytes.len());
            self.gpu.context.Unmap(b, 0);
        }
        Ok(())
    }

    /// Take over a picture. It is copied, so that the decoder has its memory back at once.
    pub fn set_picture(&mut self, id: TextureId, f: &Frame) -> Result<()> {
        let d = &self.gpu.device;
        let format = if f.look.ten_bit { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 };
        let mut free = false;
        let size = match &f.picture {
            Picture::Gpu { texture, .. } => {
                let mut t = D3D11_TEXTURE2D_DESC::default();
                unsafe { texture.GetDesc(&mut t) };
                free = t.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0;
                (t.Width, t.Height)
            }
            Picture::Memory(_) => (f.look.width.next_multiple_of(2), f.look.height.next_multiple_of(2)),
        };
        if self.shown.get(&id).is_none_or(|s| s.size != size || s.look != f.look) {
            let (y, uv) = if f.look.ten_bit { (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM) } else { (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM) };
            let constants = buffer(d, 64, D3D11_BIND_CONSTANT_BUFFER)?;
            let curve = match f.look.curve {
                Curve::Normal => 0.0,
                Curve::Pq => 1.0,
                Curve::Hlg => 2.0,
            };
            let mut all: Vec<f32> = colors(&f.look).concat();
            all.extend([f.look.width as f32 / size.0 as f32, f.look.height as f32 / size.1 as f32, curve]);
            all.push((f.look.colors == Colors::Bt2020) as u8 as f32);
            self.fill(&constants, floats(&all))?;
            self.shown.insert(id, Shown { texture: None, borrowed: None, known: HashMap::new(), views: [None, None], formats: (y, uv), constants, look: f.look, size });
        }
        let s = self.shown.get_mut(&id).expect("just made");
        if let Picture::Gpu { texture, layer, keep } = &f.picture {
            if free {
                let place = (texture.as_raw() as usize, *layer);
                let views = match s.known.get(&place) {
                    Some(v) => v.clone(),
                    None => {
                        let v = [Some(layer_view(d, texture, s.formats.0, *layer)?), Some(layer_view(d, texture, s.formats.1, *layer)?)];
                        // The views keep their textures alive, so old ones have to go at some time.
                        if s.known.len() > 40 {
                            s.known.clear();
                        }
                        s.known.insert(place, v.clone());
                        v
                    }
                };
                s.borrowed = Some(Borrowed { views, _keep: keep.clone() });
                return Ok(());
            }
        }
        s.borrowed = None;
        if s.texture.is_none() {
            let t = texture(d, size, format, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE)?;
            s.views = [Some(layer_view(d, &t, s.formats.0, 0)?), Some(layer_view(d, &t, s.formats.1, 0)?)];
            s.texture = Some(t);
        }
        let to = s.texture.as_ref().expect("just made");
        unsafe {
            match &f.picture {
                Picture::Gpu { texture, layer, .. } => self.gpu.context.CopySubresourceRegion(to, 0, 0, 0, 0, texture, *layer, None),
                Picture::Memory(bytes) => {
                    let line = size.0 * if f.look.ten_bit { 2 } else { 1 };
                    if bytes.len() >= (line * size.1 * 3 / 2) as usize {
                        self.gpu.context.UpdateSubresource(to, 0, None, bytes.as_ptr() as _, line, 0);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn look(&self, id: TextureId) -> Option<Look> {
        self.shown.get(&id).map(|s| s.look)
    }

    pub fn drop_picture(&mut self, id: TextureId) {
        self.shown.remove(&id);
    }

    fn set_images(&mut self, changes: &mut TexturesDelta) -> Result<()> {
        for (id, all) in changes.set.drain() {
            for c in all {
                let ImageData::Color(i) = &c.image;
                let [w, h] = [i.resolution()[0] as u32, i.resolution()[1] as u32];
                if c.pos.is_none() && (w > 0 && h > 0) {
                    let t = texture(&self.gpu.device, (w, h), DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE)?;
                    let view = view(&self.gpu.device, &t, DXGI_FORMAT_R8G8B8A8_UNORM)?;
                    self.images.insert(id, Image { texture: t, view });
                }
                let Some(to) = self.images.get(&id) else { continue };
                let [x, y] = c.pos.unwrap_or_default().map(|n| n as u32);
                let part = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
                unsafe { self.gpu.context.UpdateSubresource(&to.texture, 0, Some(&part), i.pixels().as_ptr() as _, w * 4, 0) };
            }
        }
        Ok(())
    }

    /// Draw everything and show it. Waits for the screen.
    pub fn paint(&mut self, pieces: &[ClippedPrimitive], mut images: TexturesDelta, scale: f32, shoot: bool) -> Result<Option<image::RgbaImage>> {
        self.set_images(&mut images)?;
        let chain = self.chain.clone().expect("a window");
        if self.target.is_none() {
            let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }?;
            self.target = Some(made(|p| unsafe { self.gpu.device.CreateRenderTargetView(&back, None, Some(p)) })?);
        }
        let target = self.target.clone().expect("just made");
        self.draw(&target, self.size, pieces, scale)?;
        for id in images.free.drain() {
            self.images.remove(&id);
        }
        let shot = if shoot { Some(self.read_back(&unsafe { chain.GetBuffer(0) }?, self.size)?) } else { None };
        unsafe { chain.Present(1, Default::default()) }.ok()?;
        Ok(shot)
    }

    fn draw(&mut self, target: &ID3D11RenderTargetView, size: (u32, u32), pieces: &[ClippedPrimitive], scale: f32) -> Result<()> {
        let meshes = || pieces.iter().filter_map(|p| if let Primitive::Mesh(m) = &p.primitive { Some((p.clip_rect, m)) } else { None });
        let (v, i) = meshes().fold((0, 0), |(v, i), (_, m)| (v + m.vertices.len(), i + m.indices.len()));
        let d = &self.gpu.device;
        if self.vertices.1 < v {
            self.vertices = (Some(buffer(d, v * 2 * size_of::<Vertex>(), D3D11_BIND_VERTEX_BUFFER)?), v * 2);
        }
        if self.indices.1 < i {
            self.indices = (Some(buffer(d, i * 2 * 4, D3D11_BIND_INDEX_BUFFER)?), i * 2);
        }
        let c = self.gpu.context.clone();
        unsafe {
            if v > 0 && i > 0 {
                let map = |b: &Option<ID3D11Buffer>| -> Result<*mut u8> {
                    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                    c.Map(b.as_ref().expect("made above"), 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
                    Ok(m.pData as _)
                };
                let (mut vs, mut is) = (map(&self.vertices.0)? as *mut Vertex, map(&self.indices.0)? as *mut u32);
                for (_, m) in meshes() {
                    std::ptr::copy_nonoverlapping(m.vertices.as_ptr(), vs, m.vertices.len());
                    std::ptr::copy_nonoverlapping(m.indices.as_ptr(), is, m.indices.len());
                    (vs, is) = (vs.add(m.vertices.len()), is.add(m.indices.len()));
                }
                c.Unmap(self.vertices.0.as_ref().expect("made above"), 0);
                c.Unmap(self.indices.0.as_ref().expect("made above"), 0);
            }
            self.fill(&self.screen, floats(&[size.0 as f32 / scale, size.1 as f32 / scale, 0.0, 0.0]))?;
            c.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]);
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.RSSetState(&self.raster);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetInputLayout(&self.layout);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let (stride, zero) = (size_of::<Vertex>() as u32, 0);
            c.IASetVertexBuffers(0, 1, Some(&self.vertices.0), Some(&stride), Some(&zero));
            c.IASetIndexBuffer(self.indices.0.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            c.VSSetShader(&self.vertex, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.screen.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let (mut v, mut i) = (0, 0);
            for (clip, m) in meshes() {
                let (first, base) = (i as u32, v as i32);
                (v, i) = (v + m.vertices.len(), i + m.indices.len());
                let px = |n: f32, most: u32| (n * scale).round().clamp(0.0, most as f32) as i32;
                let r = RECT { left: px(clip.min.x, size.0), top: px(clip.min.y, size.1), right: px(clip.max.x, size.0), bottom: px(clip.max.y, size.1) };
                if r.right <= r.left || r.bottom <= r.top {
                    continue;
                }
                c.RSSetScissorRects(Some(&[r]));
                if let Some(s) = self.shown.get(&m.texture_id) {
                    c.PSSetShader(&self.video, None);
                    c.PSSetShaderResources(0, Some(s.borrowed.as_ref().map_or(&s.views, |b| &b.views)));
                    c.PSSetConstantBuffers(0, Some(&[Some(s.constants.clone())]));
                } else if let Some(t) = self.images.get(&m.texture_id) {
                    c.PSSetShader(&self.flat, None);
                    c.PSSetShaderResources(0, Some(&[Some(t.view.clone())]));
                } else {
                    continue;
                }
                c.DrawIndexed(m.indices.len() as u32, first, base);
            }
        }
        Ok(())
    }

    /// The picture alone, as it would be on a screen of its own size, not wider than `widest`.
    pub fn still(&mut self, id: TextureId, widest: u32) -> Result<Option<image::RgbaImage>> {
        let Some(l) = self.look(id) else { return Ok(None) };
        let (mut w, mut h) = (l.height as f32 * l.aspect, l.height as f32);
        if l.turns % 2 == 1 {
            (w, h) = (h, w);
        }
        let less = (widest as f32 / w).min(1.0);
        let size = ((w * less).round().max(1.0) as u32, (h * less).round().max(1.0) as u32);
        let t = texture(
            &self.gpu.device,
            size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0),
        )?;
        let target = made(|p| unsafe { self.gpu.device.CreateRenderTargetView(&t, None, Some(p)) })?;
        let all = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0 as f32, size.1 as f32));
        let piece = ClippedPrimitive { clip_rect: all, primitive: Primitive::Mesh(quad(id, all, l.turns)) };
        self.draw(&target, size, &[piece], 1.0)?;
        self.read_back(&t, size).map(Some)
    }

    fn read_back(&self, from: &ID3D11Texture2D, size: (u32, u32)) -> Result<image::RgbaImage> {
        let copy = texture(&self.gpu.device, size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0))?;
        let mut out = image::RgbaImage::new(size.0, size.1);
        unsafe {
            self.gpu.context.CopyResource(&copy, from);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            for (y, line) in out.chunks_exact_mut(size.0 as usize * 4).enumerate() {
                let from = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), line.len());
                for (to, b) in line.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                    to.copy_from_slice(&[b[2], b[1], b[0], 255]);
                }
            }
            self.gpu.context.Unmap(&copy, 0);
        }
        Ok(out)
    }
}

/// A picture filling `rect`, turned the way the camera was held.
pub fn quad(id: TextureId, rect: egui::Rect, turns: u32) -> egui::Mesh {
    let mut m = egui::Mesh::with_texture(id);
    m.add_rect_with_uv(rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    for v in &mut m.vertices {
        for _ in 0..turns {
            v.uv = egui::pos2(v.uv.y, 1.0 - v.uv.x);
        }
    }
    m
}

fn floats(f: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(f.as_ptr() as _, size_of_val(f)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_black_and_red_come_out_right() {
        let mut l = Look { width: 2, height: 2, aspect: 1.0, turns: 0, fps: 30.0, ten_bit: false, full_range: false, colors: Colors::Bt709, curve: Curve::Normal };
        let rgb = |l: &Look, yuv: [f32; 3]| {
            let most = if l.ten_bit { 65535.0 } else { 255.0 };
            colors(l).map(|r| ((r[0] * yuv[0] / most + r[1] * yuv[1] / most + r[2] * yuv[2] / most + r[3]) * 255.0).round() as i32)
        };
        assert_eq!(rgb(&l, [235.0, 128.0, 128.0]), [255, 255, 255]);
        assert_eq!(rgb(&l, [16.0, 128.0, 128.0]), [0, 0, 0]);
        let red = rgb(&l, [63.0, 102.0, 240.0]);
        assert!(red[0] > 252 && red[1].abs() < 3 && red[2].abs() < 3, "{red:?}");
        l.ten_bit = true;
        assert_eq!(rgb(&l, [940.0 * 64.0, 512.0 * 64.0, 512.0 * 64.0]), [255, 255, 255]);
        l.full_range = true;
        assert_eq!(rgb(&l, [1023.0 * 64.0, 512.0 * 64.0, 512.0 * 64.0]), [255, 255, 255]);
    }
}
