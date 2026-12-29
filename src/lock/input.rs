use super::Lock;
use crate::app::Message;
use crate::keyboard::layouts_of;
use iced::keyboard::key::{Code, Named, NativeCode, Physical};
use iced::keyboard::{self, Key, Location};
use iced::mouse::{self, Button, Cursor, Interaction, ScrollDelta};
use iced::window::Id;
use iced::{Event, Point, touch};
use smithay_client_toolkit::reexports::calloop::LoopHandle;
use smithay_client_toolkit::reexports::client::protocol::wl_keyboard::WlKeyboard;
use smithay_client_toolkit::reexports::client::protocol::wl_pointer::WlPointer;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::protocol::wl_touch::WlTouch;
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE,
    CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use std::collections::BTreeMap;

const XKB_OFFSET: u32 = 8;
const KEY_A: u32 = 30;
const KEY_V: u32 = 47;

pub struct Input {
    handle: LoopHandle<'static, Lock>,
    keyboard: Option<(WlSeat, WlKeyboard)>,
    pointer: Option<(WlSeat, ThemedPointer)>,
    touch: Option<(WlSeat, WlTouch)>,
    fingers: BTreeMap<i32, (Id, Point)>,
    modifiers: keyboard::Modifiers,
    at: Option<(Id, Point)>,
    icon: Option<Interaction>,
}

impl Input {
    pub fn new(handle: LoopHandle<'static, Lock>) -> Self {
        Self {
            handle,
            keyboard: None,
            pointer: None,
            touch: None,
            fingers: BTreeMap::new(),
            modifiers: keyboard::Modifiers::empty(),
            at: None,
            icon: None,
        }
    }

    pub fn cursor(&self, id: Id) -> Cursor {
        match self.at {
            Some((over, point)) if over == id => Cursor::Available(point),
            _ => Cursor::Unavailable,
        }
    }

    pub fn keep(&mut self, is_there: impl Fn(Id) -> bool) {
        self.at = self.at.filter(|(id, _)| is_there(*id));
        self.fingers.retain(|_, (id, _)| is_there(*id));
    }

    pub fn point_at(&mut self, connection: &Connection, id: Id, interaction: Interaction) {
        if self.at.is_none_or(|(over, _)| over != id) || self.icon == Some(interaction) {
            return;
        }
        let Some((_, pointer)) = &self.pointer else {
            return;
        };
        let shown = match icon(interaction) {
            Some(icon) => pointer.set_cursor(connection, icon),
            None => pointer.hide_cursor(),
        };
        if shown.is_ok() {
            self.icon = Some(interaction);
        }
    }
}

fn icon(interaction: Interaction) -> Option<CursorIcon> {
    Some(match interaction {
        Interaction::Hidden => return None,
        Interaction::Pointer => CursorIcon::Pointer,
        Interaction::Text => CursorIcon::Text,
        Interaction::Progress => CursorIcon::Progress,
        Interaction::Wait => CursorIcon::Wait,
        Interaction::Move => CursorIcon::Move,
        Interaction::NotAllowed => CursorIcon::NotAllowed,
        Interaction::Grab => CursorIcon::Grab,
        Interaction::Grabbing => CursorIcon::Grabbing,
        _ => CursorIcon::Default,
    })
}

fn named(keysym: Keysym) -> Option<Named> {
    Some(match keysym {
        Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter => Named::Enter,
        Keysym::Escape => Named::Escape,
        Keysym::BackSpace => Named::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Named::Delete,
        Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::KP_Tab => Named::Tab,
        Keysym::space | Keysym::KP_Space => Named::Space,
        Keysym::Left | Keysym::KP_Left => Named::ArrowLeft,
        Keysym::Right | Keysym::KP_Right => Named::ArrowRight,
        Keysym::Up | Keysym::KP_Up => Named::ArrowUp,
        Keysym::Down | Keysym::KP_Down => Named::ArrowDown,
        Keysym::Home | Keysym::KP_Home => Named::Home,
        Keysym::End | Keysym::KP_End => Named::End,
        Keysym::Caps_Lock => Named::CapsLock,
        Keysym::Shift_L | Keysym::Shift_R => Named::Shift,
        Keysym::Control_L | Keysym::Control_R => Named::Control,
        Keysym::Alt_L | Keysym::Alt_R => Named::Alt,
        Keysym::Super_L | Keysym::Super_R => Named::Super,
        Keysym::F1 => Named::F1,
        Keysym::F2 => Named::F2,
        Keysym::F3 => Named::F3,
        Keysym::F4 => Named::F4,
        Keysym::F5 => Named::F5,
        Keysym::F6 => Named::F6,
        Keysym::F7 => Named::F7,
        Keysym::F8 => Named::F8,
        Keysym::F9 => Named::F9,
        Keysym::F10 => Named::F10,
        Keysym::F11 => Named::F11,
        Keysym::F12 => Named::F12,
        _ => return None,
    })
}

