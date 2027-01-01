//! Presentation on screen: wgpu surface created from a window (raw-window-handle),
//! configured Fifo or Mailbox, with handling of resizing and surface loss.
//! Code only compiled on this server (no window here): the caller supplies the
//! wgpu instance and adapter (same backend as `Engine::new_value`), as well as the window
//! (SDL, winit, ...), via the traits `wgpu::rwh::HasWindowHandle` / `HasDisplayHandle`.
//! `Engine` does not keep the instance: it is a change suggested in lib.rs (not done here;
//! only the addition of `pub mod` is allowed in lib.rs for this mission).
use crate::FORMAT;

/// Requested presentation mode; automatic fallback to the modes offered by the surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModePresentation {
    /// Blocking FIFO queue (vsync): PresentMode::Fifo, otherwise the first mode offered.
    Fifo,
    /// Mailbox (no tearing, less latency): PresentMode::Mailbox
    /// if offered, otherwise Fifo, otherwise the first mode offered.
    Mailbox,
    /// Without waiting for the screen, to exceed its rate: Mailbox, otherwise Immediate, otherwise Fifo.
    WithoutWait,
}

fn choose_mode(offered: &[wgpu::PresentMode], mode: ModePresentation) -> wgpu::PresentMode {
    let preferred = match mode {
        ModePresentation::Fifo => wgpu::PresentMode::Fifo,
        ModePresentation::Mailbox => wgpu::PresentMode::Mailbox,
        ModePresentation::WithoutWait if offered.contains(&wgpu::PresentMode::Mailbox) => wgpu::PresentMode::Mailbox,
        ModePresentation::WithoutWait => wgpu::PresentMode::Immediate,
    };
    if offered.contains(&preferred) {
        return preferred;
    }
    if mode != ModePresentation::Fifo && offered.contains(&wgpu::PresentMode::Fifo) {
        return wgpu::PresentMode::Fifo;
    }
    offered.first().copied().unwrap_or(wgpu::PresentMode::Fifo)
}

/// Presentation surface towards a window. `window` must live longer than the surface.
pub struct Presentation<'window> {
    surface: wgpu::Surface<'window>,
    configuration: wgpu::SurfaceConfiguration,
    mode: ModePresentation,
}

