use crate::layout::{self, Area};
use crate::protocols::has_picture;
use crate::state::State;
use crate::text;
use smithay::backend::allocator::Fourcc;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::drm::compositor::{FrameFlags, PrimaryPlaneElement};
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements};
use smithay::backend::drm::{DrmDevice, DrmDeviceFd, DrmEvent, DrmNode, NodeType};
use smithay::backend::egl::{EGLDevice, EGLDisplay};
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::multigpu::gbm::GbmGlesBackend;
use smithay::backend::renderer::multigpu::{GpuManager, MultiRenderer};
use smithay::backend::session::Session;
use smithay::backend::session::libseat::{LibSeatSession, LibSeatSessionNotifier};
use smithay::backend::udev::{UdevBackend, UdevEvent, primary_gpu};
use smithay::output::{Mode, Output, PhysicalProperties, Scale as OutputScale, Subpixel};
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::drm::control::{
    Device as _, ModeTypeFlags, ResourceHandle, connector, crtc, property,
};
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{DeviceFd, Logical, Physical, Point, Size};
use smithay::wayland::dmabuf::DmabufFeedbackBuilder;
use smithay::wayland::drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd};
use smithay_drm_extras::drm_scanner::{DrmScanEvent, DrmScanner};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zestlogin::arrangement::Arrangement;
use zestlogin::config::Picture;
use zestlogin::screens::{Monitor, Rows, Told};

type Api = GbmGlesBackend<GlesRenderer, DrmDeviceFd>;
type Renderer<'a> = MultiRenderer<'a, 'a, Api, Api>;
type Element<'a> = WaylandSurfaceRenderElement<Renderer<'a>>;
type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type Drawing = DrmOutput<Allocator, Exporter, (), DrmDeviceFd>;
type Manager = DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>;

pub type Spot = (DrmNode, crtc::Handle);

const EMPTY: [f32; 4] = [0.063, 0.071, 0.086, 1.0];
const FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Abgr8888];
const PATIENCE: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(200);
const BUILT_IN: [&str; 3] = ["eDP", "LVDS", "DSI"];
const LEFT_BY_SESSIONS: [&str; 5] = [
    "HDR_OUTPUT_METADATA",
    "Colorspace",
    "CTM",
    "DEGAMMA_LUT",
    "GAMMA_LUT",
];

struct Device {
    manager: Manager,
    scanner: DrmScanner,
    render_node: Option<DrmNode>,
    token: RegistrationToken,
}

pub struct Screen {
    pub name: String,
    pub output: Output,
    pub area: Area,
    pub changed: bool,
    drawing: Drawing,
    connector: connector::Handle,
    global: GlobalId,
    waiting: bool,
    dark: bool,
    frame: Duration,
    problem: Option<String>,
}

impl Screen {
    pub fn scale(&self) -> f64 {
        self.output.current_scale().fractional_scale()
    }

    fn size(&self) -> Size<i32, Logical> {
        self.output
            .current_mode()
            .map_or_else(Size::default, |mode| {
                layout::logical_size(mode, self.scale(), self.output.current_transform())
            })
    }
}

pub struct Graphics {
    pub session: LibSeatSession,
    pub active: bool,
    pub active_since: Instant,
    cards: Vec<(u64, PathBuf)>,
    pub primary: Option<DrmNode>,
    pub screens: HashMap<Spot, Screen>,
    order: Vec<Spot>,
    gpus: GpuManager<Api>,
    devices: HashMap<DrmNode, Device>,
}

impl Graphics {
    pub fn new() -> Result<(Self, LibSeatSessionNotifier), String> {
        let (session, notifier) = LibSeatSession::new()
            .map_err(|error| format!("the seat is not given to the login screen: {error}"))?;
        let graphics = Self {
            active: session.is_active(),
            active_since: Instant::now(),
            cards: Vec::new(),
            session,
            primary: None,
            screens: HashMap::new(),
            order: Vec::new(),
            gpus: GpuManager::new(Api::default()).map_err(text)?,
            devices: HashMap::new(),
        };
        Ok((graphics, notifier))
    }

