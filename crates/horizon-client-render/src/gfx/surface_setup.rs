//! Setting the window surface up on an adapter during the device search (`open_backend`):
//! an adapter that can't present to the window gives way to another of its backend
//! (#13493).
use super::{
    Renderer, check_layers, cull, describe_adapter, is_software, oit, pack_timing, startup_step,
    surface_format, timing,
};
// Mesh shader capability negotiation on request (spec #17243 step 1).
#[path = "mesh_autotune.rs"]
pub(super) mod mesh_autotune;
#[path = "mesh_shader.rs"]
pub(super) mod mesh_shader;
use std::sync::Arc;
use winit::window::Window;

/// Video memory the allocator shares out in blocks of 4-16 MiB (Vulkan and DirectX 12); a
/// buffer or texture larger than a block gets a block of exactly its size, which is freed
/// with it. With blocks of 8-64 MiB (`MemoryHints::MemoryUsage`) the size grew with each
/// block opened, and the few small buffers that live all session (section tests, clouds,
/// the staging belt) each kept a 32 or 64 MiB block from being freed: some 140 of 540 MB
/// reserved were empty in a loaded world at render distance 12 (#15723).
pub(super) const MEMORY_HINTS: wgpu::MemoryHints = wgpu::MemoryHints::Manual {
    suballocated_device_memory_block_size: 4 << 20..16 << 20,
};

/// Sets the window surface up on `device`: the swapchain format (`surface_format`), the
/// copies screenshots and frame generation make, Mailbox when the surface offers it
/// (`keep_mode`, a replaced renderer's mode, first), and how many frames the swapchain may
/// hold ahead (`direct_scanout`, a Wayland window: `output_apply::frame_latency`). `caps`
/// are the surface's capabilities on `adapter`. Errs, instead of wgpu's panic, when the surface can't be configured on
/// this device: a hybrid laptop's discrete GPU under Wayland accepts the surface in
/// `request_adapter` and fails only here (#13493).
pub(super) fn set_up_surface(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    device_lost: &std::sync::atomic::AtomicBool,
    caps: wgpu::SurfaceCapabilities,
    size: winit::dpi::PhysicalSize<u32>,
    keep_mode: Option<wgpu::PresentMode>,
    direct_scanout: bool,
    log_step: bool,
) -> std::result::Result<(wgpu::SurfaceConfiguration, wgpu::SurfaceCapabilities), String> {
    let max_side = device.limits().max_texture_dimension_2d;
    let mut config = surface
        .get_default_config(
            adapter,
            size.width.clamp(1, max_side),
            size.height.clamp(1, max_side),
        )
        .ok_or("surface has no supported configuration")?;
    #[cfg(target_os = "android")]
    if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
    }
    config.format = surface_format(&caps.formats, config.format);
    let supports_view_formats = adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::VIEW_FORMATS);
    config.view_formats = if supports_view_formats {
        vec![config.format.remove_srgb_suffix()]
    } else {
        Vec::new()
    };
    // Screenshots copy the presented frame back from the swapchain, frame
    // generation's present thread copies its frames in.
    if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
        config.usage |= wgpu::TextureUsages::COPY_SRC;
    }
    if caps.usages.contains(wgpu::TextureUsages::COPY_DST) {
        config.usage |= wgpu::TextureUsages::COPY_DST;
    }
    // Never configure a mode the surface does not offer: on a surface
    // with neither Mailbox nor Fifo that forced Fifo and failed the setup
    // on this adapter (#21436).
    config.present_mode = keep_mode
        .filter(|mode| caps.present_modes.contains(mode))
        .or_else(|| {
            [
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Fifo,
                wgpu::PresentMode::Immediate,
            ]
            .into_iter()
            .find(|mode| caps.present_modes.contains(mode))
        })
        .or_else(|| caps.present_modes.first().copied())
        .unwrap_or(wgpu::PresentMode::Fifo);
    config.desired_maximum_frame_latency =
        super::output_apply::frame_latency(config.present_mode, direct_scanout);
    if log_step {
        log_configured(&config, Some("device ready; "));
    }
    if let Err(e) = Renderer::configure(device, surface, &config, None, direct_scanout, device_lost)
    {
        #[cfg(target_os = "android")]
        log::warn!("Horizon renderer: initial Android surface configure failed ({e}); will retry on resize");
        #[cfg(not(target_os = "android"))]
        return Err(e);
    }
    Ok((config, caps))
}
/// The swapchain's size, format and present mode as last logged.
static LOGGED: std::sync::Mutex<Option<(u32, u32, wgpu::TextureFormat, wgpu::PresentMode)>> =
    std::sync::Mutex::new(None);