impl<'window> Presentation<'window> {
    /// Creates the surface from any window (`HasWindowHandle` + `HasDisplayHandle`,
    /// re-exported by wgpu: `wgpu::rwh`). `size_value`: initial size in pixels;
    /// a zero dimension is raised to 1 (a 0-pixel surface is invalid).
    pub fn new_value(
        instance: &wgpu::Instance,
        window: &'window (impl wgpu::rwh::HasWindowHandle + wgpu::rwh::HasDisplayHandle + Sync),
        adapter: &wgpu::Adapter,
        size_value: [u32; 2],
        mode: ModePresentation,
    ) -> Result<Presentation<'window>, String> {
        let surface = instance.create_surface(window).map_err(|e| format!("surface: {e:?}"))?;
        let caps = surface.get_capabilities(adapter);
        if caps.formats.is_empty() {
            return Err("surface: no format offered".into());
        }
        // The engine's FORMAT if offered (same texture/surface rendering), otherwise the first format.
        let format = if caps.formats.contains(&FORMAT) { FORMAT } else { caps.formats[0] };
        let configuration = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size_value[0].max(1),
            height: size_value[1].max(1),
            present_mode: choose_mode(&caps.present_modes, mode),
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        Ok(Presentation { surface, configuration, mode })
    }

    /// Configures an already created surface (see `Engine::with_window`).
    pub fn from_surface(engine_value: &crate::Engine, surface: wgpu::Surface<'window>, size_value: [u32; 2], mode: ModePresentation) -> Result<Presentation<'window>, String> {
        let caps = surface.get_capabilities(&engine_value.adapter);
        let first_value = *caps.formats.first().ok_or("surface: no format offered")?;
        // The game's colours are already in screen gamma: never an sRGB format, which would lighten them.
        let format = caps.formats.iter().copied().find(|f| *f == FORMAT).or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb())).unwrap_or(first_value);
        let configuration = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format, width: size_value[0].max(1), height: size_value[1].max(1),
            present_mode: choose_mode(&caps.present_modes, mode), alpha_mode: wgpu::CompositeAlphaMode::Auto, view_formats: vec![], desired_maximum_frame_latency: 2 };
        surface.configure(&engine_value.device, &configuration);
        Ok(Presentation { surface, configuration, mode })
    }

    /// Creates the surface from raw handles (windows without the traits above).
    /// # Safety
    /// The handles must designate a valid window/display that live
    /// longer than the returned surface.
    pub unsafe fn new_from_handles(
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        raw_display: wgpu::rwh::RawDisplayHandle,
        raw_window: wgpu::rwh::RawWindowHandle,
        size_value: [u32; 2],
        mode: ModePresentation,
    ) -> Result<Presentation<'window>, String> {
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: raw_display,
                raw_window_handle: raw_window,
            })
        }
        .map_err(|e| format!("surface: {e:?}"))?;
        let caps = surface.get_capabilities(adapter);
        if caps.formats.is_empty() {
            return Err("surface: no format offered".into());
        }
        let format = if caps.formats.contains(&FORMAT) { FORMAT } else { caps.formats[0] };
        let configuration = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size_value[0].max(1),
            height: size_value[1].max(1),
            present_mode: choose_mode(&caps.present_modes, mode),
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        Ok(Presentation { surface, configuration, mode })
    }

    /// Format of the configured surface: the one to pass to `post::Post::new_value`.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.configuration.format
    }

    /// Current configured size, in pixels.
    pub fn size_value(&self) -> [u32; 2] {
        [self.configuration.width, self.configuration.height]
    }

    /// Reconfigures the surface on the device (after creation or loss).
    pub fn configure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.configuration);
    }

    /// Resizing (window event): returns false if a dimension is zero
    /// (window minimised: do not reconfigure, keep the last valid size).
    pub fn resize(&mut self, device: &wgpu::Device, size_value: [u32; 2]) -> bool {
        if size_value[0] == 0 || size_value[1] == 0 {
            return false;
        }
        if self.configuration.width == size_value[0] && self.configuration.height == size_value[1] {
            return true;
        }
        self.configuration.width = size_value[0];
        self.configuration.height = size_value[1];
        self.configure(device);
        true
    }

    /// Actual surface policy, including any fallback made by the backend.
    pub fn active_mode(&self) -> wgpu::PresentMode { self.configuration.present_mode }

    /// Changes the requested mode and reconfigures (Fifo <-> Mailbox hot).
    pub fn change_mode(&mut self, device: &wgpu::Device, adapter: &wgpu::Adapter, mode: ModePresentation) {
        self.mode = mode;
        let caps = self.surface.get_capabilities(adapter);
        self.configuration.present_mode = choose_mode(&caps.present_modes, mode);
        self.configure(device);
    }

    /// Acquires the next image of the surface. On loss (`Lost`) or obsolescence
    /// (`Outdated`), reconfigures once and retries; `Timeout` (window busy or
    /// blocking mode without a free image) is returned as is to the caller.
    pub fn image_next(&mut self, device: &wgpu::Device) -> Result<wgpu::SurfaceTexture, wgpu::SurfaceError> {
        match self.surface.get_current_texture() {
            Ok(t) => Ok(t),
            Err(wgpu::SurfaceError::Lost) | Err(wgpu::SurfaceError::Outdated) => {
                self.configure(device);
                self.surface.get_current_texture()
            }
            Err(e) => Err(e),
        }
    }

    /// Render view of the acquired image (to pass to `Engine::image` or `post::Post::apply`).
    pub fn view_value(image: &wgpu::SurfaceTexture) -> wgpu::TextureView {
        image.texture.create_view(&Default::default())
    }
}