    pub fn areas(&self) -> Vec<Area> {
        self.order
            .iter()
            .filter_map(|spot| Some(self.screens.get(spot)?.area))
            .collect()
    }

    pub fn at(&self, point: Point<f64, Logical>) -> Option<Spot> {
        self.screens
            .iter()
            .find(|(_, screen)| screen.area.to_f64().contains(point))
            .map(|(spot, _)| *spot)
    }

    pub fn named(&self, name: &str) -> Option<Spot> {
        self.screens
            .iter()
            .find(|(_, screen)| screen.name == name)
            .map(|(spot, _)| *spot)
    }

    pub fn panel(&self) -> Option<Spot> {
        self.screens
            .iter()
            .find(|(_, screen)| BUILT_IN.iter().any(|kind| screen.name.starts_with(kind)))
            .map(|(spot, _)| *spot)
    }

    pub fn light(&mut self) {
        for screen in self.screens.values_mut() {
            if std::mem::take(&mut screen.dark) {
                screen.drawing.reset_buffers();
            }
            screen.changed = true;
        }
    }

    fn darken(&mut self) {
        for screen in self.screens.values_mut() {
            if screen.waiting || screen.dark {
                continue;
            }
            screen.dark = true;
            let cleared = screen.drawing.with_compositor(|drawing| drawing.clear());
            if let Err(error) = cleared {
                eprintln!("zestlogin: {} stays on: {error}", screen.name);
            }
        }
    }

