//! GPU devices registered by the same GGML backend used for transcription.

use super::DetectedGpu;
use std::ffi::CStr;
use whisper_rs::whisper_rs_sys as ggml;

pub(super) fn detected_gpus() -> Vec<DetectedGpu> {
    // Registry initialization calls ggml_backend_vk_reg, which catches Vulkan
    // initialization failures and omits the backend when no driver is present.
    // The direct whisper_rs::vulkan enumeration API does not catch that failure.
    // SAFETY: GGML owns these process-lifetime devices and descriptions. Indices
    // come from its registry count; memory outputs point to live usize values.
    unsafe {
        (0..ggml::ggml_backend_dev_count())
            .filter_map(|index| {
                let device = ggml::ggml_backend_dev_get(index);
                let device_type = ggml::ggml_backend_dev_type(device);
                if device_type != ggml::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU
                    && device_type != ggml::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU
                {
                    return None;
                }
                let description = ggml::ggml_backend_dev_description(device);
                if description.is_null() {
                    return None;
                }
                let (mut free, mut total) = (0, 0);
                ggml::ggml_backend_dev_memory(device, &mut free, &mut total);
                Some(DetectedGpu {
                    backend: super::GpuBackendType::compiled().to_string(),
                    name: CStr::from_ptr(description).to_string_lossy().into_owned(),
                    vram_mb: Some((total / (1024 * 1024)) as u64),
                })
            })
            .collect()
    }
}
