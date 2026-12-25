#![cfg(feature = "mpv-native")]

use crate::surface::SharedFrameBuffer;
use blitzplay_core::{EngineError, EngineResult};
use libmpv2::Mpv;
use libmpv2_sys::{
    mpv_render_context, mpv_render_context_create, mpv_render_context_free,
    mpv_render_context_render, mpv_render_context_set_update_callback, mpv_render_context_update,
    mpv_render_param, mpv_render_param_type_MPV_RENDER_PARAM_ADVANCED_CONTROL,
    mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
    mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
    mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME, MPV_RENDER_API_TYPE_SW,
};
use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;

/// Safe wrapper around `libmpv2_sys`'s software render context (`MPV_RENDER_API_TYPE_SW`).
///
/// Renders frames into a reused RGBA8 buffer (`"rgb0"` with opaque alpha normalization)
/// and publishes them into [`SharedFrameBuffer`] for consumption by Blitz Native's GPU surface.
///
/// Field ordering guarantees `mpv_render_context_free` runs in [`Drop`] strictly BEFORE
/// the underlying [`Mpv`] handle is dropped.
pub struct MpvSwRenderer {
    ctx: *mut mpv_render_context,
    update_callback_cleanup: Option<Box<dyn FnOnce() + Send>>,
    rgba_buf: Vec<u8>,
    frame_buf: SharedFrameBuffer,
    _mpv: Arc<Mpv>,
}

// Safety: `mpv_render_context` is exclusively owned by `MpvSwRenderer` (`&mut self`),
// and libmpv permits moving a render context across threads when calls are serialized.
unsafe impl Send for MpvSwRenderer {}

unsafe extern "C" fn update_cb_trampoline<F: Fn() + Send + 'static>(ctx: *mut c_void) {
    if !ctx.is_null() {
        // Safety: `ctx` was created via `Box::into_raw(Box::new(callback))` and remains live
        // until `set_update_callback` replaces it or `Drop` disarms the callback first.
        unsafe { (*(ctx as *mut F))() };
    }
}

impl MpvSwRenderer {
    /// Creates a software `mpv_render_context` attached to `mpv` (which must be initialized with `vo=libmpv`).
    pub fn new(
        mpv: Arc<Mpv>,
        frame_buf: SharedFrameBuffer,
        advanced_control: bool,
    ) -> EngineResult<Self> {
        let mut ctx: *mut mpv_render_context = ptr::null_mut();
        let mut adv: c_int = i32::from(advanced_control);
        let mut params = [
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_SW.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_ADVANCED_CONTROL,
                data: (&mut adv as *mut c_int).cast(),
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let err =
            unsafe { mpv_render_context_create(&mut ctx, mpv.ctx.as_ptr(), params.as_mut_ptr()) };
        if err < 0 || ctx.is_null() {
            return Err(EngineError::Backend(format!(
                "mpv_render_context_create(sw) failed with code {err}"
            )));
        }

        Ok(Self {
            ctx,
            update_callback_cleanup: None,
            rgba_buf: Vec::new(),
            frame_buf,
            _mpv: mpv,
        })
    }

    /// Registers a wakeup callback invoked by libmpv whenever a new frame is ready to render.
    pub fn set_update_callback<F: Fn() + Send + 'static>(&mut self, callback: F) {
        let raw_cb = Box::into_raw(Box::new(callback));
        // Replace callback inside libmpv BEFORE dropping any previous closure box.
        unsafe {
            mpv_render_context_set_update_callback(
                self.ctx,
                Some(update_cb_trampoline::<F>),
                raw_cb.cast(),
            );
        }
        let raw_addr = raw_cb as usize;
        if let Some(old_cleanup) = self.update_callback_cleanup.replace(Box::new(move || {
            // Safety: libmpv callback has already been replaced or disarmed.
            drop(unsafe { Box::from_raw(raw_addr as *mut F) });
        })) {
            old_cleanup();
        }
    }

    /// Polls `mpv_render_context_update` and renders a new RGBA8 frame if `MPV_RENDER_UPDATE_FRAME` is set.
    /// Returns `Ok(true)` when a fresh frame was published into [`SharedFrameBuffer`].
    pub fn render_if_needed(&mut self, width: u32, height: u32, pts_ms: i64) -> EngineResult<bool> {
        let flags = unsafe { mpv_render_context_update(self.ctx) };
        if flags & u64::from(mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) == 0 {
            return Ok(false);
        }
        if width == 0 || height == 0 {
            return Ok(false);
        }

        let stride = (width as usize).saturating_mul(4);
        let required_len = stride.saturating_mul(height as usize);
        if self.rgba_buf.len() != required_len {
            self.rgba_buf.resize(required_len, 0);
        }

        let mut size: [c_int; 2] = [width as c_int, height as c_int];
        let mut stride_c = stride;
        let mut params = [
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
                data: c"rgb0".as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride_c as *mut usize).cast(),
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                data: self.rgba_buf.as_mut_ptr().cast(),
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let err = unsafe { mpv_render_context_render(self.ctx, params.as_mut_ptr()) };
        if err < 0 {
            return Err(EngineError::Backend(format!(
                "mpv_render_context_render(sw) failed with code {err}"
            )));
        }

        // Normalize the uninitialized "0" byte from libmpv's "rgb0" format to opaque alpha.
        for px in self.rgba_buf.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        self.frame_buf
            .publish_rgba(width, height, self.rgba_buf.clone(), pts_ms);
        Ok(true)
    }
}

impl Drop for MpvSwRenderer {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                mpv_render_context_set_update_callback(self.ctx, None, ptr::null_mut());
                mpv_render_context_free(self.ctx);
            }
            self.ctx = ptr::null_mut();
        }
        if let Some(cleanup) = self.update_callback_cleanup.take() {
            cleanup();
        }
    }
}
