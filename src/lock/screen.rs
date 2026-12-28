use super::{Graphics, Lock, TRIES};
use crate::app::Message;
use iced::advanced::clipboard;
use iced::advanced::graphics::Viewport;
use iced::advanced::graphics::compositor::{Compositor, SurfaceError};
use iced::advanced::renderer::Style;
use iced::mouse::{Cursor, Interaction};
use iced::window::RedrawRequest;
use iced::{Color, Element, Event, Renderer, Size, Theme, event};
use iced_runtime::UserInterface;
use iced_runtime::user_interface::{Cache, State};
use iced_runtime::window::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WaylandDisplayHandle,
    WaylandWindowHandle, WindowHandle,
};
use smithay_client_toolkit::compositor::FrameCallbackData;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use smithay_client_toolkit::session_lock::SessionLockSurface;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

const LATER: Duration = Duration::from_millis(50);

type Ui<'a> = UserInterface<'a, Message, Theme, Renderer>;
type Canvas = <Graphics as Compositor>::Surface;

#[derive(Clone)]
pub struct Handle {
    connection: Connection,
    surface: WlSurface,
}

impl Handle {
    pub fn new(connection: &Connection, surface: &WlSurface) -> Self {
        Self {
            connection: connection.clone(),
            surface: surface.clone(),
        }
    }
}

impl HasDisplayHandle for Handle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display = self.connection.backend().display_ptr();
        let display = NonNull::new(display.cast()).ok_or(HandleError::Unavailable)?;
        let raw = WaylandDisplayHandle::new(display).into();
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

impl HasWindowHandle for Handle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let surface = self.surface.id().as_ptr();
        let surface = NonNull::new(surface.cast()).ok_or(HandleError::Unavailable)?;
        let raw = WaylandWindowHandle::new(surface).into();
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

pub struct Scaled(pub WlSurface);

impl Dispatch2<WpFractionalScaleV1, Lock> for Scaled {
    fn event(
        &self,
        lock: &mut Lock,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Lock>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            lock.use_scale(&self.0, scale as f32 / 120.0);
        }
    }
}

struct Cover {
    canvas: Option<(Canvas, (u32, u32))>,
    viewport: WpViewport,
    fraction: Option<WpFractionalScaleV1>,
    surface: SessionLockSurface,
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.canvas = None;
        if let Some(fraction) = &self.fraction {
            fraction.destroy();
        }
        self.viewport.destroy();
    }
}

pub struct Screen {
    pub output: Option<WlOutput>,
    pub size: Option<Size>,
    pub scale: f32,
    pub is_dirty: bool,
    pub waits: bool,
    pub interaction: Interaction,
    redraw_at: Option<Instant>,
    not_before: Option<Instant>,
    cache: Option<Cache>,
    renderer: Option<Renderer>,
    cover: Option<Cover>,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            output: None,
            size: None,
            scale: 1.0,
            is_dirty: true,
            waits: false,
            interaction: Interaction::None,
            redraw_at: None,
            not_before: None,
            cache: None,
            renderer: None,
            cover: None,
        }
    }
}

impl Screen {
    pub fn surface(&self) -> Option<&WlSurface> {
        self.cover.as_ref().map(|cover| cover.surface.wl_surface())
    }

    pub fn cover(
        &mut self,
        output: WlOutput,
        surface: SessionLockSurface,
        viewport: WpViewport,
        fraction: Option<WpFractionalScaleV1>,
    ) {
        self.output = Some(output);
        self.scale = 1.0;
        self.cover = Some(Cover {
            canvas: None,
            viewport,
            fraction,
            surface,
        });
    }

    pub fn uncover(&mut self) {
        self.cover = None;
        self.output = None;
        self.size = None;
        self.waits = false;
        self.not_before = None;
    }

    pub fn forget_graphics(&mut self) {
        if let Some(cover) = &mut self.cover {
            cover.canvas = None;
        }
        self.renderer = None;
        self.is_dirty = true;
    }

    pub fn try_later(&mut self) {
        self.is_dirty = true;
        self.not_before = Some(Instant::now() + LATER);
    }

    fn can_draw(&self) -> bool {
        self.size.is_some() && self.cover.is_some() && !self.waits
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.next(now) == Some(Duration::ZERO)
    }