    pub fn renderer(&mut self) -> Option<Renderer<'_>> {
        self.gpus.single_renderer(&self.primary?).ok()
    }

    pub fn import(&mut self, surface: &WlSurface) {
        if let Some(primary) = self.primary
            && let Err(error) = self.gpus.early_import(primary, surface)
        {
            eprintln!("zestlogin: a picture of the login screen is not read: {error}");
        }
    }

    pub fn arrange(&mut self, saved: &Arrangement) -> Rows {
        let names: Vec<_> = self
            .screens
            .values()
            .map(|screen| screen.name.as_str())
            .collect();
        let rows: Vec<Vec<Spot>> = saved
            .of(&names)
            .rows
            .iter()
            .map(|row| row.iter().filter_map(|name| self.named(name)).collect())
            .collect();
        let sizes: Vec<Vec<_>> = rows
            .iter()
            .map(|row| row.iter().map(|spot| self.screens[spot].size()).collect())
            .collect();
        let mut areas = layout::in_rows(&sizes).into_iter();
        let mut monitors = Rows::new();
        for row in &rows {
            let mut list = Vec::new();
            for spot in row {
                let (Some(area), Some(screen)) = (areas.next(), self.screens.get_mut(spot)) else {
                    continue;
                };
                screen.area = area;
                screen.changed = true;
                let output = &screen.output;
                output.change_current_state(None, None, None, Some(area.loc));
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                list.push(Monitor {
                    name: screen.name.clone(),
                    width: area.size.w as f32,
                    height: area.size.h as f32,
                    x: area.loc.x as f32,
                    y: area.loc.y as f32,
                    scale: screen.scale() as f32,
                });
            }
            monitors.push(list);
        }
        self.order = rows.into_iter().flatten().collect();
        monitors
    }

    fn add_renderer(
        &mut self,
        node: DrmNode,
        gbm: &GbmDevice<DrmDeviceFd>,
    ) -> Result<DrmNode, String> {
        #[allow(unsafe_code)]
        let display = unsafe { EGLDisplay::new(gbm.clone()) }.map_err(text)?;
        let device = EGLDevice::device_for_display(&display).map_err(text)?;
        let software = device.is_software();
        if software && self.primary.is_some() {
            return Err("it has no hardware rendering".into());
        }
        let render_node = device
            .try_get_render_node()
            .ok()
            .flatten()
            .filter(|_| !software)
            .unwrap_or(node);
        self.gpus
            .as_mut()
            .add_node(render_node, gbm.clone())
            .map_err(text)?;
        if let Err(error) = self.gpus.single_renderer(&render_node) {
            let error = error.to_string();
            self.gpus.as_mut().remove_node(&render_node);
            return Err(error);
        }
        Ok(render_node)
    }

    fn open(&mut self, node: DrmNode, path: &Path) -> Result<OpenDevice, String> {
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
        let file = self.session.open(path, flags).map_err(text)?;
        let file = DrmDeviceFd::new(DeviceFd::from(file));
        let (drm, events) = DrmDevice::new(file.clone(), true).map_err(text)?;
        let gbm = GbmDevice::new(file.clone()).map_err(text)?;
        let render_node = match self.add_renderer(node, &gbm) {
            Ok(render_node) => Some(render_node),
            Err(error) if self.primary.is_none() => return Err(error),
            Err(_) => None,
        };
        let flags = GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT;
        let allocator = match render_node {
            Some(_) => GbmAllocator::new(gbm.clone(), flags),
            None => self
                .devices
                .values()
                .find(|device| device.render_node == self.primary)
                .map(|device| device.manager.allocator().clone())
                .ok_or("there is no graphics card to draw with")?,
        };
        let is_first = self.primary.is_none();
        let primary = *self.primary.get_or_insert(render_node.unwrap_or(node));
        let linear_only = render_node.is_none();
        let formats = {
            let mut renderer = self
                .gpus
                .single_renderer(&render_node.unwrap_or(primary))
                .map_err(text)?;
            let renderer: &mut GlesRenderer = renderer.as_mut();
            let formats = renderer.egl_context().dmabuf_render_formats().clone();
            formats
                .into_iter()
                .filter(|format| {
                    !linear_only || format.modifier == smithay::backend::allocator::Modifier::Linear
                })
                .collect::<Vec<_>>()
        };
        let manager = DrmOutputManager::new(
            drm,
            allocator,
            GbmFramebufferExporter::new(gbm, render_node),
            None,
            FORMATS,
            formats,
        );
        Ok(OpenDevice {
            manager,
            render_node,
            events,
            file,
            is_first,
        })
    }
}

struct OpenDevice {
    manager: Manager,
    render_node: Option<DrmNode>,
    events: smithay::backend::drm::DrmDeviceNotifier,
    file: DrmDeviceFd,
    is_first: bool,
}

fn reset(device: &DrmDevice, handle: impl ResourceHandle) {
    let Ok(properties) = device.get_properties(handle) else {
        return;
    };
    for (id, value) in properties {
        let Ok(info) = device.get_property(id) else {
            continue;
        };
        let name = info.name().to_string_lossy().into_owned();
        let known = LEFT_BY_SESSIONS.contains(&name.as_str());
        let kind = matches!(
            info.value_type(),
            property::ValueType::Blob | property::ValueType::Enum(_)
        );
        if known
            && kind
            && value != 0
            && let Err(error) = device.set_property(handle, id, 0)
        {
            eprintln!("zestlogin: {name} of the last session stays: {error}");
        }
    }
}

fn is_a_headset(device: &DrmDevice, connector: connector::Handle) -> bool {
    device.get_properties(connector).is_ok_and(|properties| {
        properties.into_iter().any(|(id, value)| {
            value != 0
                && device
                    .get_property(id)
                    .is_ok_and(|info| info.name() == c"non-desktop")
        })
    })
}