/// Logs the window surface's size, format and present mode: at the start (`start` leads the
/// line, flushed as a startup step), and once after each configuration that changed one of
/// them (fullscreen and back, a resize, VSync, HDR output): the start line alone left a
/// reconfigured swapchain's present mode unknown.
pub(super) fn log_configured(config: &wgpu::SurfaceConfiguration, start: Option<&str>) {
    let key = (
        config.width,
        config.height,
        config.format,
        config.present_mode,
    );
    let changed = LOGGED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .replace(key)
        != Some(key);
    if start.is_none() && !changed {
        return;
    }
    let line = format!(
        "configuring the surface ({}x{} {:?}, {:?}, {} frames ahead)",
        config.width,
        config.height,
        config.format,
        config.present_mode,
        config.desired_maximum_frame_latency
    );
    match start {
        Some(lead) => startup_step(format_args!("{lead}{line}")),
        None => log::info!("Horizon renderer: {line}"),
    }
}
/// What `pick_adapter` knows of one of a backend's adapters.
#[derive(Clone, Copy, Debug)]
pub(super) struct AdapterChoice {
    pub(super) kind: wgpu::DeviceType,
    /// The window surface offers it formats (`Surface::get_capabilities`).
    pub(super) presents: bool,
    /// Already tried, and it could not present.
    pub(super) tried: bool,
}
/// The adapter to try after one that could not present to the window: one not tried yet
/// that the surface offers formats on, a software one only when `allow_cpu`, ranked as
/// `request_adapter` ranks for `HighPerformance` (discrete, integrated, other, virtual,
/// CPU), the first listed among equals. A hybrid laptop's integrated GPU drives the
/// Wayland compositor and presents when its discrete GPU can't (#13493).
pub(super) fn pick_adapter(adapters: &[AdapterChoice], allow_cpu: bool) -> Option<usize> {
    let rank = |kind| match kind {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::Other => 2,
        wgpu::DeviceType::VirtualGpu => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    adapters
        .iter()
        .enumerate()
        .filter(|(_, a)| a.presents && !a.tried && (allow_cpu || !is_software(a.kind)))
        .min_by_key(|(_, a)| rank(a.kind))
        .map(|(i, _)| i)
}
/// Why an adapter gave no device: it can't present to the window, so another adapter of
/// the backend may, or another failure.
pub(super) enum AdapterFailure {
    NoFormat,
    CannotPresent(String),
    Failed(String),
}
/// A device opened on one adapter, with the window surface set up on it.
pub(super) struct Adapted {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) device_lost: Arc<std::sync::atomic::AtomicBool>,
    pub(super) configured: Option<(wgpu::SurfaceConfiguration, wgpu::SurfaceCapabilities)>,
}
/// What the device has to offer from its creation: the sprite arrays' `layers`, and ray queries
/// (`rays`) when the Ray Tracing setting, `HORIZON_RAY_TRACING` and the pack picked at startup
/// want them (`rt::query::wanted`).
#[derive(Clone, Copy, Debug)]
pub(super) struct DeviceNeeds {
    pub(super) layers: u32,
    pub(super) rays: bool,
    pub(super) rays_forced: bool,
    pub(super) mesh_pipeline: crate::graphics::TerrainPipelineMode,
}
impl DeviceNeeds {
    /// Whether the device will be asked for a Shader Model 6.5 feature: ray queries (`rays`) or
    /// mesh shaders (`HORIZON_MESH_SHADER` / `Graphics::terrain_pipeline`). On DirectX 12, FXC
    /// can't compile those; DXC can.
    pub(super) fn shader_model_6_5(self) -> bool {
        self.rays || mesh_shader::switch_with(self.mesh_pipeline) != mesh_shader::Switch::Off
    }
}
impl super::output::FrameRequest {
    /// What a device opened for this request, under the `ray_tracing` and `terrain_pipeline`
    /// settings, with `layers` sprite layers needs.
    pub(super) fn needs(
        self,
        layers: u32,
        ray_tracing: crate::graphics::RayTracingMode,
        mesh_pipeline: crate::graphics::TerrainPipelineMode,
    ) -> DeviceNeeds {
        let sw = super::rt::query::switch_with(ray_tracing);
        DeviceNeeds {
            layers,
            rays: super::rt::query::wanted(sw, self.ray_tracing),
            rays_forced: sw == super::rt::query::Switch::On,
            mesh_pipeline,
        }
    }
}
/// Opens a device on `adapter` and configures the window's `surface` on it (none
/// offscreen). An adapter the surface offers no format on fails before its device opens.
pub(super) async fn open_adapter(
    name: &str,
    window: &Arc<Window>,
    surface: Option<&wgpu::Surface<'static>>,
    adapter: &wgpu::Adapter,
    needs: DeviceNeeds,
) -> std::result::Result<Adapted, AdapterFailure> {
    let caps = surface.map(|surface| surface.get_capabilities(adapter));
    if caps.as_ref().is_some_and(|caps| caps.formats.is_empty()) {
        return Err(AdapterFailure::NoFormat);
    }
    describe_adapter(adapter);
    let info = adapter.get_info();
    #[cfg(target_os = "android")]
    if info.backend == wgpu::Backend::Vulkan && is_powervr_adapter(&info.name, info.vendor, &info.driver) {
        return Err(AdapterFailure::Failed(format!(
            "{name}: PowerVR/IMG Vulkan driver ({}) is unstable on Android; falling back to OpenGL ES",
            info.name
        )));
    }
    let limits = adapter.limits();
    if let Err(e) = check_layers(adapter, needs.layers) {
        return Err(AdapterFailure::Failed(format!("{name}: {e}")));
    }
    let mobile = cfg!(target_os = "android");
    let compatibility = crate::android_runtime::compatibility();
    let gl = info.backend == wgpu::Backend::Gl;
    let conservative_mobile =
        mobile && is_conservative_mobile_adapter(&info.name, info.vendor, &info.driver);
    let use_compat_profile = compatibility || conservative_mobile || (mobile && gl);
    // Mappable primary buffers: section pages that no longer fit in
    // video memory go to system memory. Shader packs' 16-bit normalized buffers (render
    // targets with the adapter's own format features) and R11F_G11F_B10F: a float
    // stand-in neither clamps nor drops NaN. Subgroups: shader packs' compute programs
    // (`MC_GL_KHR_shader_subgroup_*`); storage buffers in vertex shaders, clearing and
    // atomics on images: their buffers and images. Filtering 32-bit float textures: shader
    // packs' RGBA32F buffers, which GL filters and mipmaps. Atomics on floats: native packs'
    // `atomic<f32>` buffers. Count draws: GPU culling's (`gpu_culling`).
    let features = if use_compat_profile {
        wgpu::Features::empty()
    } else if mobile {
        timing::GpuTimer::features(adapter)
            | oit::features(adapter)
            | cull::Cull::features(adapter)
            | (adapter.features()
                & (wgpu::Features::INDIRECT_FIRST_INSTANCE
                    | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
                    | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
                    | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                    | wgpu::Features::RG11B10UFLOAT_RENDERABLE
                    | wgpu::Features::SUBGROUP
                    | wgpu::Features::VERTEX_WRITABLE_STORAGE
                    | wgpu::Features::CLEAR_TEXTURE
                    | wgpu::Features::TEXTURE_ATOMIC
                    | wgpu::Features::PIPELINE_CACHE))
    } else {
        timing::GpuTimer::features(adapter)
            | pack_timing::PassTiming::features(adapter)
            | cull::Cull::features(adapter)
            | oit::features(adapter)
            | super::rt::query::features(adapter, needs.rays, needs.rays_forced)
            | mesh_shader::features_for(adapter, needs.mesh_pipeline)
            | (adapter.features()
                & (wgpu::Features::INDIRECT_FIRST_INSTANCE
                    | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
                    | wgpu::Features::MAPPABLE_PRIMARY_BUFFERS
                    | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
                    | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                    | wgpu::Features::RG11B10UFLOAT_RENDERABLE
                    | wgpu::Features::SUBGROUP
                    | wgpu::Features::VERTEX_WRITABLE_STORAGE
                    | wgpu::Features::CLEAR_TEXTURE
                    | wgpu::Features::TEXTURE_ATOMIC
                    | wgpu::Features::FLOAT32_FILTERABLE
                    | wgpu::Features::SHADER_FLOAT32_ATOMIC
                    | wgpu::Features::PIPELINE_CACHE))
    };
    let required_limits = if use_compat_profile {
        mobile_compat_limits(&limits, gl)
    } else {
        limits.clone()
    };
    let driver = format!("{} {}", info.driver, info.driver_info);
    startup_step(format_args!(
        "requesting the device (driver {}, compat={use_compat_profile}) with features [{features}] \
         and limits (buffers up to {} bytes, storage bindings up to {} bytes, {} texture layers)",
        match driver.trim() {
            "" => "unnamed",
            driver => driver,
        },
        required_limits.max_buffer_size,
        required_limits.max_storage_buffer_binding_size,
        required_limits.max_texture_array_layers,
    ));
    let desc = wgpu::DeviceDescriptor {
        label: Some(if use_compat_profile {
            "Horizon device (compat)"
        } else {
            "Horizon device"
        }),
        required_features: features,
        required_limits,
        memory_hints: if mobile && use_compat_profile {
            wgpu::MemoryHints::MemoryUsage
        } else {
            MEMORY_HINTS
        },
        experimental_features: mesh_shader::experimental(features),
        ..Default::default()
    };
    #[cfg(not(target_vendor = "apple"))]
    let opened = match info.backend {
        wgpu::Backend::Vulkan if !(mobile && use_compat_profile) => {
            let extra = crate::render_slots::vulkan_device::collect_once().device_extensions();
            horizon_hdr::vulkan_interop::open_vulkan_device_with_extensions(adapter, &desc, extra)
        }
        _ => None,
    };
    #[cfg(target_vendor = "apple")]
    let opened = None;
    let opened = match opened {
        Some(opened) => opened,
        None => adapter.request_device(&desc).await,
    };
    let opened = match opened {
        Ok(ok) => Ok(ok),
        Err(first_err) if mobile && !use_compat_profile => {
            log::warn!(
                "Horizon renderer: {name} device open failed ({first_err}); retrying in compatibility mode"
            );
            let compat_desc = wgpu::DeviceDescriptor {
                label: Some("Horizon device (compat)"),
                required_features: wgpu::Features::empty(),
                required_limits: mobile_compat_limits(&limits, gl),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..Default::default()
            };
            adapter
                .request_device(&compat_desc)
                .await
                .map_err(|_| first_err)
        }
        Err(e) => Err(e),
    };
    let (device, queue) = match opened {
        Ok(opened) => opened,
        Err(e) => return Err(AdapterFailure::Failed(format!("{name} device: {e}"))),
    };
    #[cfg(target_os = "android")]
    crate::android_runtime::configure_atlas_limit(device.limits().max_texture_dimension_2d);
    if info.backend == wgpu::Backend::Vulkan {
        horizon_hdr::vulkan_interop::record_granted_from_device(&device);
    }
    let device_lost = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let lost = device_lost.clone();
    let driver = super::output::window_driver(&info);
    device.set_device_lost_callback(move |reason, message| {
        device_loss(&lost, &driver, reason, &message);
    });
    let configured = match (surface, caps) {
        (Some(surface), Some(caps)) => Some(
            set_up_surface(
                surface,
                adapter,
                &device,
                &device_lost,
                caps,
                window.inner_size(),
                None,
                super::window_on_wayland(window),
                true,
            )
            .map_err(AdapterFailure::CannotPresent)?,
        ),
        _ => None,
    };
    Ok(Adapted {
        device,
        queue,
        device_lost,
        configured,
    })
}