    pub fn next(&self, now: Instant) -> Option<Duration> {
        if !self.can_draw() {
            return None;
        }
        let wanted = if self.is_dirty { now } else { self.redraw_at? };
        let start = self.not_before.map_or(wanted, |least| wanted.max(least));
        Some(start.saturating_duration_since(now))
    }

    pub fn show<'a, T>(
        &mut self,
        graphics: &mut Graphics,
        view: Element<'a, Message>,
        with: impl FnOnce(&mut Ui<'a>, &mut Renderer) -> T,
    ) -> T {
        let size = self.size.unwrap_or(Size::new(1.0, 1.0));
        let cache = self.cache.take().unwrap_or_default();
        let renderer = self
            .renderer
            .get_or_insert_with(|| graphics.create_renderer());
        let mut ui = UserInterface::build(view, size, cache, renderer);
        let result = with(&mut ui, renderer);
        self.cache = Some(ui.into_cache());
        result
    }

    fn take(&mut self, state: &State) {
        let State::Updated {
            mouse_interaction,
            redraw_request,
            has_layout_changed,
            ..
        } = state
        else {
            self.is_dirty = true;
            return;
        };
        self.interaction = *mouse_interaction;
        self.is_dirty |= *has_layout_changed;
        match redraw_request {
            RedrawRequest::NextFrame => self.is_dirty = true,
            RedrawRequest::At(at) => {
                self.redraw_at = Some(self.redraw_at.map_or(*at, |old| old.min(*at)));
            }
            RedrawRequest::Wait => {}
        }
    }

    pub fn update(
        &mut self,
        graphics: &mut Graphics,
        view: Element<'_, Message>,
        events: &[Event],
        cursor: Cursor,
        messages: &mut Vec<Message>,
    ) -> Vec<event::Status> {
        let (state, statuses) = self.show(graphics, view, |ui, renderer| {
            ui.update(events, cursor, renderer, &mut clipboard::Null, messages)
        });
        self.take(&state);
        statuses
    }

    pub fn draw(
        &mut self,
        graphics: &mut Graphics,
        view: Element<'_, Message>,
        redraw: &Event,
        cursor: Cursor,
        (theme, text_color): (&Theme, Color),
    ) -> Vec<Message> {
        self.redraw_at = None;
        self.not_before = None;
        self.is_dirty = false;
        let mut messages = Vec::new();
        let state = self.show(graphics, view, |ui, renderer| {
            let mut turns = 1;
            let state = loop {
                let (state, _) = ui.update(
                    std::slice::from_ref(redraw),
                    cursor,
                    renderer,
                    &mut clipboard::Null,
                    &mut messages,
                );
                if !messages.is_empty() || !state.has_layout_changed() || turns == TRIES {
                    break state;
                }
                turns += 1;
            };
            ui.draw(renderer, theme, &Style { text_color }, cursor);
            state
        });
        self.take(&state);
        messages
    }

    pub fn present(
        &mut self,
        graphics: &mut Graphics,
        background: Color,
        connection: &Connection,
        queue: &QueueHandle<Lock>,
    ) -> Result<(), SurfaceError> {
        let size = self.size.unwrap_or(Size::new(1.0, 1.0));
        let pixels = |length: f32| ((length * self.scale).round() as u32).max(1);
        let room = (pixels(size.width), pixels(size.height));
        let (Some(cover), Some(renderer)) = (&mut self.cover, &mut self.renderer) else {
            return Ok(());
        };
        let surface = cover.surface.wl_surface();
        let (canvas, old) = cover.canvas.get_or_insert_with(|| {
            let handle = Handle::new(connection, surface);
            (graphics.create_surface(handle, room.0, room.1), room)
        });
        if *old != room {
            graphics.configure_surface(canvas, room.0, room.1);
            *old = room;
        }
        let port = Viewport::with_physical_size(Size::new(room.0, room.1), self.scale);
        let viewport = &cover.viewport;
        let waits = &mut self.waits;
        let shown = graphics.present(renderer, canvas, &port, background, || {
            viewport.set_destination(size.width as i32, size.height as i32);
            surface.frame(queue, FrameCallbackData(surface.clone()));
            *waits = true;
        });
        match shown {
            Err(SurfaceError::Outdated) => graphics.configure_surface(canvas, room.0, room.1),
            Err(SurfaceError::Lost) => cover.canvas = None,
            _ => {}
        }
        shown
    }
}