impl State {
    pub fn start_graphics(&mut self) -> Result<(), String> {
        let seat = self.graphics.session.seat();
        let udev = UdevBackend::new(&seat).map_err(text)?;
        let first = primary_gpu(&seat).ok().flatten();
        let mut cards: Vec<(u64, PathBuf)> = udev
            .device_list()
            .map(|(id, path)| (id, path.to_owned()))
            .collect();
        cards.sort_by_key(|(id, path)| {
            let renders = DrmNode::from_dev_id(*id)
                .ok()
                .and_then(|node| node.node_with_type(NodeType::Render))
                .is_some_and(|node| node.is_ok());
            (!renders, Some(path) != first.as_ref(), path.clone())
        });
        for (id, path) in cards {
            self.add_card(id, &path);
        }
        self.handle
            .insert_source(udev, |event, (), state| match event {
                UdevEvent::Added { device_id, path } => state.add_card(device_id, &path),
                UdevEvent::Changed { device_id } => {
                    if let Ok(node) = DrmNode::from_dev_id(device_id) {
                        state.look_for_monitors(node);
                    }
                }
                UdevEvent::Removed { device_id } => state.remove_card(device_id),
            })
            .map_err(text)?;
        self.handle
            .insert_source(Timer::from_duration(PATIENCE), |_, (), state| {
                if state.graphics.primary.is_none() {
                    if !state.graphics.active {
                        return TimeoutAction::ToDuration(PATIENCE);
                    }
                    state.fail("there is no graphics card that can be used".into());
                }
                TimeoutAction::Drop
            })
            .map_err(text)?;
        Ok(())
    }

    fn add_card(&mut self, id: u64, path: &Path) {
        if !self.graphics.active {
            self.graphics.cards.push((id, path.to_owned()));
            return;
        }
        if let Err(error) = self.try_card(id, path) {
            eprintln!("zestlogin: {} is not used: {error}", path.display());
        }
    }

    fn try_card(&mut self, id: u64, path: &Path) -> Result<(), String> {
        let node = DrmNode::from_dev_id(id).map_err(text)?;
        if self.graphics.devices.contains_key(&node) {
            return Ok(());
        }
        let opened = self.graphics.open(node, path)?;
        let token = self
            .handle
            .insert_source(opened.events, move |event, _, state| match event {
                DrmEvent::VBlank(crtc) => state.frame_is_shown((node, crtc)),
                DrmEvent::Error(error) => eprintln!("zestlogin: graphics card: {error}"),
            })
            .map_err(text)?;
        self.graphics.devices.insert(
            node,
            Device {
                manager: opened.manager,
                scanner: DrmScanner::new(),
                render_node: opened.render_node,
                token,
            },
        );
        if opened.is_first {
            self.offer_buffers(&opened.file, opened.render_node == Some(node))?;
        }
        self.look_for_monitors(node);
        Ok(())
    }

    fn offer_buffers(&mut self, file: &DrmDeviceFd, software: bool) -> Result<(), String> {
        let Some(primary) = self.graphics.primary else {
            return Ok(());
        };
        if software {
            return Ok(());
        }
        let formats = self
            .graphics
            .renderer()
            .map(|renderer| renderer.dmabuf_formats())
            .ok_or("the graphics card does not draw")?;
        let feedback = DmabufFeedbackBuilder::new(primary.dev_id(), formats)
            .build()
            .map_err(text)?;
        let global = self
            .protocols
            .dmabuf
            .create_global_with_default_feedback::<Self>(&self.display, &feedback);
        self.protocols.dmabuf_global = Some(global);
        if supports_syncobj_eventfd(file) {
            let sync = DrmSyncobjState::new::<Self>(&self.display, file.clone());
            self.protocols.sync = Some(sync);
        }
        Ok(())
    }

