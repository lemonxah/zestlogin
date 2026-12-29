use crate::graphics::Spot;
use crate::layout;
use crate::state::State;
use crate::text;
use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, Event, InputBackend, InputEvent, KeyState,
    KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent,
};
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::session::libseat::LibSeatSessionNotifier;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::input::keyboard::{FilterResult, keysyms};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, CursorImageStatus, CursorImageSurfaceData, MotionEvent,
};
use smithay::input::touch::{DownEvent, MotionEvent as TouchMotion, UpEvent};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::input::{DeviceCapability, Libinput};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Logical, Point, SERIAL_COUNTER};
use smithay::wayland::compositor::with_states;
use std::time::{Duration, Instant};

const REST: Duration = Duration::from_secs(3);
const CONSOLES: u32 = 12;

type Under = (WlSurface, Point<f64, Logical>);

pub struct Cursor {
    pub image: CursorImageStatus,
    pub at: Point<f64, Logical>,
    moved: Option<Instant>,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            image: CursorImageStatus::Hidden,
            at: Point::default(),
            moved: None,
        }
    }
}

impl Cursor {
    pub fn surface(&self) -> Option<(&WlSurface, Point<f64, Logical>)> {
        let CursorImageStatus::Surface(surface) = &self.image else {
            return None;
        };
        if self.moved.is_none() || !surface.alive() {
            return None;
        }
        let tip = with_states(surface, |states| {
            let data = states.data_map.get::<CursorImageSurfaceData>()?;
            Some(data.lock().ok()?.hotspot)
        });
        Some((surface, self.at - tip.unwrap_or_default().to_f64()))
    }
}

impl State {
    pub fn start_input(&mut self, session: LibSeatSessionNotifier) -> Result<(), String> {
        let interface = LibinputSessionInterface::from(self.graphics.session.clone());
        let mut library = Libinput::new_with_udev(interface);
        library
            .udev_assign_seat(&self.graphics.session.seat())
            .map_err(|()| "libinput does not open the seat")?;
        let source = LibinputInputBackend::new(library.clone());
        self.handle
            .insert_source(source, |event, (), state| state.input(event))
            .map_err(text)?;
        self.handle
            .insert_source(session, move |event, (), state| match event {
                SessionEvent::PauseSession => {
                    library.suspend();
                    state.pause();
                }
                SessionEvent::ActivateSession => {
                    if library.resume().is_err() {
                        eprintln!("zestlogin: the input devices do not return");
                    }
                    state.resume();
                }
            })
            .map_err(text)?;
        Ok(())
    }

    fn input(&mut self, event: InputEvent<LibinputInputBackend>) {
        let is_a_person = !matches!(
            event,
            InputEvent::DeviceAdded { .. }
                | InputEvent::DeviceRemoved { .. }
                | InputEvent::Keyboard { .. }
        );
        if is_a_person && self.somebody_is_there() {
            return;
        }
        match event {
            InputEvent::DeviceAdded { mut device } => {
                if device.config_tap_finger_count() > 0 {
                    let _ = device.config_tap_set_enabled(true);
                }
                if device.has_capability(DeviceCapability::Keyboard) {
                    device.led_update(self.keyboard.led_state().into());
                    self.keyboards.push(device);
                }
            }
            InputEvent::DeviceRemoved { device } => {
                self.keyboards.retain(|keyboard| *keyboard != device);
            }
            InputEvent::Keyboard { event } => self.press(&event),
            InputEvent::PointerMotion { event } => {
                self.move_pointer(self.cursor.at + event.delta(), Event::time_msec(&event));
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let main = self.panes.iter().find(|pane| pane.main);
                if let Some(area) = main
                    .and_then(|pane| self.graphics.screens.get(&pane.spot?))
                    .map(|screen| screen.area)
                {
                    let at = event.position_transformed(area.size) + area.loc.to_f64();
                    self.move_pointer(at, Event::time_msec(&event));
                }
            }
            InputEvent::PointerButton { event } => {
                self.show_pointer();
                let pointer = self.pointer.clone();
                let button = ButtonEvent {
                    button: event.button_code(),
                    state: event.state(),
                    serial: SERIAL_COUNTER.next_serial(),
                    time: Event::time_msec(&event),
                };
                pointer.button(self, &button);
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event } => {
                let pointer = self.pointer.clone();
                pointer.axis(self, scroll::<LibinputInputBackend>(&event));
                pointer.frame(self);
            }
            InputEvent::TouchDown { event } => {
                let Some((location, under)) = self.touched(&event) else {
                    return;
                };
                let touch = self.touch.clone();
                let down = DownEvent {
                    slot: event.slot(),
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: Event::time_msec(&event),
                };
                touch.down(self, under, &down);
            }
            InputEvent::TouchMotion { event } => {
                let Some((location, under)) = self.touched(&event) else {
                    return;
                };
                let touch = self.touch.clone();
                let motion = TouchMotion {
                    slot: event.slot(),
                    location,
                    time: Event::time_msec(&event),
                };
                touch.motion(self, under, &motion);
            }
            InputEvent::TouchUp { event } => {
                let touch = self.touch.clone();
                let up = UpEvent {
                    slot: event.slot(),
                    serial: SERIAL_COUNTER.next_serial(),
                    time: Event::time_msec(&event),
                };
                touch.up(self, &up);
            }
            InputEvent::TouchFrame { .. } => {
                let touch = self.touch.clone();
                touch.frame(self);
            }
            InputEvent::TouchCancel { .. } => {
                let touch = self.touch.clone();
                touch.cancel(self);
            }
            _ => {}
        }
    }

