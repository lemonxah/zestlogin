use crate::graphics::{Graphics, Spot};
use crate::greeter::{Ended, Greeter, Heard};
use crate::input::Cursor;
use crate::layout;
use crate::text;
use calloop::signals::{Signal, Signals};
use smithay::input::keyboard::{KeyboardHandle, XkbConfig};
use smithay::input::pointer::PointerHandle;
use smithay::input::{Seat, SeatState};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay::reexports::input::Device as InputDevice;
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::utils::{Clock, Monotonic, SERIAL_COUNTER};
use smithay::wayland::compositor::{
    CompositorClientState, CompositorState, SurfaceAttributes, TraversalAction,
    with_surface_tree_downward,
};
use smithay::wayland::dmabuf::{DmabufGlobal, DmabufState};
use smithay::wayland::drm_syncobj::DrmSyncobjState;
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgShellState};
use smithay::wayland::shm::ShmState;
use smithay::wayland::viewporter::ViewporterState;
use std::ffi::OsString;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use zestlogin::arrangement::Arrangement;
use zestlogin::config::{Config, Keyboard};
use zestlogin::shell;

const REPEAT_DELAY: i32 = 600;
const REPEAT_RATE: i32 = 25;
const HEARTBEAT: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(30);

pub struct Client {
    pub compositor: CompositorClientState,
    gone: Arc<AtomicBool>,
}

impl Client {
    pub fn new(gone: Arc<AtomicBool>) -> Self {
        Self {
            compositor: CompositorClientState::default(),
            gone,
        }
    }
}

impl ClientData for Client {
    fn initialized(&self, _: ClientId) {}

    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            eprintln!("zestlogin: the login screen broke the protocol: {error}");
        }
        self.gone.store(true, Ordering::Relaxed);
    }
}

pub struct Pane {
    pub toplevel: ToplevelSurface,
    pub main: bool,
    pub spot: Option<Spot>,
}

pub struct Protocols {
    pub compositor: CompositorState,
    pub shell: XdgShellState,
    pub shm: ShmState,
    pub seats: SeatState<State>,
    pub dmabuf: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub sync: Option<DrmSyncobjState>,
    _viewporter: ViewporterState,
    _scale: FractionalScaleManagerState,
}

pub struct State {
    pub handle: LoopHandle<'static, State>,
    pub display: DisplayHandle,
    pub clock: Clock<Monotonic>,
    pub config: Config,
    pub arrangement: Arrangement,
    pub protocols: Protocols,
    pub keyboard: KeyboardHandle<State>,
    pub pointer: PointerHandle<State>,
    pub keyboards: Vec<InputDevice>,
    pub cursor: Cursor,
    pub graphics: Graphics,
    pub panes: Vec<Pane>,
    pub greeter: Greeter,
    pub ended: Option<Ended>,
}

fn add_keyboard(
    seat: &mut Seat<State>,
    wanted: &Keyboard,
) -> Result<KeyboardHandle<State>, String> {
    let config = XkbConfig {
        rules: "",
        model: &wanted.model,
        layout: &wanted.layout,
        variant: &wanted.variant,
        options: wanted.options.clone(),
    };
    seat.add_keyboard(config, REPEAT_DELAY, REPEAT_RATE)
        .or_else(|error| {
            eprintln!("zestlogin: the keyboard layout of the configuration: {error}");
            seat.add_keyboard(XkbConfig::default(), REPEAT_DELAY, REPEAT_RATE)
        })
        .map_err(|error| format!("the keyboard layout: {error}"))
}