fn device_loss(
    lost: &std::sync::atomic::AtomicBool,
    driver: &str,
    reason: wgpu::DeviceLostReason,
    message: &str,
) {
    // A device destroyed on purpose was not lost.
    if reason == wgpu::DeviceLostReason::Destroyed {
        return;
    }
    crate::crash::record_device_loss(driver, reason, message);
    log::warn!("Horizon renderer: the graphics device was lost ({reason:?}: {message})");
    lost.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Logs a sprite split below the CPU's (the GPU's limit), and warns when Metal's arrays grew
/// past 512 layers (#12155), so a big pack's texture-corruption report ties to it (#8471).
pub(super) fn log_sprite_split(info: &wgpu::AdapterInfo, split: u32, layers: u32) {
    if info.backend == wgpu::Backend::Metal && split > 512 {
        log::warn!(
            "Horizon: {split}-layer Metal sprite arrays for {layers} on {}",
            info.name
        );
    } else if split < super::sprite_split() {
        log::info!("Horizon: {split} block textures per array (the GPU's limit)");
    }
}

/// PowerVR/Imagination Vulkan drivers on Android frequently crash natively during swapchain
/// or pipeline initialization; skip Vulkan so OpenGL ES 3.0 is used instead.
#[cfg(target_os = "android")]
pub(crate) fn is_powervr_adapter(name: &str, vendor: u32, driver: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let driver = driver.to_ascii_lowercase();
    vendor == 0x1010
        || name.contains("powervr")
        || name.contains("imagination")
        || name.starts_with("img ")
        || name.contains("bxm")
        || name.contains("axm")
        || name.contains("cxt")
        || name.contains("dxt")
        || name.contains("a-series")
        || name.contains("b-series")
        || name.contains("c-series")
        || name.contains("d-series")
        || name.contains("rogue")
        || name.contains("ge8")
        || name.contains("ge9")
        || name.contains("gm8")
        || name.contains("gm9")
        || name.contains("gx6")
        || name.contains("gt7")
        || driver.contains("powervr")
        || driver.contains("imgtec")
        || driver.contains("imagination")
        || driver.starts_with("img ")
        || driver.contains("pvr")
}

