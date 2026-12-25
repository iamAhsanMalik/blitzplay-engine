#![cfg(feature = "blitz-surface")]

use crate::surface::SharedFrameBuffer;
use anyrender::{AntiAliasing, PaintRef, PaintScene, RenderContext, ResourceId, Scene};
use blitz_dom::node::ComputedStyles;
use blitz_dom::Widget;
use peniko::kurbo::{Affine, Rect};
use peniko::{Fill, ImageBrush, ImageSampler};
use wgpu_context::DeviceHandle;

/// Blitz 0.3 [`Widget`] implementation that uploads RGBA8 video frames from
/// [`SharedFrameBuffer`] into a `wgpu::Texture` (`Rgba8Unorm`) and composites
/// them directly inside Blitz Native's GPU scene graph.
///
/// Mount inside Dioxus Native via:
/// ```ignore
/// let attr = use_hook(|| dioxus_native::CustomWidgetAttr::new(BlitzVideoWidget::new(buf)));
/// rsx! { object { "data": attr } }
/// ```
pub struct BlitzVideoWidget {
    frame_buffer: SharedFrameBuffer,
    last_uploaded_gen: u64,
    device: Option<wgpu::Device>,
    queue: Option<wgpu::Queue>,
    texture: Option<wgpu::Texture>,
    tex_size: (u32, u32),
    resource_id: Option<ResourceId>,
}

impl BlitzVideoWidget {
    pub fn new(frame_buffer: SharedFrameBuffer) -> Self {
        Self {
            frame_buffer,
            last_uploaded_gen: 0,
            device: None,
            queue: None,
            texture: None,
            tex_size: (0, 0),
            resource_id: None,
        }
    }

    fn ensure_texture(
        &mut self,
        render_ctx: &mut dyn RenderContext,
        width: u32,
        height: u32,
    ) -> bool {
        if self.texture.is_some() && self.tex_size == (width, height) && self.resource_id.is_some()
        {
            return true;
        }
        let Some(device) = self.device.as_ref() else {
            return false;
        };

        if let Some(old_id) = self.resource_id.take() {
            render_ctx.unregister_resource(old_id);
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("blitzplay-video-frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        match render_ctx.try_register_custom_resource(Box::new(texture.clone())) {
            Ok(id) => {
                self.texture = Some(texture);
                self.tex_size = (width, height);
                self.resource_id = Some(id);
                true
            }
            Err(_) => {
                self.texture = None;
                self.tex_size = (0, 0);
                self.resource_id = None;
                false
            }
        }
    }
}

impl Widget for BlitzVideoWidget {
    fn can_create_surfaces(&mut self, render_ctx: &mut dyn RenderContext) {
        if let Some(ctx_any) = render_ctx.renderer_specific_context() {
            if let Ok(handle) = ctx_any.downcast::<DeviceHandle>() {
                self.device = Some(handle.device.clone());
                self.queue = Some(handle.queue.clone());
            }
        }
    }

    fn destroy_surfaces(&mut self) {
        self.device = None;
        self.queue = None;
        self.texture = None;
        self.tex_size = (0, 0);
        self.resource_id = None;
        self.last_uploaded_gen = 0;
    }

    fn requires_redraw(&self) -> bool {
        self.frame_buffer.has_newer(self.last_uploaded_gen)
    }

    fn paint(
        &mut self,
        render_ctx: &mut dyn RenderContext,
        _styles: &ComputedStyles,
        width: u32,
        height: u32,
        _scale: f64,
    ) -> Scene {
        let mut scene = Scene::new();
        if width == 0 || height == 0 {
            return scene;
        }

        if let Some(frame) = self.frame_buffer.take_if_newer(self.last_uploaded_gen) {
            if frame.width > 0
                && frame.height > 0
                && frame.rgba.len() >= (frame.width as usize) * (frame.height as usize) * 4
                && self.ensure_texture(render_ctx, frame.width, frame.height)
            {
                if let (Some(queue), Some(texture)) = (self.queue.as_ref(), self.texture.as_ref()) {
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &frame.rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(frame.width * 4),
                            rows_per_image: Some(frame.height),
                        },
                        wgpu::Extent3d {
                            width: frame.width,
                            height: frame.height,
                            depth_or_array_layers: 1,
                        },
                    );
                    self.last_uploaded_gen = frame.generation;
                }
            }
        }

        if let Some(resource_id) = self.resource_id {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                PaintRef::Resource(ImageBrush {
                    image: resource_id,
                    sampler: ImageSampler::default(),
                }),
                None,
                &Rect::from_origin_size((0.0, 0.0), (f64::from(width), f64::from(height))),
                AntiAliasing::Enabled,
            );
        }

        scene
    }
}