fn keys(keysym: Keysym) -> (Key, Key) {
    if let Some(named) = named(keysym) {
        return (Key::Named(named), Key::Named(named));
    }
    let Some(letter) = keysym.key_char().filter(|letter| !letter.is_control()) else {
        return (Key::Unidentified, Key::Unidentified);
    };
    let small: String = letter.to_lowercase().collect();
    (
        Key::Character(small.into()),
        Key::Character(letter.to_string().into()),
    )
}

fn physical(code: u32) -> Physical {
    match code {
        KEY_A => Physical::Code(Code::KeyA),
        KEY_V => Physical::Code(Code::KeyV),
        _ => Physical::Unidentified(NativeCode::Xkb(code + XKB_OFFSET)),
    }
}

fn pressed(event: KeyEvent, modifiers: keyboard::Modifiers, repeat: bool) -> Event {
    let (key, modified_key) = keys(event.keysym);
    Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modified_key,
        physical_key: physical(event.raw_code),
        location: Location::Standard,
        modifiers,
        text: event.utf8.map(Into::into),
        repeat,
    })
}

fn released(event: &KeyEvent, modifiers: keyboard::Modifiers) -> Event {
    let (key, modified_key) = keys(event.keysym);
    Event::Keyboard(keyboard::Event::KeyReleased {
        key,
        modified_key,
        physical_key: physical(event.raw_code),
        location: Location::Standard,
        modifiers,
    })
}

fn name(finger: i32) -> touch::Finger {
    touch::Finger(u64::from(finger.cast_unsigned()))
}

fn button(code: u32) -> Button {
    match code {
        BTN_LEFT => Button::Left,
        BTN_RIGHT => Button::Right,
        BTN_MIDDLE => Button::Middle,
        BTN_BACK | BTN_SIDE => Button::Back,
        BTN_FORWARD | BTN_EXTRA => Button::Forward,
        other => Button::Other(other as u16),
    }
}

fn scrolled(horizontal: &AxisScroll, vertical: &AxisScroll) -> ScrollDelta {
    let steps = |axis: &AxisScroll| {
        if axis.value120 == 0 {
            axis.discrete as f32
        } else {
            axis.value120 as f32 / 120.0
        }
    };
    let (x, y) = (steps(horizontal), steps(vertical));
    if x == 0.0 && y == 0.0 {
        ScrollDelta::Pixels {
            x: -horizontal.absolute as f32,
            y: -vertical.absolute as f32,
        }
    } else {
        ScrollDelta::Lines { x: -x, y: -y }
    }
}

impl Lock {
    fn type_in(&mut self, event: Event) {
        if let Some(id) = self.shell.main() {
            self.events.push((id, event));
        }
    }
}

impl KeyboardHandler for Lock {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.type_in(pressed(event, self.input.modifiers, false));
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.type_in(pressed(event, self.input.modifiers, true));
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        let layouts = layouts_of(keymap.as_string());
        self.messages.push(Message::Layouts(layouts));
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.type_in(released(&event, self.input.modifiers));
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        held: Modifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        self.messages.push(Message::Layout(layout as usize));
        let mut modifiers = keyboard::Modifiers::empty();
        modifiers.set(keyboard::Modifiers::SHIFT, held.shift);
        modifiers.set(keyboard::Modifiers::CTRL, held.ctrl);
        modifiers.set(keyboard::Modifiers::ALT, held.alt);
        modifiers.set(keyboard::Modifiers::LOGO, held.logo);
        self.input.modifiers = modifiers;
        self.type_in(Event::Keyboard(keyboard::Event::ModifiersChanged(
            modifiers,
        )));
    }
}

impl Lock {
    fn touch(&mut self, id: Id, event: touch::Event) {
        self.events.push((id, Event::Touch(event)));
    }
}

