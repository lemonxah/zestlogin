use crate::state::{Client as Owner, Pane, State};
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state};
use smithay::input::keyboard::LedState;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::calloop::Interest;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, Resource};
use smithay::utils::{Serial, Transform};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    BufferAssignment, CompositorClientState, CompositorHandler, CompositorState, SurfaceAttributes,
    add_blocker, add_pre_commit_hook, get_parent, send_surface_state, with_states,
};
use smithay::wayland::dmabuf::{
    DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier, get_dmabuf,
};
use smithay::wayland::drm_syncobj::{DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState};
use smithay::wayland::fractional_scale::{FractionalScaleHandler, with_fractional_scale};
use smithay::wayland::output::OutputHandler;
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
    XdgToplevelSurfaceData,
};
use smithay::wayland::shm::{ShmHandler, ShmState};
use smithay::{
    delegate_compositor, delegate_dmabuf, delegate_drm_syncobj, delegate_fractional_scale,
    delegate_output, delegate_seat, delegate_shm, delegate_viewporter, delegate_xdg_shell,
};
use zestlogin::screens::Place;

fn root(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

fn title(toplevel: &ToplevelSurface) -> Option<String> {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>()?;
        data.lock().ok()?.title.clone()
    })
}

pub fn set_scale(surface: &WlSurface, scale: f64, transform: Transform) {
    with_states(surface, |states| {
        #[allow(clippy::cast_possible_truncation)]
        send_surface_state(surface, states, scale.ceil() as i32, transform);
        with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
    });
}

impl State {
    pub fn place(&mut self, at: usize) {
        let Some(pane) = self.panes.get_mut(at) else {
            return;
        };
        let place = title(&pane.toplevel).as_deref().and_then(Place::read);
        let spot = place
            .as_ref()
            .and_then(|place| self.graphics.named(&place.monitor));
        let is_new = pane.main != place.as_ref().is_some_and(|place| place.main);
        pane.main = place.is_some_and(|place| place.main);
        let surface = pane.toplevel.wl_surface().clone();
        if pane.spot != spot {
            if let Some(old) = pane.spot.and_then(|old| self.graphics.screens.get(&old)) {
                old.output.leave(&surface);
            }
            if let Some(new) = spot.and_then(|new| self.graphics.screens.get(&new)) {
                new.output.enter(&surface);
            }
            pane.spot = spot;
        }
        if let Some(screen) = spot.and_then(|spot| self.graphics.screens.get_mut(&spot)) {
            screen.changed = true;
            let area = screen.area;
            set_scale(&surface, screen.scale(), screen.output.current_transform());
            pane.toplevel.with_pending_state(|state| {
                state.size = Some(area.size);
                state.states.set(xdg_toplevel::State::Fullscreen);
                state.states.set(xdg_toplevel::State::Activated);
            });
            if is_new {
                self.cursor.at = crate::layout::middle(area);
            }
        }
        if pane.toplevel.is_initial_configure_sent() {
            pane.toplevel.send_pending_configure();
        }
        self.focus();
    }

    fn pane(&self, surface: &WlSurface) -> Option<usize> {
        self.panes
            .iter()
            .position(|pane| pane.toplevel.wl_surface() == surface)
    }