/// Legacy mobile GPUs that need conservative feature/limit clamping.
pub(crate) fn is_conservative_mobile_adapter(name: &str, vendor: u32, driver: &str) -> bool {
    #[cfg(target_os = "android")]
    if is_powervr_adapter(name, vendor, driver) {
        return true;
    }
    let _ = vendor;
    let name = name.to_ascii_lowercase();
    let driver = driver.to_ascii_lowercase();
    name.contains("mali-t")
        || name.contains("mali-400")
        || name.contains("mali-450")
        || name.contains("unisoc")
        || name.contains("spreadtrum")
        || driver.contains("unisoc")
        || driver.contains("spreadtrum")
        || driver.contains("sprd")
}

/// Clamps adapter limits safely for mobile compatibility / GLES 3.0 fallback without
/// requesting unsupported extensions or exceeding vendor limits.
pub(crate) fn mobile_compat_limits(adapter_limits: &wgpu::Limits, gl: bool) -> wgpu::Limits {
    let base = if gl {
        wgpu::Limits::downlevel_webgl2_defaults()
    } else {
        wgpu::Limits::downlevel_defaults()
    };
    let mut out = base.clone();
    out.max_texture_dimension_1d = adapter_limits.max_texture_dimension_1d;
    out.max_texture_dimension_2d = adapter_limits.max_texture_dimension_2d;
    out.max_texture_dimension_3d = adapter_limits.max_texture_dimension_3d;
    out.max_texture_array_layers = adapter_limits
        .max_texture_array_layers
        .min(super::sprite_split());
    out.max_bind_groups = base.max_bind_groups.min(adapter_limits.max_bind_groups);
    out.max_bind_groups_plus_vertex_buffers = base
        .max_bind_groups_plus_vertex_buffers
        .min(adapter_limits.max_bind_groups_plus_vertex_buffers);
    out.max_bindings_per_bind_group = base
        .max_bindings_per_bind_group
        .min(adapter_limits.max_bindings_per_bind_group);
    out.max_dynamic_uniform_buffers_per_pipeline_layout = base
        .max_dynamic_uniform_buffers_per_pipeline_layout
        .min(adapter_limits.max_dynamic_uniform_buffers_per_pipeline_layout);
    out.max_dynamic_storage_buffers_per_pipeline_layout = base
        .max_dynamic_storage_buffers_per_pipeline_layout
        .min(adapter_limits.max_dynamic_storage_buffers_per_pipeline_layout);
    out.max_sampled_textures_per_shader_stage = if gl {
        base.max_sampled_textures_per_shader_stage
            .min(adapter_limits.max_sampled_textures_per_shader_stage)
    } else {
        base.max_sampled_textures_per_shader_stage
            .max(32)
            .min(adapter_limits.max_sampled_textures_per_shader_stage)
    };
    out.max_samplers_per_shader_stage = base
        .max_samplers_per_shader_stage
        .min(adapter_limits.max_samplers_per_shader_stage);
    out.max_storage_buffers_per_shader_stage = base
        .max_storage_buffers_per_shader_stage
        .min(adapter_limits.max_storage_buffers_per_shader_stage);
    out.max_storage_textures_per_shader_stage = base
        .max_storage_textures_per_shader_stage
        .min(adapter_limits.max_storage_textures_per_shader_stage);
    out.max_uniform_buffers_per_shader_stage = base
        .max_uniform_buffers_per_shader_stage
        .min(adapter_limits.max_uniform_buffers_per_shader_stage);
    out.max_uniform_buffer_binding_size = base
        .max_uniform_buffer_binding_size
        .min(adapter_limits.max_uniform_buffer_binding_size);
    out.max_storage_buffer_binding_size = base
        .max_storage_buffer_binding_size
        .min(adapter_limits.max_storage_buffer_binding_size);
    out.max_buffer_size = base.max_buffer_size.min(adapter_limits.max_buffer_size);
    out.max_vertex_buffers = base
        .max_vertex_buffers
        .min(adapter_limits.max_vertex_buffers);
    out.max_vertex_attributes = base
        .max_vertex_attributes
        .min(adapter_limits.max_vertex_attributes);
    out.max_vertex_buffer_array_stride = base
        .max_vertex_buffer_array_stride
        .min(adapter_limits.max_vertex_buffer_array_stride);
    out.max_inter_stage_shader_variables = base
        .max_inter_stage_shader_variables
        .min(adapter_limits.max_inter_stage_shader_variables);
    out.min_uniform_buffer_offset_alignment = base
        .min_uniform_buffer_offset_alignment
        .max(adapter_limits.min_uniform_buffer_offset_alignment);
    out.min_storage_buffer_offset_alignment = base
        .min_storage_buffer_offset_alignment
        .max(adapter_limits.min_storage_buffer_offset_alignment);
    out.max_color_attachments = base
        .max_color_attachments
        .min(adapter_limits.max_color_attachments);
    out.max_color_attachment_bytes_per_sample = base
        .max_color_attachment_bytes_per_sample
        .min(adapter_limits.max_color_attachment_bytes_per_sample);
    out.max_compute_workgroup_storage_size = base
        .max_compute_workgroup_storage_size
        .min(adapter_limits.max_compute_workgroup_storage_size);
    out.max_compute_invocations_per_workgroup = base
        .max_compute_invocations_per_workgroup
        .min(adapter_limits.max_compute_invocations_per_workgroup);
    out.max_compute_workgroup_size_x = base
        .max_compute_workgroup_size_x
        .min(adapter_limits.max_compute_workgroup_size_x);
    out.max_compute_workgroup_size_y = base
        .max_compute_workgroup_size_y
        .min(adapter_limits.max_compute_workgroup_size_y);
    out.max_compute_workgroup_size_z = base
        .max_compute_workgroup_size_z
        .min(adapter_limits.max_compute_workgroup_size_z);
    out.max_compute_workgroups_per_dimension = base
        .max_compute_workgroups_per_dimension
        .min(adapter_limits.max_compute_workgroups_per_dimension);
    out
}

