//! D3D11 device, resources and passes. The passes follow the pattern of a game: a scene with
//! depth in an offscreen HDR target, a fullscreen pass to the backbuffer, then the UI.

use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::ptr;

use acvk_test_app::content::{self, Object, Scene, SceneVertex, Ui, UiVertex};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_ENABLE_STRICTNESS, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{
    DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIAdapter, IDXGIDevice, IDXGIFactory, IDXGISwapChain, IDXGISwapChain1,
};
use windows::core::{Error, GUID, Interface, PCSTR, Result, s};

const SHADERS: &str = include_str!("shaders.hlsl");
const BACKBUFFER_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const MAX_UI_VERTICES: usize = 1024;

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

struct Pipeline {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    layout: Option<ID3D11InputLayout>,
}

/// Everything that depends on the window size.
struct Targets {
    size: (u32, u32),
    backbuffer: ID3D11RenderTargetView,
    scene: ID3D11RenderTargetView,
    scene_source: ID3D11ShaderResourceView,
    depth: ID3D11DepthStencilView,
}

pub struct Gpu {
    // Declared before the device, so that it is released first.
    targets: Option<Targets>,
    swapchain: IDXGISwapChain,
    context: ID3D11DeviceContext,
    device: ID3D11Device,

    scene_pipeline: Pipeline,
    post_pipeline: Pipeline,
    ui_pipeline: Pipeline,

    cube_vertices: ID3D11Buffer,
    cube_indices: ID3D11Buffer,
    cube_index_count: u32,
    /// The same cube for draws without indices.
    cube_corners: ID3D11Buffer,
    corner_arguments: ID3D11Buffer,
    pylon_arguments: ID3D11Buffer,
    object_constants: ID3D11Buffer,

    ui_vertices: ID3D11Buffer,
    ui_constants: ID3D11Buffer,
    white: ID3D11ShaderResourceView,
    font: ID3D11ShaderResourceView,
    point_sampler: ID3D11SamplerState,

    cull_back: ID3D11RasterizerState,
    cull_none: ID3D11RasterizerState,
    depth_on: ID3D11DepthStencilState,
    depth_off: ID3D11DepthStencilState,
    alpha_blend: ID3D11BlendState,
}

