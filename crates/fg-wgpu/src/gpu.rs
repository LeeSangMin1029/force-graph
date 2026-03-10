use std::sync::Arc;

use winit::dpi::PhysicalSize;
use winit::window::Window;

const MSAA_SAMPLE_COUNT: u32 = 4;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Holds all wgpu state needed for rendering a 3D graph.
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>,
    pub surface_format: wgpu::TextureFormat,
    pub size: PhysicalSize<u32>,
    pub msaa_texture: wgpu::TextureView,
    pub depth_texture: wgpu::TextureView,
    pub sample_count: u32,
}

impl GpuContext {
    /// Creates a new GPU context from a window handle.
    ///
    /// Initialises wgpu instance, adapter, device, queue, surface,
    /// and creates MSAA + depth textures.
    pub async fn new(window: Arc<Window>) -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());

        let surface = instance
            .create_surface(window.clone())
            .expect("failed to create surface");

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .expect("failed to find a suitable GPU adapter");

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("failed to create device");

        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps.formats[0];

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            view_formats: vec![surface_format.add_srgb_suffix()],
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            width: size.width,
            height: size.height,
            desired_maximum_frame_latency: 2,
            present_mode: wgpu::PresentMode::AutoVsync,
        };
        surface.configure(&device, &surface_config);

        let msaa_texture = Self::create_msaa_texture(
            &device,
            surface_format,
            size.width,
            size.height,
            MSAA_SAMPLE_COUNT,
        );
        let depth_texture =
            Self::create_depth_texture(&device, size.width, size.height, MSAA_SAMPLE_COUNT);

        Self {
            device,
            queue,
            surface,
            surface_format,
            size,
            msaa_texture,
            depth_texture,
            sample_count: MSAA_SAMPLE_COUNT,
        }
    }

    /// Reconfigures the surface and recreates MSAA + depth textures
    /// after a window resize.
    pub fn resize(&mut self, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            return;
        }
        self.size = new_size;

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.surface_format,
            view_formats: vec![self.surface_format.add_srgb_suffix()],
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            width: new_size.width,
            height: new_size.height,
            desired_maximum_frame_latency: 2,
            present_mode: wgpu::PresentMode::AutoVsync,
        };
        self.surface.configure(&self.device, &surface_config);

        self.msaa_texture = Self::create_msaa_texture(
            &self.device,
            self.surface_format,
            new_size.width,
            new_size.height,
            self.sample_count,
        );
        self.depth_texture = Self::create_depth_texture(
            &self.device,
            new_size.width,
            new_size.height,
            self.sample_count,
        );
    }

    /// Creates an MSAA resolve target texture view.
    ///
    /// Uses the sRGB variant of the surface format so that the MSAA texture
    /// matches the resolve target view format used in the render pass.
    fn create_msaa_texture(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> wgpu::TextureView {
        let srgb_format = format.add_srgb_suffix();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("msaa_texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[srgb_format],
        });
        texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(srgb_format),
            ..Default::default()
        })
    }

    /// Creates a depth buffer texture view.
    fn create_depth_texture(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> wgpu::TextureView {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth_texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }
}
