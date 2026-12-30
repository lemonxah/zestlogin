#![allow(unsafe_code)]

mod input;
mod screen;

use crate::app::Message;
use crate::config::Config;
use crate::control::{self, Answer};
use crate::conversation::Connect;
use crate::screens::{self, Monitor, Rows};
use crate::sessions::Folders;
use crate::shell::{self, Owner, Setup, Shell};
use crate::worker::{self, Role};
use crate::{sessions, users};
use iced::advanced::graphics::compositor::{self, Compositor, SurfaceError};
use iced::advanced::graphics::{self, Antialiasing, Settings};
use iced::advanced::subscription::{self, into_recipes};
use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::Outcome;
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use iced::theme::Base;
use iced::window::{self, Id};
use iced::{Event, Size, Task, Theme, event, executor};
use iced_runtime::Action;
use iced_runtime::futures::Runtime;
use iced_runtime::window::Action as Wish;
use input::Input;
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use screen::{Handle, Scaled, Screen};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputInfo, OutputState};
use smithay_client_toolkit::reexports::calloop::{EventLoop, channel};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::wl_output::{Transform, WlOutput};
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

const RULES: [&str; 2] = ["/etc/pam.d", "/usr/lib/pam.d"];
const AGAIN: Duration = Duration::from_secs(1);
const TRIES: usize = 3;

type Graphics = <iced::Renderer as compositor::Default>::Compositor;
type Work = Runtime<executor::Default, UnboundedSender<Action<Message>>, Action<Message>>;

enum Heard {
    Action(Action<Message>),
    Told(Answer),
    Redraw,
}

struct Notifier(channel::Sender<Heard>);

impl graphics::shell::Notifier for Notifier {
    fn request_redraw(&self) {
        let _ = self.0.send(Heard::Redraw);
    }

    fn invalidate_layout(&self) {
        let _ = self.0.send(Heard::Redraw);
    }
}

struct Plain;

impl<I: Proxy> Dispatch2<I, Lock> for Plain {
    fn event(&self, _: &mut Lock, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<Lock>) {}
}

struct Lock {
    connection: Connection,
    queue: QueueHandle<Self>,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    shm: Shm,
    viewporter: WpViewporter,
    fractions: Option<WpFractionalScaleManagerV1>,
    input: Input,
    screens: BTreeMap<Id, Screen>,
    shell: Shell,
    runtime: Work,
    graphics: Graphics,
    notifier: channel::Sender<Heard>,
    rebuilt: Option<Instant>,
    session: SessionLock,
    service: Option<Arc<control::Lock>>,
    gate: Arc<Gate>,
    events: Vec<(Id, Event)>,
    messages: Vec<Message>,
    operations: Vec<Box<dyn Operation>>,
    moved_outputs: bool,
    is_accepted: bool,
    ended: Option<Result<(), String>>,
    report: Option<Child>,
}

#[derive(Default)]
struct Gate {
    is_open: Mutex<bool>,
    opens: Condvar,
}

impl Gate {
    fn open(&self) {
        *self.is_open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.opens.notify_all();
    }

    fn wait(&self) {
        let is_open = self.is_open.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.opens.wait_while(is_open, |is_open| !*is_open));
    }
}

fn register(notifier: &channel::Sender<Heard>) -> Option<Arc<control::Lock>> {
    if !control::can_switch() {
        return None;
    }
    let told = notifier.clone();
    control::Lock::register(
        move |answer| {
            let _ = told.send(Heard::Told(answer));
        },
        || eprintln!("zestlogin: the login service has gone. Another user cannot log in now"),
    )
    .inspect_err(|error| eprintln!("zestlogin: another user cannot log in: {error}"))
    .ok()
    .map(Arc::new)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn run(file: &Path) -> Result<(), String> {
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)?;
    let rules = RULES.map(|folder| Path::new(folder).join(worker::LOCK));
    if !rules.iter().any(|rules| rules.is_file()) {
        let [first, second] = rules.map(|rules| rules.display().to_string());
        return Err(format!(
            "the screen is not locked, because the password could not be checked: {first} and {second} are missing"
        ));
    }
    with(Config::load(file), Arc::new(check))
}