impl Gpu {
    pub fn new(window: HWND, size: (u32, u32)) -> Result<Self> {
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: size.0,
                Height: size.1,
                Format: BACKBUFFER_FORMAT,
                ..Default::default()
            },
            SampleDesc: ONE_SAMPLE,
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: window,
            Windowed: true.into(),
            // With one sequential buffer, the backbuffer keeps its content after `Present`, so
            // `read_presented` sees what was shown, including changes made by a `Present` hook.
            SwapEffect: DXGI_SWAP_EFFECT_SEQUENTIAL,
            Flags: 0,
        };
        let (mut swapchain, mut device, mut context) = (None, None, None);
        unsafe {
            D3D11CreateDeviceAndSwapChain(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut swapchain),
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let swapchain: IDXGISwapChain = created(swapchain)?;
        let device: ID3D11Device = created(device)?;
        let context: ID3D11DeviceContext = created(context)?;
        unsafe {
            let factory: IDXGIFactory = swapchain.GetParent()?;
            factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
        }

        let (vertices, indices) = content::cube();
        let corners: Vec<SceneVertex> = indices.iter().map(|&i| vertices[i as usize]).collect();
        let corner_arguments = [corners.len() as u32, 1, 0, 0];
        let pylon_arguments = [indices.len() as u32, content::PYLON_COUNT, 0, 0, 0];
        Ok(Self {
            targets: Some(Targets::new(&device, &swapchain, size)?),
            scene_pipeline: Pipeline::new(
                &device,
                s!("scene_vs"),
                s!("scene_ps"),
                &[
                    element(
                        s!("POSITION"),
                        DXGI_FORMAT_R32G32B32_FLOAT,
                        offset_of!(SceneVertex, position),
                    ),
                    element(
                        s!("NORMAL"),
                        DXGI_FORMAT_R32G32B32_FLOAT,
                        offset_of!(SceneVertex, normal),
                    ),
                ],
            )?,
            post_pipeline: Pipeline::new(&device, s!("post_vs"), s!("post_ps"), &[])?,
            ui_pipeline: Pipeline::new(
                &device,
                s!("ui_vs"),
                s!("ui_ps"),
                &[
                    element(
                        s!("POSITION"),
                        DXGI_FORMAT_R32G32_FLOAT,
                        offset_of!(UiVertex, position),
                    ),
                    element(
                        s!("TEXCOORD"),
                        DXGI_FORMAT_R32G32_FLOAT,
                        offset_of!(UiVertex, uv),
                    ),
                    element(
                        s!("COLOR"),
                        DXGI_FORMAT_R32G32B32A32_FLOAT,
                        offset_of!(UiVertex, color),
                    ),
                ],
            )?,
            cube_vertices: static_buffer(&device, &vertices, D3D11_BIND_VERTEX_BUFFER.0, 0)?,
            cube_indices: static_buffer(&device, &indices, D3D11_BIND_INDEX_BUFFER.0, 0)?,
            cube_index_count: indices.len() as u32,
            cube_corners: static_buffer(&device, &corners, D3D11_BIND_VERTEX_BUFFER.0, 0)?,
            corner_arguments: static_buffer(
                &device,
                &corner_arguments,
                0,
                D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS.0,
            )?,
            pylon_arguments: static_buffer(
                &device,
                &pylon_arguments,
                0,
                D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS.0,
            )?,
            object_constants: dynamic_buffer(
                &device,
                size_of::<Object>(),
                D3D11_BIND_CONSTANT_BUFFER,
            )?,
            ui_vertices: dynamic_buffer(
                &device,
                MAX_UI_VERTICES * size_of::<UiVertex>(),
                D3D11_BIND_VERTEX_BUFFER,
            )?,
            ui_constants: dynamic_buffer(
                &device,
                size_of::<[f32; 4]>(),
                D3D11_BIND_CONSTANT_BUFFER,
            )?,
            white: texture(&device, 1, 1, &[255; 4])?,
            font: texture(
                &device,
                content::FONT_WIDTH as u32,
                content::FONT_HEIGHT as u32,
                &content::font(),
            )?,
            point_sampler: create(|out| unsafe {
                device.CreateSamplerState(
                    &D3D11_SAMPLER_DESC {
                        Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
                        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                        ComparisonFunc: D3D11_COMPARISON_NEVER,
                        MaxLOD: f32::MAX,
                        ..Default::default()
                    },
                    Some(out),
                )
            })?,
            cull_back: rasterizer_state(&device, D3D11_CULL_BACK)?,
            cull_none: rasterizer_state(&device, D3D11_CULL_NONE)?,
            depth_on: depth_state(&device, true)?,
            depth_off: depth_state(&device, false)?,
            alpha_blend: create(|out| {
                let mut desc = D3D11_BLEND_DESC::default();
                desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: true.into(),
                    SrcBlend: D3D11_BLEND_SRC_ALPHA,
                    DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOp: D3D11_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D11_BLEND_ONE,
                    DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOpAlpha: D3D11_BLEND_OP_ADD,
                    RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
                };
                unsafe { device.CreateBlendState(&desc, Some(out)) }
            })?,
            swapchain,
            context,
            device,
        })
    }

    pub fn adapter_name(&self) -> Result<String> {
        let desc = unsafe { self.adapter()?.GetDesc()? };
        let name = desc.Description;
        let length = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Ok(String::from_utf16_lossy(&name[..length]))
    }

    /// Only DXVK's devices implement `IDXGIVkInteropDevice`; WineD3D's do not.
    pub fn is_dxvk(&self) -> bool {
        const INTEROP_DEVICE: GUID = GUID::from_u128(0xe2ef5fa5_dc21_4af7_90c4_f67ef6a09323);
        let mut interop = ptr::null_mut();
        unsafe {
            let found = self.device.query(&INTEROP_DEVICE, &mut interop).is_ok();
            if !interop.is_null() {
                drop(windows::core::IUnknown::from_raw(interop));
            }
            found
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.targets.as_ref().map_or((0, 0), |targets| targets.size)
    }

    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        // ResizeBuffers fails while anything still refers to the old backbuffer.
        self.targets = None;
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            self.swapchain.ResizeBuffers(
                0,
                size.0,
                size.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.targets = Some(Targets::new(&self.device, &self.swapchain, size)?);
        Ok(())
    }

    /// `direct` draws to the backbuffer. The colours are then darker, as `draw_post` is what
    /// brings them to their displayed values. Without `clear`, the scene goes over what is there.
    pub fn draw_scene(&self, scene: &Scene, direct: bool, clear: bool) -> Result<()> {
        let Some(targets) = &self.targets else {
            return Ok(());
        };
        let context = &self.context;
        let sky = content::SKY.map(|c| c * c);
        let target = if direct {
            &targets.backbuffer
        } else {
            &targets.scene
        };
        unsafe {
            // The post pass of the last frame left the scene bound as a source.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), &targets.depth);
            context.RSSetViewports(Some(&[viewport(targets.size)]));
            if clear {
                context.ClearRenderTargetView(target, &[sky[0], sky[1], sky[2], 1.0]);
            }
            context.ClearDepthStencilView(&targets.depth, D3D11_CLEAR_DEPTH.0, 1.0, 0);

            self.bind(&self.scene_pipeline);
            context.RSSetState(&self.cull_back);
            context.OMSetDepthStencilState(&self.depth_on, 0);
            context.OMSetBlendState(None, None, u32::MAX);
            context.IASetIndexBuffer(&self.cube_indices, DXGI_FORMAT_R16_UINT, 0);
            context.VSSetConstantBuffers(0, Some(&[Some(self.object_constants.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.object_constants.clone())]));

            // Every kind of draw call, so that the hook DLL is tested with each.
            let count = self.cube_index_count;
            for (index, object) in scene.objects.iter().enumerate() {
                self.write(&self.object_constants, &[*object])?;
                self.bind_vertices::<SceneVertex>(if index % 4 < 2 {
                    &self.cube_vertices
                } else {
                    &self.cube_corners
                });
                match index % 4 {
                    0 => context.DrawIndexed(count, 0, 0),
                    1 => context.DrawIndexedInstanced(count, 1, 0, 0, 0),
                    2 => context.DrawInstanced(count, 1, 0, 0),
                    _ => context.DrawInstancedIndirect(&self.corner_arguments, 0),
                }
            }
            self.bind_vertices::<SceneVertex>(&self.cube_vertices);
            self.write(&self.object_constants, &[scene.pylons])?;
            context.DrawIndexedInstancedIndirect(&self.pylon_arguments, 0);
        }
        Ok(())
    }

    pub fn draw_post(&self) {
        let Some(targets) = &self.targets else {
            return;
        };
        let context = &self.context;
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(targets.backbuffer.clone())]), None);
            self.bind(&self.post_pipeline);
            context.RSSetState(&self.cull_none);
            context.OMSetDepthStencilState(&self.depth_off, 0);
            context.PSSetShaderResources(0, Some(&[Some(targets.scene_source.clone())]));
            context.Draw(3, 0);
        }
    }

    pub fn draw_ui(&self, ui: &Ui) -> Result<()> {
        let context = &self.context;
        let (width, height) = self.size();
        unsafe {
            self.write(
                &self.ui_constants,
                &[[width as f32, height as f32, 0.0, 0.0]],
            )?;
            self.bind(&self.ui_pipeline);
            context.RSSetState(&self.cull_none);
            context.OMSetDepthStencilState(&self.depth_off, 0);
            context.OMSetBlendState(&self.alpha_blend, None, u32::MAX);
            context.VSSetConstantBuffers(0, Some(&[Some(self.ui_constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.point_sampler.clone())]));
            self.bind_vertices::<UiVertex>(&self.ui_vertices);

            for (vertices, source) in [(&ui.shapes, &self.white), (&ui.text, &self.font)] {
                self.write(&self.ui_vertices, vertices)?;
                context.PSSetShaderResources(0, Some(&[Some(source.clone())]));
                context.Draw(vertices.len() as u32, 0);
            }
        }
        Ok(())
    }

    pub fn present(&self, present1: bool) -> Result<()> {
        let flags = DXGI_PRESENT(0);
        unsafe {
            if present1 {
                let swapchain: IDXGISwapChain1 = self.swapchain.cast()?;
                let parameters = DXGI_PRESENT_PARAMETERS::default();
                swapchain.Present1(0, flags, &parameters).ok()
            } else {
                self.swapchain.Present(0, flags).ok()
            }
        }
    }

    /// Reads back the backbuffer as it was at the end of the last `present`.
    pub fn read_presented(&self) -> Result<Image> {
        let (width, height) = self.size();
        unsafe {
            let backbuffer: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            backbuffer.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let staging: ID3D11Texture2D =
                create(|out| self.device.CreateTexture2D(&desc, None, Some(out)))?;
            self.context.CopyResource(&staging, &backbuffer);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            for y in 0..height {
                let row = mapped
                    .pData
                    .cast::<u8>()
                    .add((y * mapped.RowPitch) as usize);
                let row = std::slice::from_raw_parts(row, width as usize * 4);
                rgb.extend(
                    row.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2]]),
                );
            }
            self.context.Unmap(&staging, 0);
            Ok(Image { width, height, rgb })
        }
    }

    fn adapter(&self) -> Result<IDXGIAdapter> {
        unsafe { self.device.cast::<IDXGIDevice>()?.GetAdapter() }
    }

    unsafe fn bind(&self, pipeline: &Pipeline) {
        unsafe {
            self.context.IASetInputLayout(pipeline.layout.as_ref());
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&pipeline.vertex, None);
            self.context.PSSetShader(&pipeline.pixel, None);
        }
    }

    unsafe fn bind_vertices<T>(&self, buffer: &ID3D11Buffer) {
        let buffer = Some(buffer.clone());
        let stride = size_of::<T>() as u32;
        unsafe {
            self.context
                .IASetVertexBuffers(0, 1, Some(&buffer), Some(&stride), Some(&0));
        }
    }

    /// Replaces the content of a dynamic buffer.
    fn write<T: Copy>(&self, buffer: &ID3D11Buffer, data: &[T]) -> Result<()> {
        unsafe {
            let mut desc = D3D11_BUFFER_DESC::default();
            buffer.GetDesc(&mut desc);
            assert!(size_of_val(data) <= desc.ByteWidth as usize);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast(), data.len());
            self.context.Unmap(buffer, 0);
        }
        Ok(())
    }
}

