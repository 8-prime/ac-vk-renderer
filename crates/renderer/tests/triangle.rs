//! Draws offscreen on the native Vulkan driver, with the validation layer on.

use acvk_renderer::ash::vk;
use acvk_renderer::{Commands, Device, DeviceOptions, Image, ImageDesc, Memory, Triangle};

#[test]
fn triangle_turns_on_a_background_with_the_frame_number() {
    let options = DeviceOptions {
        validation: true,
        ..Default::default()
    };
    let device = Device::new(&options).expect("a Vulkan 1.3 device and the validation layer");
    let format = vk::Format::R8G8B8A8_UNORM;
    let extent = vk::Extent2D {
        width: 320,
        height: 200,
    };
    let image = Image::new(
        &device,
        &ImageDesc {
            format,
            extent,
            levels: 1,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            view_formats: &[],
            memory: Memory::Private,
        },
    )
    .unwrap();
    let triangle = Triangle::new(&device, format).unwrap();
    let mut commands = Commands::new(&device).unwrap();

    // 300 is two and a half turns, and needs the high byte of the frame number.
    for (frame, up, down) in [(0, true, false), (60, false, true), (300, false, true)] {
        commands
            .submit(|commands| triangle.record(commands, &image, frame, false))
            .unwrap();
        commands.wait().unwrap();
        let pixels = image.read().unwrap();
        let pixel = |x: usize, y: usize| {
            let at = (y * 320 + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        let background = Triangle::background(frame);
        assert_eq!(pixel(0, 0), background);
        assert_eq!(pixel(319, 199), background);
        // The red corner is 60 pixels from the centre, up at first and down after half a turn.
        assert_eq!(pixel(160, 45)[0] > 200, up, "frame {frame}");
        assert_eq!(pixel(160, 155)[0] > 200, down, "frame {frame}");
        let center = pixel(160, 100);
        assert!(center.iter().all(|c| c.abs_diff(85) < 4), "{center:?}");
    }

    drop((commands, triangle, image));
    let messages = device.validation_messages();
    assert!(messages.is_empty(), "{messages:#?}");
}
