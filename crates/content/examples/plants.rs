//! Draws trees in a row on a white field: `plants out/trees.png --species round,spruce --far 30`

use acvk_content::Result;
use acvk_content::plants::{Pictures, Species, tree};
use acvk_renderer::ash::vk;
use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{Camera, Lenses, Light, Material, Mesh, ModelData, Node, Vertex, Wind};
use acvk_renderer::{
    Commands, Device, DeviceOptions, Image, ImageDesc, Instance, Model, SceneRenderer,
};

fn ground() -> ModelData<'static> {
    const SIZE: f32 = 3000.0;
    let corner = |x: f32, z: f32| Vertex {
        position: Vec3::new(x, 0.0, z) * SIZE,
        normal: Vec3::Y,
        uv: Vec2::ZERO,
        tangent: Vec3::ZERO,
        sway: Default::default(),
    };
    ModelData {
        vertices: vec![
            corner(-1., -1.),
            corner(-1., 1.),
            corner(1., 1.),
            corner(1., -1.),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        meshes: vec![Mesh {
            hidden: false,
            node: 0,
            material: 0,
            first_index: 0,
            index_count: 6,
            first_vertex: 0,
            cast_shadows: false,
            distances: (0.0, f32::INFINITY),
            lods: Vec::new(),
        }],
        nodes: vec![Node {
            name: "ground".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![Material {
            color: 0.12,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let output = args.next().ok_or("no output file")?;
    let mut species = Species::ALL.to_vec();
    let (mut far, mut size, mut seeds, mut up) = (34.0_f32, (1600, 800), 1, 8.0);
    let (mut light, mut wind) = (Light::default(), Wind::default());
    light.sun_direction = Vec3::new(-0.5, 0.7, 0.6);
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--species" => {
                let all = value.split(',').map(Species::from_name);
                species = all.collect::<Option<_>>().ok_or("no such species")?;
            }
            "--far" => far = value.parse()?,
            "--up" => up = value.parse()?,
            "--seeds" => seeds = value.parse()?,
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("--size WIDTHxHEIGHT")?;
                size = (width.parse()?, height.parse()?);
            }
            "--sun" => {
                let parts: std::result::Result<Vec<f32>, _> =
                    value.split(',').map(str::parse).collect();
                light.sun_direction = Vec3::from_slice(&parts?);
            }
            "--time" => {
                wind = Wind {
                    velocity: Vec3::X * 6.0,
                    time: value.parse()?,
                }
            }
            _ => return Err(format!("unknown option {name}").into()),
        }
    }
    let device = Device::new(&DeviceOptions::default())?;
    let format = vk::Format::R8G8B8A8_UNORM;
    let extent = vk::Extent2D {
        width: size.0,
        height: size.1,
    };
    let mut renderer = SceneRenderer::new(&device, format, extent)?;
    renderer.set_wind(wind);
    let pictures = Pictures::load();
    let mut models = vec![Model::new(&renderer, &ground())?];
    let mut x = 0.0;
    let mut places = vec![Mat4::IDENTITY];
    for species in species {
        for seed in 0..seeds {
            let (data, height) = tree(species, seed, &pictures);
            println!(
                "{} {seed}: {} triangles of bark, {:?}, {} leaves",
                species.name(),
                data.triangles(),
                data.meshes[0]
                    .lods
                    .iter()
                    .map(|l| l.index_count / 3)
                    .collect::<Vec<_>>(),
                data.leaves.len()
            );
            models.push(Model::new(&renderer, &data)?);
            let wide = if matches!(species, Species::Slim | Species::Poplar) {
                0.22
            } else {
                0.5
            };
            x += wide * height;
            places.push(Mat4::from_translation(Vec3::X * x));
            x += wide * height;
        }
    }
    let transforms = [Mat4::IDENTITY];
    let instances: Vec<_> = models
        .iter()
        .zip(&places)
        .map(|(model, root)| Instance {
            model,
            root: *root,
            transforms: &transforms,
            fixed: true,
            lenses: Lenses::ALL,
            show: Default::default(),
        })
        .collect();
    let image = Image::new(
        &device,
        &ImageDesc {
            format,
            extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        },
    )?;
    let camera = Camera::look_at(
        Vec3::new(x / 2., 1.7, far),
        Vec3::new(x / 2., up, 0.),
        45_f32.to_radians(),
    );
    let mut commands = Commands::new(&device)?;
    let start = std::time::Instant::now();
    commands.submit(|c| renderer.record(c, &image, &camera, &light, &instances, false))?;
    commands.wait()?;
    println!(
        "rendered in {:?}\n{:?}",
        start.elapsed(),
        renderer.statistics()?
    );
    let mut encoder = png::Encoder::new(std::fs::File::create(&output)?, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(&image.read()?)?;
    Ok(())
}