impl Targets {
    fn new(device: &ID3D11Device, swapchain: &IDXGISwapChain, size: (u32, u32)) -> Result<Self> {
        let target = |format, bind: i32| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: ONE_SAMPLE,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind as u32,
                ..Default::default()
            };
            create(|out| unsafe { device.CreateTexture2D(&desc, None, Some(out)) })
        };
        let scene = target(
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0,
        )?;
        let depth = target(DXGI_FORMAT_D32_FLOAT, D3D11_BIND_DEPTH_STENCIL.0)?;
        unsafe {
            let backbuffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            Ok(Self {
                size,
                backbuffer: create(|out| {
                    device.CreateRenderTargetView(&backbuffer, None, Some(out))
                })?,
                scene: create(|out| device.CreateRenderTargetView(&scene, None, Some(out)))?,
                scene_source: create(|out| {
                    device.CreateShaderResourceView(&scene, None, Some(out))
                })?,
                depth: create(|out| device.CreateDepthStencilView(&depth, None, Some(out)))?,
            })
        }
    }
}

impl Pipeline {
    fn new(
        device: &ID3D11Device,
        vertex_entry: PCSTR,
        pixel_entry: PCSTR,
        elements: &[D3D11_INPUT_ELEMENT_DESC],
    ) -> Result<Self> {
        let vertex_code = compile(vertex_entry, s!("vs_5_0"))?;
        let pixel_code = compile(pixel_entry, s!("ps_5_0"))?;
        unsafe {
            Ok(Self {
                vertex: create(|out| device.CreateVertexShader(&vertex_code, None, Some(out)))?,
                pixel: create(|out| device.CreatePixelShader(&pixel_code, None, Some(out)))?,
                layout: if elements.is_empty() {
                    None
                } else {
                    Some(create(|out| {
                        device.CreateInputLayout(elements, &vertex_code, Some(out))
                    })?)
                },
            })
        }
    }
}