    fn remove_card(&mut self, id: u64) {
        self.graphics.cards.retain(|(known, _)| *known != id);
        let Ok(node) = DrmNode::from_dev_id(id) else {
            return;
        };
        self.graphics
            .screens
            .retain(|spot, screen| keep(&self.display, screen, spot.0 != node));
        let Some(device) = self.graphics.devices.remove(&node) else {
            return;
        };
        self.handle.remove(device.token);
        if let Some(render_node) = device.render_node {
            self.graphics.gpus.as_mut().remove_node(&render_node);
            if self.graphics.primary == Some(render_node) {
                self.fail("the graphics card was removed".into());
            }
        }
        self.forget_missing_screens();
        self.arrange();
    }

    fn forget_missing_screens(&mut self) {
        for pane in &mut self.panes {
            pane.spot = pane
                .spot
                .filter(|spot| self.graphics.screens.contains_key(spot));
        }
    }

    fn look_for_monitors(&mut self, node: DrmNode) {
        let Some(device) = self.graphics.devices.get_mut(&node) else {
            return;
        };
        let found = match device.scanner.scan_connectors(device.manager.device()) {
            Ok(found) => found,
            Err(error) => {
                eprintln!("zestlogin: the monitors are not found: {error}");
                return;
            }
        };
        for event in found {
            match event {
                DrmScanEvent::Connected {
                    connector,
                    crtc: Some(crtc),
                } => {
                    if let Err(error) = self.add_monitor((node, crtc), &connector) {
                        eprintln!("zestlogin: {connector} is not used: {error}");
                    }
                }
                DrmScanEvent::Connected {
                    connector,
                    crtc: None,
                } => eprintln!("zestlogin: {connector} is one monitor too many"),
                DrmScanEvent::Disconnected {
                    crtc: Some(crtc), ..
                } => {
                    let gone = (node, crtc);
                    self.graphics
                        .screens
                        .retain(|spot, screen| keep(&self.display, screen, *spot != gone));
                }
                DrmScanEvent::Disconnected { crtc: None, .. } => {}
            }
        }
        self.forget_missing_screens();
        self.arrange();
    }

    fn add_monitor(&mut self, spot: Spot, connector: &connector::Info) -> Result<(), String> {
        let (node, crtc) = spot;
        let primary = self.graphics.primary.ok_or("there is no graphics card")?;
        let device = self
            .graphics
            .devices
            .get_mut(&node)
            .ok_or("its graphics card is gone")?;
        let drm = device.manager.device();
        if is_a_headset(drm, connector.handle()) {
            return Ok(());
        }
        reset(drm, connector.handle());
        reset(drm, crtc);
        let mut planes = drm.planes(&crtc).map_err(text)?;
        planes.overlay.clear();
        let name = connector.to_string();
        let picture = self.config.monitors.get(&name).cloned();
        let picture = picture.unwrap_or_default();
        let modes = connector.modes();
        let preferred = modes
            .iter()
            .position(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
            .unwrap_or(0);
        let known: Vec<_> = modes.iter().map(|mode| Mode::from(*mode)).collect();
        let chosen = layout::choose_mode(&known, preferred, picture.mode);
        if chosen == preferred
            && picture
                .mode
                .is_some_and(|mode| !fits(&known, preferred, mode))
        {
            eprintln!("zestlogin: {name} does not have the mode of the configuration");
        }
        let output = output(&name, connector, &picture);
        let mut renderer = self
            .graphics
            .gpus
            .single_renderer(&device.render_node.unwrap_or(primary))
            .map_err(text)?;
        let mut problem = "it has no modes".to_owned();
        let mut attempts = vec![chosen];
        if preferred != chosen {
            attempts.push(preferred);
        }
        for at in attempts {
            let Some(mode) = modes.get(at) else {
                continue;
            };
            output.change_current_state(Some(known[at]), None, None, None);
            output.set_preferred(known[at]);
            let drawing = device.manager.initialize_output::<_, Element<'_>>(
                crtc,
                *mode,
                &[connector.handle()],
                &output,
                Some(planes.clone()),
                &mut renderer,
                &DrmOutputRenderElements::default(),
            );
            match drawing {
                Ok(drawing) => {
                    let refresh = u64::try_from(known[at].refresh).unwrap_or(0).max(1000);
                    let screen = Screen {
                        name,
                        global: output.create_global::<Self>(&self.display),
                        output,
                        area: Area::default(),
                        changed: true,
                        drawing,
                        connector: connector.handle(),
                        waiting: false,
                        dark: false,
                        frame: Duration::from_nanos(1_000_000_000_000 / refresh),
                        problem: None,
                    };
                    self.graphics.screens.insert(spot, screen);
                    return Ok(());
                }
                Err(error) => problem = error.to_string(),
            }
        }
        Err(problem)
    }