fn check() -> std::io::Result<UnixStream> {
    let (ours, theirs) = UnixStream::pair()?;
    let mut child = Command::new("/proc/self/exe")
        .arg0("zestlogin")
        .args(["worker", Role::Unlock.name()])
        .stdin(OwnedFd::from(theirs))
        .stdout(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(ours)
}

fn report(is_locked: bool) -> Option<Child> {
    Command::new("busctl")
        .args(["--system", "--timeout=2", "call"])
        .args([
            "org.freedesktop.login1",
            "/org/freedesktop/login1/session/auto",
            "org.freedesktop.login1.Session",
            "SetLockedHint",
            "b",
        ])
        .arg(is_locked.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .inspect_err(|error| eprintln!("busctl: {error}"))
        .ok()
}

fn owner(config: &Config) -> Result<Owner, String> {
    let known = sessions::list(&Folders::of(config), &shell::search_path());
    let read = |name: &str| std::env::var(name).unwrap_or_default();
    Ok(Owner {
        user: users::own()?,
        session: sessions::running(
            known,
            &read("DESKTOP_SESSION"),
            &read("XDG_CURRENT_DESKTOP"),
        ),
    })
}

fn graphics(
    runtime: &mut Work,
    notifier: &channel::Sender<Heard>,
    handle: Handle,
) -> Result<Graphics, String> {
    let settings = Settings {
        antialiasing: Some(Antialiasing::MSAAx4),
        vsync: false,
        ..Settings::default()
    };
    let shell = graphics::Shell::new(Notifier(notifier.clone()));
    let made = Graphics::new(settings, handle.clone(), handle, shell);
    runtime.block_on(made).map_err(text)
}

pub fn with(config: Config, connect: Connect) -> Result<(), String> {
    let owner = owner(&config)?;
    let gate = Arc::new(Gate::default());
    let waiting = gate.clone();
    let connect: Connect = Arc::new(move || {
        waiting.wait();
        connect()
    });
    let connection = Connection::connect_to_env().map_err(text)?;
    let (globals, mut arriving) = registry_queue_init::<Lock>(&connection).map_err(text)?;
    let queue = arriving.handle();
    let missing = |what: &str| format!("the compositor does not have {what}");
    let compositor =
        CompositorState::bind(&globals, &queue).map_err(|_| missing("wl_compositor"))?;
    let shm = Shm::bind(&globals, &queue).map_err(|_| missing("wl_shm"))?;
    let viewporter = globals
        .bind(&queue, 1..=1, Plain)
        .map_err(|_| missing("wp_viewporter"))?;
    let locks = SessionLockState::new(&globals, &queue);
    let mut events: EventLoop<'static, Lock> = EventLoop::try_new().map_err(text)?;
    let executor = executor::Default::new().map_err(text)?;
    let (tell, mut told) = unbounded();
    let (notifier, heard) = channel::channel();
    let passing = notifier.clone();
    executor.spawn(async move {
        while let Some(action) = told.next().await {
            if passing.send(Heard::Action(action)).is_err() {
                return;
            }
        }
    });
    let mut runtime = Work::new(executor, tell);
    let probe = compositor.create_surface(&queue);
    let handle = Handle::new(&connection, &probe);
    let graphics = graphics(&mut runtime, &notifier, handle)?;
    let service = register(&notifier);
    let (shell, first) = runtime.enter(|| {
        Shell::new(Setup {
            config,
            connect,
            monitors: Rows::new(),
            changes: None,
            link: None,
            state: None,
            owner: Some(owner),
            switch: service.clone(),
            ended: None,
            is_guest: false,
            demo: false,
            layout: None,
        })
    });
    let session = locks
        .lock(&queue)
        .map_err(|_| missing("ext_session_lock_manager_v1"))?;
    let mut lock = Lock {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &queue),
        seats: SeatState::new(&globals, &queue),
        shm,
        viewporter,
        fractions: globals.bind(&queue, 1..=1, Plain).ok(),
        compositor,
        connection: connection.clone(),
        queue,
        input: Input::new(events.handle()),
        screens: BTreeMap::new(),
        shell,
        runtime,
        graphics,
        notifier,
        rebuilt: None,
        session,
        service,
        gate,
        events: Vec::new(),
        messages: Vec::new(),
        operations: Vec::new(),
        moved_outputs: true,
        is_accepted: false,
        ended: None,
        report: None,
    };
    lock.start(first);
    lock.follow();
    arriving.roundtrip(&mut lock).map_err(text)?;
    arriving.roundtrip(&mut lock).map_err(text)?;
    probe.destroy();
    let source = WaylandSource::new(connection.clone(), arriving);
    source.insert(events.handle()).map_err(text)?;
    events
        .handle()
        .insert_source(heard, |event, (), lock| {
            if let channel::Event::Msg(heard) = event {
                lock.hear(heard);
            }
        })
        .map_err(text)?;
    while lock.ended.is_none() {
        lock.turn();
        events.dispatch(lock.rest(), &mut lock).map_err(text)?;
        if lock.is_accepted && lock.session.is_locked() {
            lock.session.unlock();
            lock.ended = Some(Ok(()));
        }
    }
    lock.screens.clear();
    connection.roundtrip().map_err(text)?;
    if let Some(mut locked) = lock.report.take() {
        let _ = locked.wait();
        if let Some(mut unlocked) = report(false) {
            let _ = unlocked.wait();
        }
    }
    lock.ended.unwrap_or(Ok(()))
}

fn monitor(info: &OutputInfo) -> Option<Monitor> {
    let (width, height) = info.logical_size?;
    let (x, y) = info.logical_position.unwrap_or(info.location);
    let mode = info.modes.iter().find(|mode| mode.current)?;
    let turned = matches!(
        info.transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    );
    let across = if turned {
        mode.dimensions.1
    } else {
        mode.dimensions.0
    };
    (width > 0 && height > 0).then(|| Monitor {
        name: info.name.clone().unwrap_or_else(|| info.id.to_string()),
        width: width as f32,
        height: height as f32,
        x: x as f32,
        y: y as f32,
        scale: across as f32 / width as f32,
    })
}

impl Lock {
    fn hear(&mut self, heard: Heard) {
        match heard {
            Heard::Redraw => self.soil(),
            Heard::Action(Action::Output(message)) => self.messages.push(message),
            Heard::Action(Action::Widget(operation)) => self.operations.push(operation),
            Heard::Action(Action::Window(Wish::Open(id, _, opened))) => {
                let _ = opened.send(id);
            }
            Heard::Action(Action::Window(Wish::GetSize(id, answer))) => {
                if let Some(size) = self.screens.get(&id).and_then(|screen| screen.size) {
                    let _ = answer.send(size);
                }
            }
            Heard::Action(Action::Exit) | Heard::Told(Answer::Open) => self.is_accepted = true,
            Heard::Told(Answer::Refused(reason)) => self.messages.push(Message::Failed(reason)),
            Heard::Told(_) => {}
            Heard::Action(_) => {}
        }
    }

    fn soil(&mut self) {
        for screen in self.screens.values_mut() {
            screen.is_dirty = true;
        }
    }

    fn start(&mut self, task: Task<Message>) {
        if let Some(actions) = iced_runtime::task::into_stream(task) {
            self.runtime.run(actions);
        }
    }

    fn follow(&mut self) {
        let recipes = self
            .runtime
            .enter(|| into_recipes(self.shell.subscription().map(Action::Output)));
        self.runtime.track(recipes);
    }

    fn update(&mut self, messages: Vec<Message>) {
        if messages.is_empty() {
            return;
        }
        for message in messages {
            let task = self.runtime.enter(|| self.shell.update(message));
            self.start(task);
        }
        self.follow();
        self.soil();
    }

    fn monitors(&self) -> Vec<(Monitor, WlOutput)> {
        let mut found: Vec<_> = self
            .outputs
            .outputs()
            .filter_map(|output| Some((monitor(&self.outputs.info(&output)?)?, output)))
            .collect();
        let edge = |of: fn(&Monitor) -> f32| {
            let least = found.iter().map(|(monitor, _)| of(monitor));
            least.reduce(f32::min).unwrap_or_default()
        };
        let (left, top) = (edge(|monitor| monitor.x), edge(|monitor| monitor.y));
        for (monitor, _) in &mut found {
            monitor.x -= left;
            monitor.y -= top;
        }
        found.sort_by(|(one, _), (other, _)| one.x.total_cmp(&other.x));
        found
    }

    fn cover(&mut self) {
        let monitors = self.monitors();
        let row: Vec<_> = monitors
            .iter()
            .map(|(monitor, _)| monitor.clone())
            .collect();
        let rows = if row.is_empty() { vec![] } else { vec![row] };
        self.update(vec![Message::Monitors(rows)]);
        let titles = self.shell.titles();
        self.screens.retain(|id, _| titles.contains_key(id));
        let wanted: Vec<_> = titles
            .iter()
            .map(|(id, title)| {
                let output = monitors
                    .iter()
                    .find(|(monitor, _)| Some(monitor.name.as_str()) == screens::monitor_of(title))
                    .map(|(_, output)| output.clone());
                (*id, output)
            })
            .collect();
        for (id, output) in &wanted {
            let screen = self.screens.entry(*id).or_default();
            if screen.output != *output {
                screen.uncover();
            }
        }
        for (id, output) in wanted {
            let Some(output) = output else {
                continue;
            };
            let Some(screen) = self.screens.get_mut(&id) else {
                continue;
            };
            if screen.output.is_some() {
                continue;
            }
            let surface = self.compositor.create_surface(&self.queue);
            let viewport = self.viewporter.get_viewport(&surface, &self.queue, Plain);
            let fraction = self.fractions.as_ref().map(|fractions| {
                fractions.get_fractional_scale(&surface, &self.queue, Scaled(surface.clone()))
            });
            let cover = self
                .session
                .create_lock_surface(surface, &output, &self.queue);
            screen.cover(output, cover, viewport, fraction);
        }
        let screens = &self.screens;
        self.input.keep(|id| screens.contains_key(&id));
    }

    fn at_surface(&self, surface: &WlSurface) -> Option<Id> {
        self.screens
            .iter()
            .find(|(_, screen)| screen.surface() == Some(surface))
            .map(|(id, _)| *id)
    }

    fn turn(&mut self) {
        for _ in 0..TRIES {
            if std::mem::take(&mut self.moved_outputs) {
                self.cover();
            }
            let messages = std::mem::take(&mut self.messages);
            self.update(messages);
            self.operate();
            self.pass_on();
            if self.messages.is_empty() {
                break;
            }
        }
        let now = Instant::now();
        let ready: Vec<_> = self
            .screens
            .iter()
            .filter(|(_, screen)| screen.is_due(now))
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            self.draw(id);
        }
    }

    fn rest(&self) -> Option<Duration> {
        if !self.messages.is_empty() || self.moved_outputs {
            return Some(Duration::ZERO);
        }
        let now = Instant::now();
        self.screens
            .values()
            .filter_map(|screen| screen.next(now))
            .min()
    }

    fn operate(&mut self) {
        let main = self.shell.main();
        let Some((id, screen)) = main.and_then(|id| Some((id, self.screens.get_mut(&id)?))) else {
            return;
        };
        if screen.size.is_none() || self.operations.is_empty() {
            return;
        }
        let shell = &self.shell;
        for operation in std::mem::take(&mut self.operations) {
            let mut next = Some(operation);
            while let Some(mut operation) = next.take() {
                screen.show(&mut self.graphics, shell.view(id), |ui, renderer| {
                    ui.operate(renderer, operation.as_mut());
                });
                if let Outcome::Chain(following) = operation.finish() {
                    next = Some(following);
                }
            }
        }
        screen.is_dirty = true;
    }

    fn pass_on(&mut self) {
        let mut waiting = std::mem::take(&mut self.events);
        while let Some((id, _)) = waiting.first() {
            let id = *id;
            let end = waiting.iter().take_while(|(other, _)| *other == id).count();
            let events: Vec<_> = waiting.drain(..end).map(|(_, event)| event).collect();
            let Some(screen) = self
                .screens
                .get_mut(&id)
                .filter(|screen| screen.size.is_some())
            else {
                continue;
            };
            let mut messages = Vec::new();
            let statuses = screen.update(
                &mut self.graphics,
                self.shell.view(id),
                &events,
                self.input.cursor(id),
                &mut messages,
            );
            let interaction = screen.interaction;
            self.input.point_at(&self.connection, id, interaction);
            for (event, status) in events.into_iter().zip(statuses) {
                self.broadcast(id, event, status);
            }
            self.update(messages);
        }
    }

    fn broadcast(&mut self, window: Id, event: Event, status: event::Status) {
        self.runtime.broadcast(subscription::Event::Interaction {
            window,
            event,
            status,
        });
    }

    fn draw(&mut self, id: Id) {
        let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
        let cursor = self.input.cursor(id);
        let theme = Theme::Dark;
        let style = theme.base();
        for _ in 0..TRIES {
            let Some(screen) = self.screens.get_mut(&id) else {
                return;
            };
            let messages = screen.draw(
                &mut self.graphics,
                self.shell.view(id),
                &redraw,
                cursor,
                (&theme, style.text_color),
            );
            if messages.is_empty() {
                break;
            }
            self.update(messages);
        }
        let Some(screen) = self.screens.get_mut(&id) else {
            return;
        };
        let shown = screen.present(
            &mut self.graphics,
            style.background_color,
            &self.connection,
            &self.queue,
        );
        let interaction = screen.interaction;
        self.input.point_at(&self.connection, id, interaction);
        self.broadcast(id, redraw, event::Status::Ignored);
        match shown {
            Ok(()) => {}
            Err(SurfaceError::Timeout | SurfaceError::Outdated | SurfaceError::Lost) => {
                if let Some(screen) = self.screens.get_mut(&id) {
                    screen.try_later();
                }
            }
            Err(error) => {
                eprintln!("zestlogin: a frame is not shown: {error}");
                self.rebuild(id);
            }
        }
    }

    fn rebuild(&mut self, id: Id) {
        let now = Instant::now();
        if let Some(screen) = self.screens.get_mut(&id) {
            screen.try_later();
        }
        if self.rebuilt.is_some_and(|last| now < last + AGAIN) {
            return;
        }
        self.rebuilt = Some(now);
        let surface = self.screens.get(&id).and_then(Screen::surface);
        let Some(handle) = surface.map(|surface| Handle::new(&self.connection, surface)) else {
            return;
        };
        for screen in self.screens.values_mut() {
            screen.forget_graphics();
        }
        match graphics(&mut self.runtime, &self.notifier, handle) {
            Ok(graphics) => self.graphics = graphics,
            Err(error) => eprintln!("zestlogin: the graphics do not start again: {error}"),
        }
    }
}