const ONE_SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};

/// Turns D3D11's optional out parameter into a result.
fn create<T>(call: impl FnOnce(&mut Option<T>) -> Result<()>) -> Result<T> {
    let mut out = None;
    call(&mut out)?;
    created(out)
}

fn created<T>(object: Option<T>) -> Result<T> {
    object.ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_POINTER))
}

fn viewport(size: (u32, u32)) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        Width: size.0 as f32,
        Height: size.1 as f32,
        MaxDepth: 1.0,
        ..Default::default()
    }
}

fn element(name: PCSTR, format: DXGI_FORMAT, offset: usize) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC {
        SemanticName: name,
        Format: format,
        AlignedByteOffset: offset as u32,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        ..Default::default()
    }
}

fn rasterizer_state(device: &ID3D11Device, cull: D3D11_CULL_MODE) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: cull,
        FrontCounterClockwise: true.into(),
        DepthClipEnable: true.into(),
        ..Default::default()
    };
    create(|out| unsafe { device.CreateRasterizerState(&desc, Some(out)) })
}

fn depth_state(device: &ID3D11Device, enabled: bool) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: enabled.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_LESS,
        ..Default::default()
    };
    create(|out| unsafe { device.CreateDepthStencilState(&desc, Some(out)) })
}

fn static_buffer<T: Copy>(
    device: &ID3D11Device,
    data: &[T],
    bind: i32,
    misc: i32,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of_val(data) as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind as u32,
        MiscFlags: misc as u32,
        ..Default::default()
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast::<c_void>(),
        ..Default::default()
    };
    create(|out| unsafe { device.CreateBuffer(&desc, Some(&initial), Some(out)) })
}

fn dynamic_buffer(
    device: &ID3D11Device,
    size: usize,
    bind: D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    create(|out| unsafe { device.CreateBuffer(&desc, None, Some(out)) })
}

fn texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: ONE_SAMPLE,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: rgba.as_ptr().cast::<c_void>(),
        SysMemPitch: width * 4,
        ..Default::default()
    };
    unsafe {
        let texture: ID3D11Texture2D =
            create(|out| device.CreateTexture2D(&desc, Some(&initial), Some(out)))?;
        create(|out| device.CreateShaderResourceView(&texture, None, Some(out)))
    }
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut messages) = (None, None);
    let result = unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            s!("shaders.hlsl"),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_ENABLE_STRICTNESS,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    if let Err(error) = result {
        let messages = messages.map(|m| String::from_utf8_lossy(&blob_bytes(&m)).into_owned());
        return Err(Error::new(error.code(), messages.unwrap_or_default()));
    }
    Ok(blob_bytes(&created(code)?))
}

fn blob_bytes(blob: &ID3DBlob) -> Vec<u8> {
    unsafe {
        let data = blob.GetBufferPointer().cast::<u8>();
        std::slice::from_raw_parts(data, blob.GetBufferSize()).to_vec()
    }
}