    pub fn pause(&mut self) {
        self.graphics.active = false;
        self.tell(&Told::Shown(false));
        for device in self.graphics.devices.values_mut() {
            device.manager.pause();
        }
    }

    pub fn resume(&mut self) {
        self.graphics.active = true;
        self.graphics.active_since = Instant::now();
        for device in self.graphics.devices.values_mut() {
            if let Err(error) = device.manager.activate(true) {
                eprintln!("zestlogin: a graphics card does not return: {error}");
            }
        }
        for ((node, crtc), screen) in &mut self.graphics.screens {
            if let Some(device) = self.graphics.devices.get(node) {
                reset(device.manager.device(), screen.connector);
                reset(device.manager.device(), *crtc);
            }
            screen.waiting = false;
            screen.dark = false;
            screen.changed = true;
        }
        for (id, path) in std::mem::take(&mut self.graphics.cards) {
            self.add_card(id, &path);
        }
        self.somebody_is_there();
        self.tell(&Told::Shown(true));
        let nodes: Vec<_> = self.graphics.devices.keys().copied().collect();
        for node in nodes {
            self.look_for_monitors(node);
        }
    }

    fn frame_is_shown(&mut self, spot: Spot) {
        if let Some(screen) = self.graphics.screens.get_mut(&spot) {
            screen.waiting = false;
            if let Err(error) = screen.drawing.frame_submitted() {
                eprintln!("zestlogin: {}: {error}", screen.name);
                screen.changed = true;
            }
        }
    }

    pub fn draw_changed(&mut self) {
        if !self.graphics.active {
            return;
        }
        if self.rest.asleep {
            self.graphics.darken();
            return;
        }
        let spots: Vec<_> = self
            .graphics
            .screens
            .iter()
            .filter(|(_, screen)| screen.changed && !screen.waiting)
            .map(|(spot, _)| *spot)
            .collect();
        for spot in spots {
            self.draw(spot);
        }
    }

    fn scene(&self, spot: Spot) -> Vec<(WlSurface, Point<i32, Physical>)> {
        let Some(screen) = self.graphics.screens.get(&spot) else {
            return Vec::new();
        };
        let mut scene = Vec::new();
        if self.pointer_spot() == Some(spot)
            && let Some((surface, at)) = self.cursor.surface()
        {
            let at = at - screen.area.loc.to_f64();
            scene.push((
                surface.clone(),
                at.to_physical(screen.scale()).to_i32_round(),
            ));
        }
        for pane in &self.panes {
            if pane.spot == Some(spot) {
                scene.push((pane.toplevel.wl_surface().clone(), Point::default()));
            }
        }
        scene
    }

