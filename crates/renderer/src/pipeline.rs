//! Creates compute pipelines, and graphics pipelines for dynamic rendering. Viewport and scissor are
//! always dynamic.

use std::io::Cursor;
use std::sync::Arc;

use ash::vk;

use crate::device::Owned;
use crate::{Device, Result};

/// The default is a pass with one sample, and without vertex buffers, culling, depth or blending.
#[derive(Clone, Copy, Default)]
pub(crate) struct PipelineDesc<'a> {
    pub layout: vk::PipelineLayout,
    /// SPIR-V.
    pub vertex: &'a [u8],
    pub fragment: Option<&'a [u8]>,
    /// The specialization constants of both shaders, by their number.
    pub constants: [bool; 4],
    pub bindings: &'a [vk::VertexInputBindingDescription],
    pub attributes: &'a [vk::VertexInputAttributeDescription],
    /// Back faces are those that are clockwise on the screen.
    pub cull_back: bool,
    pub color: Option<vk::Format>,
    /// A second target.
    pub more_color: Option<vk::Format>,
    pub depth: Option<Depth>,
    /// The colour is already multiplied with its alpha.
    pub alpha_blend: bool,
    /// Per pixel. 0 is taken as 1.
    pub samples: u32,
    /// The colour's alpha is the share of samples that are drawn.
    pub alpha_to_coverage: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Depth {
    pub format: vk::Format,
    pub compare: vk::CompareOp,
    pub write: bool,
    /// Constant and slope-scaled bias.
    pub bias: (f32, f32),
}

pub(crate) fn pipeline(device: &Arc<Device>, desc: &PipelineDesc) -> Result<Owned<vk::Pipeline>> {
    let vertex = shader(device, desc.vertex)?;
    let fragment = desc.fragment.map(|code| shader(device, code)).transpose()?;
    let pipeline = create(device, desc, *vertex, fragment.as_deref().copied())?;
    Ok(owned(device, pipeline))
}

pub(crate) fn compute_pipeline(
    device: &Arc<Device>,
    layout: vk::PipelineLayout,
    code: &[u8],
    constants: [bool; 3],
) -> Result<Owned<vk::Pipeline>> {
    let [a, b, c] = constants;
    let module = shader(device, code)?;
    let (values, entries) = specialization(device, [a, b, c, false]);
    let constants = vk::SpecializationInfo::default()
        .map_entries(&entries)
        .data(&values);
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(*module)
        .name(c"main")
        .specialization_info(&constants);
    let info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(layout);
    let cache = vk::PipelineCache::null();
    let pipelines = unsafe { device.raw.create_compute_pipelines(cache, &[info], None) };
    Ok(owned(device, pipelines.map_err(|(_, error)| error)?[0]))
}

pub(crate) fn pipeline_layout(
    device: &Arc<Device>,
    sets: &[vk::DescriptorSetLayout],
    constants: &[vk::PushConstantRange],
) -> Result<Owned<vk::PipelineLayout>> {
    let info = vk::PipelineLayoutCreateInfo::default()
        .set_layouts(sets)
        .push_constant_ranges(constants);
    let layout = unsafe { device.raw.create_pipeline_layout(&info, None)? };
    Ok(Owned::new(device, layout, |device, layout| unsafe {
        device.destroy_pipeline_layout(layout, None);
    }))
}

fn owned(device: &Arc<Device>, pipeline: vk::Pipeline) -> Owned<vk::Pipeline> {
    Owned::new(device, pipeline, |device, pipeline| unsafe {
        device.destroy_pipeline(pipeline, None);
    })
}

fn shader(device: &Arc<Device>, spirv: &[u8]) -> Result<Owned<vk::ShaderModule>> {
    let code = ash::util::read_spv(&mut Cursor::new(spirv))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    let module = unsafe { device.raw.create_shader_module(&info, None)? };
    Ok(Owned::new(device, module, |device, module| unsafe {
        device.destroy_shader_module(module, None);
    }))
}

/// The last one, number 4, says whether this is lavapipe or another driver that runs on the CPU.
fn specialization(
    device: &Device,
    [a, b, c, d]: [bool; 4],
) -> (Vec<u8>, [vk::SpecializationMapEntry; 5]) {
    let constants = [a, b, c, d, device.is_software];
    let values = constants.map(|value| u32::from(value).to_ne_bytes());
    let entries = [0, 1, 2, 3, 4].map(|id| vk::SpecializationMapEntry {
        constant_id: id,
        offset: id * 4,
        size: 4,
    });
    (values.concat(), entries)
}

fn create(
    device: &Device,
    desc: &PipelineDesc,
    vertex: vk::ShaderModule,
    fragment: Option<vk::ShaderModule>,
) -> Result<vk::Pipeline> {
    let (values, entries) = specialization(device, desc.constants);
    let constants = vk::SpecializationInfo::default()
        .map_entries(&entries)
        .data(&values);
    let stage = |stage, module| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    };
    let first = stage(vk::ShaderStageFlags::VERTEX, vertex);
    let mut stages = vec![first.specialization_info(&constants)];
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
        .rasterization_samples(vk::SampleCountFlags::from_raw(desc.samples.max(1)))
        .alpha_to_coverage_enable(desc.alpha_to_coverage);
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
    let attachment = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(desc.alpha_blend)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_write_mask(rgb);
    let formats: Vec<_> = desc.color.into_iter().chain(desc.more_color).collect();
    let mut attachments = vec![attachment; formats.len()];
    if formats.len() > 1 {
        // A second target is no colour and needs all channels. Both must have the same mask, and with two of them,
        // nobody reads the first one's alpha.
        attachments.fill(attachment.color_write_mask(vk::ColorComponentFlags::RGBA));
    }
    let mut blend = vk::PipelineColorBlendStateCreateInfo::default();
    if desc.color.is_some() {
        blend = blend.attachments(&attachments);
        rendering = rendering.color_attachment_formats(&formats);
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