impl TouchHandler for Lock {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        _: u32,
        surface: WlSurface,
        finger: i32,
        (x, y): (f64, f64),
    ) {
        let Some(id) = self.at_surface(&surface) else {
            return;
        };
        let position = Point::new(x as f32, y as f32);
        self.input.fingers.insert(finger, (id, position));
        self.input.at = Some((id, position));
        self.touch(
            id,
            touch::Event::FingerPressed {
                id: name(finger),
                position,
            },
        );
    }

    fn up(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        _: u32,
        finger: i32,
    ) {
        if let Some((id, position)) = self.input.fingers.remove(&finger) {
            self.touch(
                id,
                touch::Event::FingerLifted {
                    id: name(finger),
                    position,
                },
            );
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        finger: i32,
        (x, y): (f64, f64),
    ) {
        let position = Point::new(x as f32, y as f32);
        let Some((id, at)) = self.input.fingers.get_mut(&finger) else {
            return;
        };
        *at = position;
        let id = *id;
        self.input.at = Some((id, position));
        self.touch(
            id,
            touch::Event::FingerMoved {
                id: name(finger),
                position,
            },
        );
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: i32, _: f64) {}

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
        for (finger, (id, position)) in std::mem::take(&mut self.input.fingers) {
            self.touch(
                id,
                touch::Event::FingerLost {
                    id: name(finger),
                    position,
                },
            );
        }
    }
}

impl PointerHandler for Lock {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(id) = self.at_surface(&event.surface) else {
                continue;
            };
            let position = Point::new(event.position.0 as f32, event.position.1 as f32);
            let mut push = |event| self.events.push((id, Event::Mouse(event)));
            match &event.kind {
                PointerEventKind::Enter { .. } => {
                    self.input.at = Some((id, position));
                    self.input.icon = None;
                    push(mouse::Event::CursorEntered);
                    push(mouse::Event::CursorMoved { position });
                }
                PointerEventKind::Leave { .. } => {
                    if self.input.at.is_some_and(|(over, _)| over == id) {
                        self.input.at = None;
                    }
                    push(mouse::Event::CursorLeft);
                }
                PointerEventKind::Motion { .. } => {
                    self.input.at = Some((id, position));
                    push(mouse::Event::CursorMoved { position });
                }
                PointerEventKind::Press { button: code, .. } => {
                    push(mouse::Event::ButtonPressed(button(*code)));
                }
                PointerEventKind::Release { button: code, .. } => {
                    push(mouse::Event::ButtonReleased(button(*code)));
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => push(mouse::Event::WheelScrolled {
                    delta: scrolled(horizontal, vertical),
                }),
            }
        }
    }
}

impl SeatHandler for Lock {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard if self.input.keyboard.is_none() => {
                let handle = self.input.handle.clone();
                let repeat = Box::new(|lock: &mut Self, _: &WlKeyboard, event: KeyEvent| {
                    let modifiers = lock.input.modifiers;
                    lock.type_in(pressed(event, modifiers, true));
                });
                match self
                    .seats
                    .get_keyboard_with_repeat(queue, &seat, None, handle, repeat)
                {
                    Ok(keyboard) => self.input.keyboard = Some((seat, keyboard)),
                    Err(error) => eprintln!("zestlogin: the keyboard does not work: {error}"),
                }
            }
            Capability::Pointer if self.input.pointer.is_none() => {
                let surface = self.compositor.create_surface(queue);
                let shm = self.shm.wl_shm();
                match self.seats.get_pointer_with_theme::<_, ()>(
                    queue,
                    &seat,
                    shm,
                    surface,
                    ThemeSpec::System,
                ) {
                    Ok(pointer) => self.input.pointer = Some((seat, pointer)),
                    Err(error) => eprintln!("zestlogin: the pointer does not work: {error}"),
                }
            }
            Capability::Touch if self.input.touch.is_none() => {
                match self.seats.get_touch(queue, &seat) {
                    Ok(touch) => self.input.touch = Some((seat, touch)),
                    Err(error) => eprintln!("zestlogin: touch does not work: {error}"),
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if let Some((_, keyboard)) =
                    self.input.keyboard.take_if(|(owner, _)| *owner == seat)
                {
                    keyboard.release();
                }
            }
            Capability::Pointer => {
                self.input.pointer.take_if(|(owner, _)| *owner == seat);
                self.input.at = None;
            }
            Capability::Touch => {
                if let Some((_, touch)) = self.input.touch.take_if(|(owner, _)| *owner == seat) {
                    touch.release();
                }
                self.input.fingers.clear();
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, connection: &Connection, queue: &QueueHandle<Self>, seat: WlSeat) {
        for capability in [Capability::Keyboard, Capability::Pointer, Capability::Touch] {
            self.remove_capability(connection, queue, seat.clone(), capability);
        }
    }
}