    fn draw(&mut self, spot: Spot) {
        let scene = self.scene(spot);
        let shows_main = self.panes.iter().any(|pane| {
            pane.main && pane.spot == Some(spot) && has_picture(pane.toplevel.wl_surface())
        });
        let Some(primary) = self.graphics.primary else {
            return;
        };
        let render_node = self
            .graphics
            .devices
            .get(&spot.0)
            .and_then(|device| device.render_node)
            .unwrap_or(primary);
        let Some(screen) = self.graphics.screens.get_mut(&spot) else {
            return;
        };
        screen.changed = false;
        screen.waiting = true;
        let gpus = &mut self.graphics.gpus;
        let renderer = if render_node == primary {
            gpus.single_renderer(&primary)
        } else {
            gpus.renderer(&primary, &render_node, screen.drawing.format())
        };
        let drawn = renderer
            .map_err(text)
            .and_then(|mut renderer| draw(&mut renderer, screen, &scene));
        match drawn {
            Ok(true) => {
                screen.problem = None;
                self.greeter.shown |= shows_main;
                for (surface, _) in &scene {
                    self.answer(surface);
                }
            }
            Ok(false) => {
                let frame = screen.frame;
                self.answer_later(spot, frame);
            }
            Err(error) => {
                screen.changed = true;
                if screen.problem.as_ref() == Some(&error) {
                    self.start_again(spot);
                } else {
                    eprintln!("zestlogin: {} shows nothing: {error}", screen.name);
                    screen.problem = Some(error);
                }
                self.answer_later(spot, PAUSE);
            }
        }
    }

    fn start_again(&mut self, spot: Spot) {
        if let Some(device) = self.graphics.devices.get_mut(&spot.0) {
            let _ = device.manager.device_mut().reset_state();
            device.manager.with_compositors(|all| {
                for compositor in all.values() {
                    if let Ok(mut compositor) = compositor.lock() {
                        let _ = compositor.reset_state();
                    }
                }
            });
        }
    }

    fn answer_later(&mut self, spot: Spot, after: Duration) {
        let waiting =
            self.handle
                .insert_source(Timer::from_duration(after), move |_, (), state| {
                    if let Some(screen) = state.graphics.screens.get_mut(&spot) {
                        screen.waiting = false;
                    }
                    for (surface, _) in state.scene(spot) {
                        state.answer(&surface);
                    }
                    TimeoutAction::Drop
                });
        if let Err(error) = waiting {
            self.fail(error.to_string());
        }
    }
}

fn keep(display: &DisplayHandle, screen: &Screen, keep: bool) -> bool {
    if !keep {
        display.remove_global::<State>(screen.global.clone());
    }
    keep
}

fn fits(known: &[Mode], at: usize, wanted: zestlogin::config::Mode) -> bool {
    known.get(at).is_some_and(|mode| {
        let size = (i32::from(wanted.width), i32::from(wanted.height)).into();
        let rate = f64::from(mode.refresh) / 1000.0;
        mode.size == size && wanted.rate.is_none_or(|wanted| (wanted - rate).abs() < 1.0)
    })
}

fn output(name: &str, connector: &connector::Info, picture: &Picture) -> Output {
    let (width, height) = connector.size().unwrap_or((0, 0));
    let size = (width.cast_signed(), height.cast_signed()).into();
    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size,
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
        },
    );
    output.change_current_state(
        None,
        Some(layout::transform(picture.rotation)),
        Some(OutputScale::Fractional(picture.scale.0)),
        None,
    );
    output
}

fn draw(
    renderer: &mut Renderer<'_>,
    screen: &mut Screen,
    scene: &[(WlSurface, Point<i32, Physical>)],
) -> Result<bool, String> {
    let scale = screen.output.current_scale().fractional_scale();
    let elements: Vec<Element<'_>> = scene
        .iter()
        .flat_map(|(surface, at)| {
            render_elements_from_surface_tree(renderer, surface, *at, scale, 1.0, Kind::Unspecified)
        })
        .collect();
    let frame = screen
        .drawing
        .render_frame(renderer, &elements, EMPTY, FrameFlags::empty())
        .map_err(text)?;
    if frame.is_empty {
        return Ok(false);
    }
    if frame.needs_sync()
        && let PrimaryPlaneElement::Swapchain(element) = &frame.primary_element
    {
        element.sync.wait().map_err(text)?;
    }
    drop(frame);
    screen.drawing.queue_frame(()).map_err(text)?;
    Ok(true)
}
