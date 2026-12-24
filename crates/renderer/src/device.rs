//! Instance, device and queue.

use std::ffi::{CStr, c_void};
use std::sync::{Arc, Mutex, PoisonError};

use ash::{ext, vk};

use crate::Result;

/// The adapter that another API uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub luid: [u8; 8],
    pub vendor: u32,
    pub device: u32,
}

#[derive(Clone, Copy, Default)]
pub struct DeviceOptions<'a> {
    /// Default: the first device.
    pub adapter: Option<Adapter>,
    /// Device extensions that must be there.
    pub extensions: &'a [&'a CStr],
    /// Turn on the validation layer and collect its messages.
    pub validation: bool,
}

type Messages = Mutex<Vec<String>>;

pub struct Device {
    _entry: ash::Entry,
    pub instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub raw: ash::Device,
    pub queue_family: u32,
    /// Block-compressed textures (BC1 to BC7).
    pub compressed_textures: bool,
    /// 0 if the device has no anisotropic filtering.
    pub max_anisotropy: f32,
    queue: Mutex<vk::Queue>,
    messenger: Option<(ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    messages: Arc<Messages>,
}

impl Device {
    pub fn new(options: &DeviceOptions) -> Result<Arc<Self>> {
        let entry = unsafe { ash::Entry::load()? };
        let application = vk::ApplicationInfo::default()
            .application_name(c"acvk")
            .api_version(vk::API_VERSION_1_3);
        let (layers, extensions): (&[_], &[_]) = if options.validation {
            (
                &[c"VK_LAYER_KHRONOS_validation".as_ptr()],
                &[ext::debug_utils::NAME.as_ptr()],
            )
        } else {
            (&[], &[])
        };
        let info = vk::InstanceCreateInfo::default()
            .application_info(&application)
            .enabled_layer_names(layers)
            .enabled_extension_names(extensions);
        let instance = unsafe { entry.create_instance(&info, None)? };

        let messages = Arc::new(Messages::default());
        let messenger = options.validation.then(|| {
            let debug = ext::debug_utils::Instance::new(&entry, &instance);
            let info = messenger_info(&messages);
            let messenger = unsafe { debug.create_debug_utils_messenger(&info, None) };
            messenger.map(|messenger| (debug, messenger))
        });

        let created = messenger
            .transpose()
            .map_err(Into::into)
            .and_then(|messenger| match create_device(&instance, options) {
                Ok(created) => Ok((messenger, created)),
                Err(error) => {
                    destroy_messenger(&messenger);
                    Err(error)
                }
            });
        let (messenger, (physical, queue_family, raw)) = match created {
            Ok(created) => created,
            Err(error) => {
                unsafe { instance.destroy_instance(None) };
                return Err(error);
            }
        };
        let features = unsafe { instance.get_physical_device_features(physical) };
        let limits = unsafe { instance.get_physical_device_properties(physical) }.limits;
        let queue = Mutex::new(unsafe { raw.get_device_queue(queue_family, 0) });
        Ok(Arc::new(Self {
            _entry: entry,
            instance,
            physical,
            raw,
            queue_family,
            compressed_textures: features.texture_compression_bc == vk::TRUE,
            max_anisotropy: if features.sampler_anisotropy == vk::TRUE {
                limits.max_sampler_anisotropy
            } else {
                0.0
            },
            queue,
            messenger,
            messages,
        }))
    }

    /// Lines for a log.
    pub fn description(&self) -> Vec<String> {
        let mut ids = vk::PhysicalDeviceIDProperties::default();
        let mut driver = vk::PhysicalDeviceDriverProperties::default();
        let mut properties = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut ids)
            .push_next(&mut driver);
        unsafe {
            self.instance
                .get_physical_device_properties2(self.physical, &mut properties);
        }
        let properties = properties.properties;
        let version = properties.api_version;
        let luid = if ids.device_luid_valid == vk::TRUE {
            hex(&ids.device_luid)
        } else {
            "none".into()
        };
        let extensions = extension_names(&self.instance, self.physical).unwrap_or_default();
        let has = |name: &str| {
            if extensions.iter().any(|e| e == name) {
                "yes"
            } else {
                "no"
            }
        };
        vec![
            format!(
                "{}, Vulkan {}.{}.{}, id {:04x}:{:04x}, luid {luid}",
                text(properties.device_name_as_c_str()),
                vk::api_version_major(version),
                vk::api_version_minor(version),
                vk::api_version_patch(version),
                properties.vendor_id,
                properties.device_id,
            ),
            format!(
                "driver {} {}",
                text(driver.driver_name_as_c_str()),
                text(driver.driver_info_as_c_str()),
            ),
            format!(
                "external memory win32: {}, external semaphore win32: {}, keyed mutex: {}, \
                 ray tracing pipeline: {}, ray query: {}",
                has("VK_KHR_external_memory_win32"),
                has("VK_KHR_external_semaphore_win32"),
                has("VK_KHR_win32_keyed_mutex"),
                has("VK_KHR_ray_tracing_pipeline"),
                has("VK_KHR_ray_query"),
            ),
        ]
    }