#[cfg(test)]
mod tests {
    use super::{AdapterChoice, pick_adapter};

    #[test]
    fn crash_report_keeps_the_first_device_loss_across_recovery() {
        use wgpu::DeviceLostReason::{Destroyed, Unknown};
        let lost = std::sync::atomic::AtomicBool::new(false);
        super::device_loss(&lost, "Vulkan GPU", Unknown, "reset\nwhile drawing");
        super::device_loss(&lost, "Dx12 GPU", Unknown, "removed");
        super::device_loss(&lost, "Gl GPU", Destroyed, "shutdown");
        let details = crate::crash::system_details("client");
        // Recording a loss latches the first loss for the process lifetime; keep the
        // driver sanitization check in this same sequence rather than a competing test.
        super::device_loss(
            &lost,
            "Vulkan test GPU\nreport injection",
            Unknown,
            "driver message",
        );
        let sanitized_details = crate::crash::system_details("client");
        crate::crash::clear_detail("First graphics device loss");
        crate::crash::clear_detail("Latest graphics device loss");
        assert!(
            details
                .iter()
                .any(|(key, value)| key == "First graphics device loss"
                    && value.contains("Vulkan GPU")
                    && value.contains("Unknown: reset while drawing"))
        );
        assert!(
            details
                .iter()
                .any(|(key, value)| key == "Latest graphics device loss"
                    && value.contains("Dx12 GPU")
                    && value.contains("Unknown: removed"))
        );
        let latest = sanitized_details
            .iter()
            .find(|(key, _)| key == "Latest graphics device loss")
            .and_then(|(_, value)| value.split_once(' ').map(|(_, rest)| rest));
        assert_eq!(
            latest,
            Some("Vulkan test GPU report injection (Unknown: driver message)")
        );
        assert_eq!(
            sanitized_details
                .iter()
                .find(|(key, _)| key == "First graphics device loss"),
            details
                .iter()
                .find(|(key, _)| key == "First graphics device loss")
        );
    }