impl SessionLockHandler for Lock {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.gate.open();
        self.report = report(true);
        if let Some(Err(error)) = self.service.as_ref().map(|service| service.say_locked()) {
            eprintln!("zestlogin: another user cannot log in: {error}");
        }
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, session: SessionLock) {
        self.ended = Some(if session.is_locked() {
            session.unlock();
            Err("the compositor has ended the lock".into())
        } else {
            Err(
                "the compositor does not lock the screen. Another program may have locked it"
                    .into(),
            )
        });
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.at_surface(surface.wl_surface()) else {
            return;
        };
        let Some(screen) = self.screens.get_mut(&id) else {
            return;
        };
        let (width, height) = configure.new_size;
        let size = Size::new(width.max(1) as f32, height.max(1) as f32);
        let event = if screen.size.is_none() {
            window::Event::Opened {
                position: None,
                size,
            }
        } else {
            window::Event::Resized(size)
        };
        screen.size = Some(size);
        screen.waits = false;
        screen.is_dirty = true;
        self.events.push((id, Event::Window(event)));
    }
}

impl CompositorHandler for Lock {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        scale: i32,
    ) {
        if self.fractions.is_none() {
            self.use_scale(surface, scale as f32);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        let id = self.at_surface(surface);
        if let Some(screen) = id.and_then(|id| self.screens.get_mut(&id)) {
            screen.waits = false;
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl Lock {
    fn use_scale(&mut self, surface: &WlSurface, scale: f32) {
        let id = self.at_surface(surface);
        if let Some(screen) = id.and_then(|id| self.screens.get_mut(&id))
            && screen.scale != scale
        {
            screen.scale = scale;
            screen.is_dirty = true;
        }
    }
}

impl OutputHandler for Lock {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.moved_outputs = true;
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.moved_outputs = true;
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        for screen in self.screens.values_mut() {
            if screen.output.as_ref() == Some(&output) {
                screen.uncover();
            }
        }
        self.moved_outputs = true;
    }
}

impl ShmHandler for Lock {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Lock {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

delegate_registry!(Lock);
delegate_dispatch2!(Lock);