    fn touched<E>(&self, event: &E) -> Option<(Point<f64, Logical>, Option<Under>)>
    where
        E: AbsolutePositionEvent<LibinputInputBackend>,
    {
        let graphics = &self.graphics;
        let main = || self.panes.iter().find(|pane| pane.main)?.spot;
        let named = event.device().output_name().map(str::to_owned);
        let spot = named
            .and_then(|name| graphics.named(&name))
            .or_else(|| graphics.panel())
            .or_else(main)?;
        let screen = graphics.screens.get(&spot)?;
        let transform = screen.output.current_transform();
        let size = transform.invert().transform_size(screen.area.size);
        let at = event.position_transformed(size);
        let at = transform.transform_point_in(at, &size.to_f64()) + screen.area.loc.to_f64();
        Some((at, self.under(spot)))
    }

    fn under(&self, spot: Spot) -> Option<Under> {
        let pane = self.panes.iter().find(|pane| pane.spot == Some(spot))?;
        let area = self.graphics.screens.get(&spot)?.area;
        Some((pane.toplevel.wl_surface().clone(), area.loc.to_f64()))
    }

    fn press<E: KeyboardKeyEvent<LibinputInputBackend>>(&mut self, event: &E) {
        let state = event.state();
        let code = event.key_code();
        if self.somebody_is_there() && state == KeyState::Pressed {
            self.swallowed = Some(code);
        }
        let is_swallowed = self.swallowed == Some(code);
        if is_swallowed && state == KeyState::Released {
            self.swallowed = None;
        }
        let keyboard = self.keyboard.clone();
        let console = keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            Event::time_msec(event),
            |_, _, key| {
                let first = keysyms::KEY_XF86Switch_VT_1;
                match key.modified_sym().raw().checked_sub(first) {
                    Some(number) if number < CONSOLES => FilterResult::Intercept(number + 1),
                    _ if is_swallowed => FilterResult::Intercept(0),
                    _ => FilterResult::Forward,
                }
            },
        );
        self.tell_layout();
        if let Some(console) = console.filter(|console| *console > 0)
            && state == KeyState::Pressed
            && let Err(error) = self.graphics.session.change_vt(console.cast_signed())
        {
            eprintln!("zestlogin: tty{console} is not shown: {error}");
        }
    }

    pub fn pointer_spot(&self) -> Option<Spot> {
        self.graphics.at(self.cursor.at)
    }

    pub fn touch_pointer_screen(&mut self) {
        if let Some(screen) = self
            .pointer_spot()
            .and_then(|spot| self.graphics.screens.get_mut(&spot))
        {
            screen.changed = true;
        }
    }

    fn move_pointer(&mut self, to: Point<f64, Logical>, time: u32) {
        self.touch_pointer_screen();
        self.cursor.at = layout::keep_inside(&self.graphics.areas(), self.cursor.at, to);
        self.show_pointer();
        let under = self.pointer_spot().and_then(|spot| self.under(spot));
        let motion = MotionEvent {
            location: self.cursor.at,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        let pointer = self.pointer.clone();
        pointer.motion(self, under, &motion);
        pointer.frame(self);
    }

    fn show_pointer(&mut self) {
        self.touch_pointer_screen();
        if self.cursor.moved.replace(Instant::now()).is_some() {
            return;
        }
        let hiding = self
            .handle
            .insert_source(Timer::from_duration(REST), |_, (), state| {
                let left = state
                    .cursor
                    .moved
                    .map(|moved| REST.saturating_sub(moved.elapsed()));
                match left {
                    Some(left) if !left.is_zero() => TimeoutAction::ToDuration(left),
                    _ => {
                        state.cursor.moved = None;
                        state.touch_pointer_screen();
                        TimeoutAction::Drop
                    }
                }
            });
        if let Err(error) = hiding {
            eprintln!("zestlogin: the pointer is not hidden: {error}");
        }
    }
}

fn scroll<I: InputBackend>(event: &I::PointerAxisEvent) -> AxisFrame {
    let source = event.source();
    let mut frame = AxisFrame::new(Event::time_msec(event)).source(source);
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let steps = event.amount_v120(axis);
        let amount = event
            .amount(axis)
            .unwrap_or_else(|| steps.unwrap_or(0.0) * 15.0 / 120.0);
        if amount != 0.0 {
            frame = frame.value(axis, amount);
            if let Some(steps) = steps {
                #[allow(clippy::cast_possible_truncation)]
                let steps = steps as i32;
                frame = frame.v120(axis, steps);
            }
        } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
            frame = frame.stop(axis);
        }
    }
    frame
}
