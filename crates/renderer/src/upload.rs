//! Loads models and textures, also in other threads and while a renderer draws.

use std::sync::Arc;

use ash::vk;

use crate::buffer::Buffer;
use crate::scene::{ModelData, Texture};
use crate::storage::{Parts, Storage};
use crate::{Commands, Device, Image, ImageDesc, Model, Result};

/// Loads for one renderer. The clones are for other threads.
#[derive(Clone)]
pub struct Uploader {
    device: Arc<Device>,
    storage: Arc<Storage>,
}

/// A texture in GPU memory, which models may share. Must live until the GPU is done with frames that show it.
#[derive(Clone)]
pub struct SharedTexture(Arc<Placed>);

struct Placed {
    storage: Arc<Storage>,
    /// Only the texture.
    parts: Parts,
    _image: Image,
}

impl SharedTexture {
    pub(crate) fn place(&self) -> u32 {
        self.0.parts.textures.start
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        self.storage.free(&self.parts);
    }
}

impl Uploader {
    pub(crate) fn new(device: &Arc<Device>, storage: &Arc<Storage>) -> Self {
        Self {
            device: device.clone(),
            storage: storage.clone(),
        }
    }

    /// Waits until they are uploaded.
    pub fn textures(&self, textures: &[Texture]) -> Result<Vec<SharedTexture>> {
        let mut commands = Commands::new(&self.device)?;
        let images = upload_textures(&self.device, &mut commands, textures)?;
        let shared = images.into_iter().map(|image| {
            let place = self.storage.add_textures(std::slice::from_ref(&image))?;
            Ok(SharedTexture(Arc::new(Placed {
                storage: self.storage.clone(),
                parts: Parts {
                    textures: place,
                    ..Default::default()
                },
                _image: image,
            })))
        });
        shared.collect()
    }

    /// Waits until the model is uploaded. The materials' maps are places in a list with the textures in `data` and
    /// `more` after them.
    pub fn model(&self, data: &ModelData, more: &[SharedTexture]) -> Result<Model> {
        let textures = self.all_textures(data, more)?;
        Model::upload(&self.storage, data, &textures)
    }

    /// A model with the geometry of another one, but with the materials and textures of `data`. That must be the
    /// same model apart from those. Its geometry is not looked at.
    pub fn painted(
        &self,
        model: &Model,
        data: &ModelData,
        more: &[SharedTexture],
    ) -> Result<Model> {
        model.paint(data, &self.all_textures(data, more)?)
    }

    fn all_textures(&self, data: &ModelData, more: &[SharedTexture]) -> Result<Vec<SharedTexture>> {
        let mut textures = self.textures(&data.textures)?;
        textures.extend_from_slice(more);
        Ok(textures)
    }
}

/// Uploads them in parts, so that frames that are drawn meanwhile do not wait for long.
pub(crate) fn upload_textures(
    device: &Arc<Device>,
    commands: &mut Commands,
    textures: &[Texture],
) -> Result<Vec<Image>> {
    /// In bytes.
    const PART: usize = 16 << 20;
    let mut descs = Vec::with_capacity(textures.len());
    for texture in textures {
        check(texture)?;
        descs.push(ImageDesc {
            format: texture.view_format(),
            extent: vk::Extent2D {
                width: texture.width,
                height: texture.height,
            },
            levels: texture.levels.len() as u32,
            usage: vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        });
    }
    let images = Image::in_blocks(device, &descs)?;
    let mut rest = images.iter().zip(textures).peekable();
    while rest.peek().is_some() {
        let mut data = Vec::new();
        let mut copies = Vec::new();
        while let Some((image, texture)) = rest.next_if(|_| data.len() < PART) {
            copies.push((image, regions(texture, &mut data)));
        }
        let staging = Buffer::staging(device, &data)?;
        commands.submit(|commands| {
            for (image, regions) in &copies {
                copy(device, commands, &staging, image, regions);
            }
            Ok(())
        })?;
        commands.wait()?;
    }
    Ok(images)
}

fn check(texture: &Texture) -> Result<()> {
    let Texture {
        format,
        width,
        height,
        ref levels,
        ..
    } = *texture;
    for (level, bytes) in levels.iter().enumerate() {
        let (width, height) = ((width >> level).max(1), (height >> level).max(1));
        if Texture::level_size(format, width, height) != Some(bytes.len()) {
            return Err(format!("wrong size of level {level} of a {format:?} texture").into());
        }
    }
    let largest = width.max(height).checked_ilog2();
    if largest.is_none_or(|l| levels.is_empty() || levels.len() as u32 > l + 1) {
        return Err(format!("{width}x{height} texture with {} levels", levels.len()).into());
    }
    Ok(())
}

/// Appends the levels to `data`, and says where they go.
fn regions(texture: &Texture, data: &mut Vec<u8>) -> Vec<vk::BufferImageCopy> {
    // A multiple of the size of any block, which offsets need.
    data.resize(data.len().next_multiple_of(16), 0);
    let regions = (0..).zip(&texture.levels).map(|(level, bytes)| {
        let offset = data.len() as u64;
        data.extend_from_slice(bytes);
        vk::BufferImageCopy::default()
            // All sizes are multiples of a block, so the offset is aligned.
            .buffer_offset(offset)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: level,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width: (texture.width >> level).max(1),
                height: (texture.height >> level).max(1),
                depth: 1,
            })
    });
    regions.collect()
}

fn copy(
    device: &Device,
    commands: vk::CommandBuffer,
    staging: &Buffer,
    image: &Image,
    regions: &[vk::BufferImageCopy],
) {
    let layout = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    image.barrier(
        commands,
        vk::ImageMemoryBarrier2::default()
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .new_layout(layout),
    );
    let (from, to) = (staging.raw, image.raw);
    let raw = &device.raw;
    unsafe { raw.cmd_copy_buffer_to_image(commands, from, to, layout, regions) };
    image.barrier(
        commands,
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
            .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
            .old_layout(layout)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
    );
}