impl State {
    pub fn new(
        events: &EventLoop<'static, Self>,
        display: Display<Self>,
        config: Config,
        command: Vec<OsString>,
    ) -> Result<Self, String> {
        let handle = events.handle();
        let server = display.handle();
        let mut seats = SeatState::new();
        let mut seat: Seat<Self> = seats.new_wl_seat(&server, "seat0");
        let keyboard = add_keyboard(&mut seat, &config.keyboard)?;
        let pointer = seat.add_pointer();
        let protocols = Protocols {
            compositor: CompositorState::new::<Self>(&server),
            shell: XdgShellState::new::<Self>(&server),
            shm: ShmState::new::<Self>(&server, []),
            seats,
            dmabuf: DmabufState::new(),
            dmabuf_global: None,
            sync: None,
            _viewporter: ViewporterState::new::<Self>(&server),
            _scale: FractionalScaleManagerState::new::<Self>(&server),
        };
        let (graphics, session) = Graphics::new()?;
        let mut state = Self {
            handle: handle.clone(),
            display: server,
            clock: Clock::new(),
            config,
            arrangement: Arrangement::load(&shell::monitors_file(Path::new(shell::STATE))),
            protocols,
            keyboard,
            pointer,
            keyboards: Vec::new(),
            cursor: Cursor::default(),
            graphics,
            panes: Vec::new(),
            greeter: Greeter::new(command),
            ended: None,
        };
        let signals = Signals::new(&[Signal::SIGTERM, Signal::SIGINT]).map_err(text)?;
        handle
            .insert_source(signals, |_, (), state| state.ended = Some(Ended::Stopped))
            .map_err(text)?;
        serve(&handle, display)?;
        state.start_input(session)?;
        state.start_graphics()?;
        handle
            .insert_source(Timer::from_duration(HEARTBEAT), |_, (), state| {
                state.answer_hidden();
                TimeoutAction::ToDuration(HEARTBEAT)
            })
            .map_err(text)?;
        handle
            .insert_source(Timer::from_duration(PATIENCE), |_, (), state| {
                if state.greeter.shown {
                    return TimeoutAction::Drop;
                }
                if state.graphics.active && state.greeter.has_started() {
                    let error = "the login screen shows nothing after 30 seconds";
                    state.ended = Some(Ended::Failed(error.into()));
                }
                TimeoutAction::ToDuration(PATIENCE)
            })
            .map_err(text)?;
        Ok(state)
    }

    pub fn fail(&mut self, error: String) {
        self.ended.get_or_insert(Ended::Failed(error));
    }

    pub fn refresh(&mut self) {
        if self.greeter.is_gone() {
            self.ended.get_or_insert(Ended::Left);
        }
        if self.ended.is_none() {
            self.draw_changed();
        }
    }

    pub fn arrange(&mut self) {
        let monitors = self.graphics.arrange(&self.arrangement);
        self.cursor.at =
            layout::keep_inside(&self.graphics.areas(), self.cursor.at, self.cursor.at);
        let told = self
            .greeter
            .tell(&mut self.display, &monitors)
            .and_then(|link| link.map_or(Ok(()), |link| self.listen(link)));
        if let Err(error) = told {
            self.fail(error);
        }
        for at in 0..self.panes.len() {
            self.place(at);
        }
    }

    fn listen(&mut self, link: UnixStream) -> Result<(), String> {
        let source = Generic::new(link, Interest::READ, Mode::Level);
        self.handle
            .insert_source(source, |_, link, state| {
                match state.greeter.hear(&mut &**link) {
                    Heard::Nothing { more: true } => {}
                    Heard::Nothing { more: false } => return Ok(PostAction::Remove),
                    Heard::Arranged(arrangement) => state.rearrange(&arrangement),
                }
                Ok(PostAction::Continue)
            })
            .map(drop)
            .map_err(text)
    }

    fn rearrange(&mut self, arrangement: &Arrangement) {
        self.arrangement.merge(arrangement);
        let file = shell::monitors_file(Path::new(shell::STATE));
        if let Err(error) = self.arrangement.save(&file) {
            eprintln!("zestlogin: {}: {error}", file.display());
        }
        self.arrange();
    }

    pub fn focus(&mut self) {
        let main = self
            .panes
            .iter()
            .find(|pane| pane.main)
            .map(|pane| pane.toplevel.wl_surface().clone());
        if self.keyboard.current_focus() != main {
            let keyboard = self.keyboard.clone();
            keyboard.set_focus(self, main, SERIAL_COUNTER.next_serial());
        }
    }

    pub fn answer(&self, surface: &WlSurface) {
        let time = Duration::from(self.clock.now()).as_millis();
        let time = u32::try_from(time & u128::from(u32::MAX)).unwrap_or_default();
        with_surface_tree_downward(
            surface,
            (),
            |_, _, &()| TraversalAction::DoChildren(()),
            |_, states, &()| {
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                for callback in attributes.current().frame_callbacks.drain(..) {
                    callback.done(time);
                }
            },
            |_, _, &()| true,
        );
    }

    fn answer_hidden(&self) {
        for pane in &self.panes {
            if !self.graphics.active || pane.spot.is_none() {
                self.answer(pane.toplevel.wl_surface());
            }
        }
    }
}

fn serve(handle: &LoopHandle<'static, State>, display: Display<State>) -> Result<(), String> {
    let source = Generic::new(display, Interest::READ, Mode::Level);
    handle
        .insert_source(source, |_, display, state| {
            #[allow(unsafe_code)]
            let display = unsafe { display.get_mut() };
            display.dispatch_clients(state)?;
            Ok(PostAction::Continue)
        })
        .map(drop)
        .map_err(text)
}
