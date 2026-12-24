//! Creates graphics pipelines for dynamic rendering. Viewport and scissor are always dynamic.

use std::io::Cursor;

use ash::vk;

use crate::{Device, Result};

/// The default is a pass without vertex buffers, culling, depth or blending.
#[derive(Clone, Copy, Default)]
pub struct PipelineDesc<'a> {
    pub layout: vk::PipelineLayout,
    /// SPIR-V.
    pub vertex: &'a [u8],
    pub fragment: Option<&'a [u8]>,
    /// The fragment shader's specialization constants, by their number.
    pub constants: [bool; 2],
    pub bindings: &'a [vk::VertexInputBindingDescription],
    pub attributes: &'a [vk::VertexInputAttributeDescription],
    /// Back faces are those that are clockwise on the screen.
    pub cull_back: bool,
    pub color: Option<vk::Format>,
    pub depth: Option<Depth>,
    pub alpha_blend: bool,
}

#[derive(Clone, Copy)]
pub struct Depth {
    pub format: vk::Format,
    pub compare: vk::CompareOp,
    pub write: bool,
    /// Constant and slope-scaled bias.
    pub bias: (f32, f32),
}

pub fn pipeline(device: &Device, desc: &PipelineDesc) -> Result<vk::Pipeline> {
    let vertex = shader(device, desc.vertex)?;
    let fragment = desc.fragment.map(|code| shader(device, code)).transpose();
    let pipeline = match &fragment {
        Ok(fragment) => create(device, desc, vertex, *fragment),
        Err(_) => Ok(vk::Pipeline::null()),
    };
    unsafe {
        device.raw.destroy_shader_module(vertex, None);
        // Null is allowed.
        let fragment = fragment.as_ref().copied().ok().flatten();
        let fragment = fragment.unwrap_or(vk::ShaderModule::null());
        device.raw.destroy_shader_module(fragment, None);
    }
    fragment?;
    pipeline
}

fn shader(device: &Device, spirv: &[u8]) -> Result<vk::ShaderModule> {
    let code = ash::util::read_spv(&mut Cursor::new(spirv))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    Ok(unsafe { device.raw.create_shader_module(&info, None)? })
}

fn create(
    device: &Device,
    desc: &PipelineDesc,
    vertex: vk::ShaderModule,
    fragment: Option<vk::ShaderModule>,
) -> Result<vk::Pipeline> {
    let values: Vec<u8> = desc
        .constants
        .iter()
        .flat_map(|value| u32::from(*value).to_ne_bytes())
        .collect();
    let entries = [0, 1].map(|id| vk::SpecializationMapEntry {
        constant_id: id,
        offset: id * 4,
        size: 4,
    });
    let constants = vk::SpecializationInfo::default()
        .map_entries(&entries)
        .data(&values);
    let stage = |stage, module| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    };
    let mut stages = vec![stage(vk::ShaderStageFlags::VERTEX, vertex)];
    if let Some(fragment) = fragment {
        let stage = stage(vk::ShaderStageFlags::FRAGMENT, fragment);
        stages.push(stage.specialization_info(&constants));
    }
    let vertices = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(desc.bindings)
        .vertex_attribute_descriptions(desc.attributes);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let mut raster = vk::PipelineRasterizationStateCreateInfo::default()
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);
    if desc.cull_back {
        raster = raster.cull_mode(vk::CullModeFlags::BACK);
    }
    let samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let mut depth = vk::PipelineDepthStencilStateCreateInfo::default();
    let mut rendering = vk::PipelineRenderingCreateInfo::default();
    if let Some(state) = desc.depth {
        let (constant, slope) = state.bias;
        raster = raster
            .depth_bias_enable(state.bias != (0.0, 0.0))
            .depth_bias_constant_factor(constant)
            .depth_bias_slope_factor(slope);
        depth = depth
            .depth_test_enable(true)
            .depth_write_enable(state.write)
            .depth_compare_op(state.compare);
        rendering = rendering.depth_attachment_format(state.format);
    }
    // The target's alpha keeps the value it was cleared to: many opaque textures use theirs for
    // something else.
    let rgb = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
    let attachments = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(desc.alpha_blend)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_write_mask(rgb)];
    let mut blend = vk::PipelineColorBlendStateCreateInfo::default();
    if desc.color.is_some() {
        blend = blend.attachments(&attachments);
        rendering = rendering.color_attachment_formats(desc.color.as_slice());
    }
    let dynamic = vk::PipelineDynamicStateCreateInfo::default()
        .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertices)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(desc.layout)
        .push_next(&mut rendering);
    let pipelines = unsafe {
        device
            .raw
            .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
    };
    Ok(pipelines.map_err(|(_, error)| error)?[0])
}