    /// Warnings and errors from the validation layer so far.
    pub fn validation_messages(&self) -> Vec<String> {
        let messages = self.messages.lock();
        messages.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn submit(&self, info: &vk::SubmitInfo2, fence: vk::Fence) -> Result<()> {
        let queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        unsafe { self.raw.queue_submit2(*queue, &[*info], fence)? };
        Ok(())
    }

    pub(crate) fn wait_idle(&self) -> Result<()> {
        // No other thread may use the queue meanwhile.
        let _queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        unsafe { self.raw.device_wait_idle()? };
        Ok(())
    }

    pub(crate) fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> Result<u32> {
        let memory = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical)
        };
        let types = memory.memory_types_as_slice();
        types
            .iter()
            .enumerate()
            .position(|(i, t)| bits & (1 << i) != 0 && t.property_flags.contains(flags))
            .map(|i| i as u32)
            .ok_or_else(|| format!("no memory type with {flags:?}").into())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = self.raw.device_wait_idle();
            self.raw.destroy_device(None);
            destroy_messenger(&self.messenger);
            self.instance.destroy_instance(None);
        }
    }
}

fn create_device(
    instance: &ash::Instance,
    options: &DeviceOptions,
) -> Result<(vk::PhysicalDevice, u32, ash::Device)> {
    let physical = find_adapter(instance, options.adapter)?;
    let version = unsafe { instance.get_physical_device_properties(physical) }.api_version;
    if version < vk::API_VERSION_1_3 {
        return Err("the device does not support Vulkan 1.3".into());
    }
    let available = extension_names(instance, physical)?;
    for name in options.extensions {
        if !available.iter().any(|e| e.as_bytes() == name.to_bytes()) {
            return Err(format!("the device lacks {}", name.to_string_lossy()).into());
        }
    }
    let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    let family = families
        .iter()
        .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        .ok_or("the device has no graphics queue")? as u32;

    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&[1.0])];
    let extensions: Vec<_> = options.extensions.iter().map(|e| e.as_ptr()).collect();
    // Vulkan 1.3 guarantees both features.
    let mut features = vk::PhysicalDeviceVulkan13Features::default()
        .dynamic_rendering(true)
        .synchronization2(true);
    // Optional ones that we use where they exist.
    let available = unsafe { instance.get_physical_device_features(physical) };
    let optional = vk::PhysicalDeviceFeatures {
        texture_compression_bc: available.texture_compression_bc,
        sampler_anisotropy: available.sampler_anisotropy,
        ..Default::default()
    };
    let info = vk::DeviceCreateInfo::default()
        .enabled_features(&optional)
        .queue_create_infos(&queues)
        .enabled_extension_names(&extensions)
        .push_next(&mut features);
    let device = unsafe { instance.create_device(physical, &info, None)? };
    Ok((physical, family, device))
}

fn find_adapter(instance: &ash::Instance, wanted: Option<Adapter>) -> Result<vk::PhysicalDevice> {
    let devices = unsafe { instance.enumerate_physical_devices()? };
    let Some(wanted) = wanted else {
        return Ok(*devices.first().ok_or("no Vulkan device")?);
    };
    let mut same_model = Vec::new();
    for device in devices {
        let mut ids = vk::PhysicalDeviceIDProperties::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut ids);
        unsafe { instance.get_physical_device_properties2(device, &mut properties) };
        let properties = properties.properties;
        if ids.device_luid_valid == vk::TRUE {
            if ids.device_luid == wanted.luid {
                return Ok(device);
            }
        } else if (properties.vendor_id, properties.device_id) == (wanted.vendor, wanted.device) {
            same_model.push(device);
        }
    }
    // Some drivers report no LUID. Then the model must be unambiguous.
    match same_model[..] {
        [device] => Ok(device),
        [] => Err(format!("no Vulkan device matches {wanted:x?}").into()),
        _ => Err(format!("several Vulkan devices match {wanted:x?}").into()),
    }
}

fn extension_names(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Result<Vec<String>> {
    let extensions = unsafe { instance.enumerate_device_extension_properties(physical)? };
    let names = extensions.iter().map(|e| text(e.extension_name_as_c_str()));
    Ok(names.collect())
}

fn text(name: std::result::Result<&CStr, std::ffi::FromBytesUntilNulError>) -> String {
    name.map_or_else(|_| "?".into(), |name| name.to_string_lossy().into_owned())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn messenger_info(messages: &Arc<Messages>) -> vk::DebugUtilsMessengerCreateInfoEXT<'static> {
    vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(
            vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
        )
        .message_type(vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION)
        .pfn_user_callback(Some(on_message))
        // `Device` keeps the list alive until the messenger is gone.
        .user_data(Arc::as_ptr(messages).cast_mut().cast())
}

fn destroy_messenger(messenger: &Option<(ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>) {
    if let Some((debug, messenger)) = messenger {
        unsafe { debug.destroy_debug_utils_messenger(*messenger, None) };
    }
}

unsafe extern "system" fn on_message(
    _severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _kind: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    messages: *mut c_void,
) -> vk::Bool32 {
    let (data, messages) = unsafe { (&*data, &*messages.cast::<Messages>()) };
    if let Some(message) = unsafe { data.message_as_c_str() } {
        let mut messages = messages.lock().unwrap_or_else(PoisonError::into_inner);
        messages.push(message.to_string_lossy().into_owned());
    }
    vk::FALSE
}