    fn wait_for_the_drawing(&mut self, surface: &WlSurface) {
        let (acquire, dmabuf) = with_states(surface, |states| {
            let acquire = states
                .cached_state
                .get::<DrmSyncobjCachedState>()
                .pending()
                .acquire_point
                .clone();
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let dmabuf = match &attributes.pending().buffer {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                _ => None,
            };
            (acquire, dmabuf)
        });
        let (Some(dmabuf), Some(client)) = (dmabuf, surface.client()) else {
            return;
        };
        let cleared = move |state: &mut Self| {
            let display = state.display.clone();
            state
                .client_compositor_state(&client)
                .blocker_cleared(state, &display);
        };
        if let Some((blocker, source)) = acquire.and_then(|point| point.generate_blocker().ok()) {
            let cleared = cleared.clone();
            let waiting = self.handle.insert_source(source, move |(), _, state| {
                cleared(state);
                Ok(())
            });
            if waiting.is_ok() {
                add_blocker(surface, blocker);
                return;
            }
        }
        if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
            let waiting = self.handle.insert_source(source, move |(), _, state| {
                cleared(state);
                Ok(())
            });
            if waiting.is_ok() {
                add_blocker(surface, blocker);
            }
        }
    }
}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor
    }

    #[allow(clippy::expect_used)]
    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client
            .get_data::<Owner>()
            .expect("every client is made by the greeter")
            .compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            state.wait_for_the_drawing(surface);
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.graphics.import(surface);
        let Some(at) = self.pane(&root(surface)) else {
            if matches!(&self.cursor.image, CursorImageStatus::Surface(image) if image == surface) {
                self.touch_pointer_screen();
            }
            return;
        };
        if !self.panes[at].toplevel.is_initial_configure_sent() {
            self.place(at);
            self.panes[at].toplevel.send_configure();
        }
        if let Some(screen) = self.panes[at]
            .spot
            .and_then(|spot| self.graphics.screens.get_mut(&spot))
        {
            screen.changed = true;
        }
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _: &WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.protocols.dmabuf
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        let node = self.graphics.primary;
        let imported = self
            .graphics
            .renderer()
            .is_some_and(|mut renderer| renderer.import_dmabuf(&dmabuf, None).is_ok());
        if imported {
            if let Some(node) = node {
                dmabuf.set_node(node);
            }
            let _ = notifier.successful::<Self>();
        } else {
            notifier.failed();
        }
    }
}

impl DrmSyncobjHandler for State {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.protocols.sync.as_mut()
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.protocols.seats
    }

    fn cursor_image(&mut self, _: &Seat<Self>, image: CursorImageStatus) {
        self.cursor.image = image;
        self.touch_pointer_screen();
    }

    fn led_state_changed(&mut self, _: &Seat<Self>, lights: LedState) {
        for keyboard in &mut self.keyboards {
            keyboard.led_update(lights.into());
        }
    }
}

impl OutputHandler for State {}

impl FractionalScaleHandler for State {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let spot = self
            .pane(&root(&surface))
            .map_or_else(|| self.pointer_spot(), |at| self.panes[at].spot);
        if let Some(screen) = spot.and_then(|spot| self.graphics.screens.get(&spot)) {
            set_scale(&surface, screen.scale(), screen.output.current_transform());
        }
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.shell
    }

    fn new_toplevel(&mut self, toplevel: ToplevelSurface) {
        self.panes.push(Pane {
            toplevel,
            main: false,
            spot: None,
        });
    }

    fn toplevel_destroyed(&mut self, toplevel: ToplevelSurface) {
        if let Some(at) = self.pane(toplevel.wl_surface()) {
            let pane = self.panes.remove(at);
            if let Some(screen) = pane
                .spot
                .and_then(|spot| self.graphics.screens.get_mut(&spot))
            {
                screen.changed = true;
            }
        }
        self.focus();
    }

    fn title_changed(&mut self, toplevel: ToplevelSurface) {
        if toplevel.is_initial_configure_sent()
            && let Some(at) = self.pane(toplevel.wl_surface())
        {
            self.place(at);
        }
    }

    fn maximize_request(&mut self, toplevel: ToplevelSurface) {
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    fn fullscreen_request(&mut self, toplevel: ToplevelSurface, _: Option<WlOutput>) {
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    fn new_popup(&mut self, _: PopupSurface, _: PositionerState) {}

    fn grab(&mut self, _: PopupSurface, _: WlSeat, _: Serial) {}

    fn reposition_request(&mut self, _: PopupSurface, _: PositionerState, _: u32) {}
}

pub fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

delegate_compositor!(State);
delegate_dmabuf!(State);
delegate_drm_syncobj!(State);
delegate_fractional_scale!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_shm!(State);
delegate_viewporter!(State);
delegate_xdg_shell!(State);