    /// #13493: a hybrid laptop under Wayland. The NVIDIA GPU can't present to the window,
    /// so the integrated GPU that drives the compositor is next, never the one that failed.
    #[test]
    fn an_adapter_that_cannot_present_gives_way_to_one_that_can() {
        use wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other, VirtualGpu};
        let a = |kind, presents, tried| AdapterChoice {
            kind,
            presents,
            tried,
        };
        // The NVIDIA GPU failed to configure, the Intel one presents: the Intel one.
        let hybrid = [a(DiscreteGpu, true, true), a(IntegratedGpu, true, false)];
        assert_eq!(pick_adapter(&hybrid, false), Some(1));
        // Among adapters that present, HighPerformance's order: discrete first, then
        // integrated, other, virtual; the first listed among equals.
        let many = [
            a(VirtualGpu, true, false),
            a(Other, true, false),
            a(IntegratedGpu, true, false),
            a(DiscreteGpu, false, false),
            a(DiscreteGpu, true, false),
            a(DiscreteGpu, true, false),
        ];
        assert_eq!(pick_adapter(&many, false), Some(4));
        assert_eq!(pick_adapter(&many[..4], false), Some(2));
        assert_eq!(pick_adapter(&many[..2], false), Some(1));
        // Nothing left that presents: the next backend (OpenGL) is tried.
        let none = [a(DiscreteGpu, true, true), a(IntegratedGpu, false, false)];
        assert_eq!(pick_adapter(&none, false), None);
        assert_eq!(pick_adapter(&[], false), None);
        // A software adapter only on the search's last, software-allowed try.
        let llvmpipe = [a(DiscreteGpu, true, true), a(Cpu, true, false)];
        assert_eq!(pick_adapter(&llvmpipe, false), None);
        assert_eq!(pick_adapter(&llvmpipe, true), Some(1));
    }
}
