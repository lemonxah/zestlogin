use crate::config::Config;
use crate::design::{Content, Design, Pane, Panels, Plan};
use crate::film::{self, Reel};
use crate::layout::{self, Fit, Spot};
use crate::own::Own;
use crate::palette::Palette;
use crate::shell::{PICTURES, USERS};
use crate::users::User;
use iced::widget::image::Handle;
use iced::{Rectangle, Size};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use rustix::fs::{Mode, OFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, Permissions};
use std::io::{self, BufReader, Cursor, Read, Seek};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestwall_engine::Settings as Effects;

const LARGEST_FILE: u64 = 64 << 20;
const LARGEST_FILM: u64 = 512 << 20;
const LARGEST_SIDE: u32 = 16384;
const LARGEST_PICTURE: u64 = 1 << 30;
const LARGEST_COVER: Size = Size::new(3840.0, 2160.0);
const MOST_MONITORS: usize = 16;
const PICTURE_SIDE: u32 = 320;
const SMALL_SIDE: u32 = 640;

const BACKGROUND: &str = "background";
const MONITOR: &str = "monitor-";
const STILL: &str = ".jpg";
const FILM: &str = ".film";
const FIT: &str = "background.fit";
const EFFECTS: &str = "effects.toml";
const THEME: &str = "theme.toml";
const PICTURE: &str = "picture.jpg";
const DESIGN: &str = "layout";
const OWN: &str = "layout.toml";
const PANELS: &str = "panels";
pub const KEPT: &str = "own";
const LARGEST_FROST: f32 = 2048.0;
const LARGEST_TEXT: u64 = 256 << 10;

#[derive(Debug, Clone)]
pub struct Background {
    pub still: Handle,
    pub small: Arc<RgbaImage>,
    pub size: Size,
    pub reel: Option<Reel>,
}

impl Background {
    pub fn new(picture: DynamicImage, reel: Option<Reel>) -> Self {
        let small = picture.thumbnail(SMALL_SIDE, SMALL_SIDE).into_rgba8();
        Self {
            size: Size::new(picture.width() as f32, picture.height() as f32),
            still: handle(picture.into_rgba8()),
            small: Arc::new(small),
            reel,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Backgrounds {
    pub every: Option<Background>,
    pub monitors: BTreeMap<String, Background>,
    pub fit: Fit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Known(Design),
    Own(Arc<Own>),
}

impl Default for Shape {
    fn default() -> Self {
        Self::Known(Design::default())
    }
}

impl From<Design> for Shape {
    fn from(design: Design) -> Self {
        Self::Known(design)
    }
}

impl Shape {
    pub fn read(name: &str) -> Result<Self, String> {
        if let Some(design) = Design::named(name) {
            return Ok(Self::Known(design));
        }
        if !name.ends_with(".toml") {
            let known = Design::ALL.map(Design::name).join(", ");
            return Err(format!(
                "{name} is not a layout: use {known} or a TOML file"
            ));
        }
        let path = Path::new(name);
        let length = std::fs::metadata(path).map_err(|error| named(path, &error))?;
        if length.len() > LARGEST_TEXT {
            return Err(named(path, &"the file is too large"));
        }
        let text = std::fs::read_to_string(path).map_err(|error| named(path, &error))?;
        let own = Own::parse(&text).map_err(|error| named(path, &error))?;
        Ok(Self::Own(Arc::new(own)))
    }

    pub fn plan(&self, window: Size, content: Content) -> Plan {
        match self {
            Self::Known(design) => Plan::of(*design, window, content),
            Self::Own(own) => own.plan(window, content).unwrap_or_else(|| {
                let design = if window.width < window.height {
                    Design::Centre
                } else {
                    Design::Classic
                };
                Plan::of(design, window, content)
            }),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Look {
    pub shape: Shape,
    pub panels: Panels,
    pub palette: Palette,
    pub backgrounds: Backgrounds,
    pub effects: Effects,
    pub picture: Option<Handle>,
}

#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub users: PathBuf,
    pub pictures: PathBuf,
    pub background: Option<PathBuf>,
    pub monitors: BTreeMap<String, PathBuf>,
    pub fit: Fit,
    pub effects: Effects,
    pub theme: Option<PathBuf>,
    pub shape: Shape,
    pub panels: Panels,
    pub trial: Option<Shape>,
}

pub fn is_a_monitor(name: &str) -> bool {
    let fits = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    (1..=32).contains(&name.len()) && name.chars().all(fits)
}

fn open_owned(path: &Path, owner: u32, largest: u64) -> io::Result<File> {
    let file = File::from(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || ![0, owner].contains(&metadata.uid()) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    if metadata.len() > largest {
        return Err(io::Error::from(io::ErrorKind::FileTooLarge));
    }
    Ok(file)
}

pub fn read_owned(path: &Path, owner: u32) -> io::Result<Vec<u8>> {
    let file = open_owned(path, owner, LARGEST_FILE)?;
    let mut bytes = Vec::with_capacity(file.metadata()?.len() as usize);
    file.take(LARGEST_FILE).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn open(path: &Path) -> Result<(DynamicImage, Option<File>), String> {
    let text = |error: io::Error| error.to_string();
    let mut file = File::open(path).map_err(text)?;
    let length = file.metadata().map_err(text)?.len();
    let mut start = Vec::new();
    (&file).take(32).read_to_end(&mut start).map_err(text)?;
    file.rewind().map_err(text)?;
    let still = matches!(
        image::guess_format(&start),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    );
    if length > if still { LARGEST_FILE } else { LARGEST_FILM } {
        return Err("the file is too large".into());
    }
    if still {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(text)?;
        return Ok((decode(&bytes)?, None));
    }
    let (picture, moves) = film::first(&file, layout::shared_size(LARGEST_COVER))?;
    Ok((picture.into(), moves.then_some(file)))
}

fn own_backgrounds(folder: &Path, owner: u32) -> Backgrounds {
    let load = |name: &str| {
        let still = read_owned(&folder.join(format!("{name}{STILL}")), owner).ok()?;
        let picture = decode(&still)
            .inspect_err(|error| eprintln!("zestlogin: {name} in {}: {error}", folder.display()))
            .ok()?;
        let film = open_owned(&folder.join(format!("{name}{FILM}")), owner, LARGEST_FILM);
        Some(Background::new(picture, film.ok().map(Reel::new)))
    };
    let monitors = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let monitor = name.strip_prefix(MONITOR)?.strip_suffix(STILL)?;
            is_a_monitor(monitor).then(|| monitor.to_owned())
        })
        .take(MOST_MONITORS)
        .filter_map(|monitor| {
            let background = load(&format!("{MONITOR}{monitor}"))?;
            Some((monitor, background))
        })
        .collect();
    let fit = read_owned(&folder.join(FIT), owner).unwrap_or_default();
    Backgrounds {
        every: load(BACKGROUND),
        monitors,
        fit: Fit::ALL
            .into_iter()
            .find(|known| known.name().as_bytes() == fit.trim_ascii())
            .unwrap_or_default(),
    }
}

fn common_backgrounds(sources: &Sources) -> Backgrounds {
    let load = |path: &PathBuf| {
        let (picture, film) = open(path)
            .inspect_err(|error| eprintln!("zestlogin: {}: {error}", path.display()))
            .ok()?;
        Some(Background::new(picture, film.map(Reel::new)))
    };
    Backgrounds {
        every: sources.background.as_ref().and_then(load),
        monitors: sources
            .monitors
            .iter()
            .filter_map(|(monitor, path)| Some((monitor.clone(), load(path)?)))
            .collect(),
        fit: sources.fit,
    }
}

fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(BufReader::new(Cursor::new(bytes)))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST_SIDE);
    limits.max_image_height = Some(LARGEST_SIDE);
    limits.max_alloc = Some(LARGEST_PICTURE);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let orientation = decoder.orientation().map_err(|error| error.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    picture.apply_orientation(orientation);
    Ok(picture)
}

fn handle(picture: RgbaImage) -> Handle {
    Handle::from_rgba(picture.width(), picture.height(), picture.into_raw())
}

fn own_layout(folder: &Path, read: impl Fn(&Path) -> Option<String>) -> Option<Shape> {
    let file = folder.join(OWN);
    let own = Own::parse(&read(&file)?)
        .inspect_err(|error| eprintln!("zestlogin: {}: {error}", file.display()));
    Some(Shape::Own(Arc::new(own.ok()?)))
}

fn shape_of(folder: &Path, read: impl Fn(&Path) -> Option<String>) -> Option<Shape> {
    let name = read(&folder.join(DESIGN))?;
    match name.trim() {
        KEPT => own_layout(folder, read),
        name => Design::named(name).map(Shape::Known),
    }
}

fn plain_read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub fn shape(folder: &Path) -> Option<Shape> {
    shape_of(folder, plain_read)
}

pub fn kept(folder: &Path) -> Option<Arc<Own>> {
    match own_layout(folder, plain_read)? {
        Shape::Own(own) => Some(own),
        Shape::Known(_) => None,
    }
}

pub fn panels(folder: &Path) -> Option<Panels> {
    Panels::named(plain_read(&folder.join(PANELS))?.trim())
}

pub fn layout_file(folder: &Path) -> PathBuf {
    folder.join(OWN)
}

impl Sources {
    pub fn of(config: &Config) -> Self {
        Self {
            users: USERS.into(),
            pictures: PICTURES.into(),
            background: config.common_background(),
            monitors: config
                .monitors
                .iter()
                .filter_map(|(name, picture)| Some((name.clone(), picture.background.clone()?)))
                .collect(),
            fit: config.background_fit,
            effects: config.effects,
            theme: config.theme.clone(),
            shape: config.shape(),
            panels: config.panels,
            trial: None,
        }
    }
}

impl Look {
    pub fn first(user: &User, sources: &Sources) -> Self {
        let own = sources.users.join(&user.name);
        let theme = read_owned(&own.join(THEME), user.id)
            .ok()
            .or_else(|| std::fs::read(sources.theme.as_ref()?).ok());
        let palette = theme
            .and_then(|bytes| {
                Palette::parse(&String::from_utf8_lossy(&bytes))
                    .inspect_err(|error| eprintln!("zestlogin: theme of {}: {error}", user.name))
                    .ok()
            })
            .unwrap_or_default();
        let read = |path: &Path| {
            let mut file = open_owned(path, user.id, LARGEST_TEXT).ok()?;
            let mut text = String::new();
            file.read_to_string(&mut text).ok()?;
            Some(text)
        };
        let panels = read(&own.join(PANELS)).and_then(|name| Panels::named(name.trim()));
        Self {
            panels: panels.unwrap_or(sources.panels),
            shape: sources
                .trial
                .clone()
                .or_else(|| shape_of(&own, read))
                .unwrap_or_else(|| sources.shape.clone()),
            palette,
            ..Self::default()
        }
    }

    pub fn load(user: &User, sources: &Sources) -> Self {
        let own = sources.users.join(&user.name);
        let mut backgrounds = own_backgrounds(&own, user.id);
        if backgrounds.every.is_none() && backgrounds.monitors.is_empty() {
            backgrounds = common_backgrounds(sources);
        }
        let effects = read_owned(&own.join(EFFECTS), user.id)
            .ok()
            .and_then(|bytes| {
                read_effects(&String::from_utf8_lossy(&bytes))
                    .inspect_err(|error| eprintln!("zestlogin: effects of {}: {error}", user.name))
                    .ok()
            })
            .unwrap_or(sources.effects);
        let picture = read_owned(&own.join(PICTURE), user.id)
            .or_else(|_| read_owned(&sources.pictures.join(&user.name), user.id))
            .ok()
            .and_then(|bytes| decode(&bytes).ok())
            .map(|picture| handle(square(&picture).into_rgba8()));
        Self {
            backgrounds,
            effects,
            picture,
            ..Self::first(user, sources)
        }
    }
}

fn read_effects(text: &str) -> Result<Effects, String> {
    toml::from_str::<Effects>(text)
        .map(Effects::checked)
        .map_err(|error| error.to_string())
}

fn square(picture: &DynamicImage) -> DynamicImage {
    picture.resize_to_fill(PICTURE_SIDE, PICTURE_SIDE, FilterType::Triangle)
}

pub fn soften(small: &RgbaImage) -> RgbaImage {
    imageops::fast_blur(small, small.height().max(1) as f32 / 40.0)
}

pub fn light(small: &RgbaImage, part: Rectangle) -> Option<f32> {
    const ACROSS: u32 = 16;
    const DOWN: u32 = 8;
    let (width, height) = small.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let mut sum = 0.0;
    for row in 0..DOWN {
        for column in 0..ACROSS {
            let x = part.x + part.width * (column as f32 + 0.5) / ACROSS as f32;
            let y = part.y + part.height * (row as f32 + 0.5) / DOWN as f32;
            let x = ((x.clamp(0.0, 1.0) * width as f32) as u32).min(width - 1);
            let y = ((y.clamp(0.0, 1.0) * height as f32) as u32).min(height - 1);
            let [red, green, blue, _] = small.get_pixel(x, y).0;
            sum += 0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue);
        }
    }
    Some(sum / (ACROSS * DOWN) as f32 / 255.0)
}

pub fn frost(soft: &RgbaImage, spot: &Spot, pane: &Pane) -> Option<Handle> {
    let picture = Size::new(soft.width() as f32, soft.height() as f32);
    let shown = pane
        .area
        .intersection(&Rectangle::with_size(spot.area.size()));
    let part = (LARGEST_FROST / pane.area.width.max(pane.area.height)).min(1.0);
    let (width, height) = (
        (pane.area.width * part) as u32,
        (pane.area.height * part) as u32,
    );
    if shown.is_none() || width == 0 || height == 0 || soft.is_empty() {
        return None;
    }
    let source = spot.part(pane.area, picture);
    let cut = imageops::crop_imm(
        soft,
        (source.x.max(0.0) as u32).min(soft.width() - 1),
        (source.y.max(0.0) as u32).min(soft.height() - 1),
        (source.width as u32).max(1),
        (source.height as u32).max(1),
    )
    .to_image();
    let mut full = imageops::resize(&cut, width, height, FilterType::Triangle);
    round(&mut full, pane.radius * part);
    Some(handle(full))
}

fn round(picture: &mut RgbaImage, radius: f32) {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let radius = radius.min(width / 2.0).min(height / 2.0);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let across = (radius - x).max(x - (width - radius)).max(0.0);
        let down = (radius - y).max(y - (height - radius)).max(0.0);
        let inside = (radius - across.hypot(down) + 0.5).clamp(0.0, 1.0);
        pixel.0[3] = (f32::from(pixel.0[3]) * inside) as u8;
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Publish {
    pub background: Option<PathBuf>,
    pub monitors: BTreeMap<String, PathBuf>,
    pub fit: Fit,
    pub effects: Option<Effects>,
    pub theme: Option<PathBuf>,
    pub picture: Option<PathBuf>,
    pub layout: Option<String>,
    pub panels: Option<Panels>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub background: Option<Option<PathBuf>>,
    pub monitors: BTreeMap<String, Option<PathBuf>>,
    pub fit: Option<Fit>,
    pub effects: Option<Option<Effects>>,
    pub theme: Option<Option<String>>,
    pub picture: Option<Option<PathBuf>>,
    pub shape: Option<Option<Shape>>,
    pub panels: Option<Option<Panels>>,
    pub kept: Option<Arc<Own>>,
}

fn write(folder: &Path, name: &str, from: &mut impl Read) -> Result<(), String> {
    let file = folder.join(name);
    let part = folder.join(format!("{name}.part"));
    File::create(&part)
        .and_then(|mut target| {
            io::copy(from, &mut target)?;
            target.set_permissions(Permissions::from_mode(0o644))
        })
        .and_then(|()| std::fs::rename(&part, &file))
        .map_err(|error| {
            let _ = std::fs::remove_file(&part);
            format!("{}: {error}", file.display())
        })
}

fn jpeg(picture: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    picture
        .to_rgb8()
        .write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, 92))
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn reduce(picture: DynamicImage) -> DynamicImage {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let scale = (LARGEST_COVER.width / width).max(LARGEST_COVER.height / height);
    let scale = scale.min(LARGEST_SIDE as f32 / width.max(height));
    if scale >= 1.0 {
        return picture;
    }
    let side = |side: f32| ((side * scale).round() as u32).max(1);
    picture.resize_exact(side(width), side(height), FilterType::CatmullRom)
}

fn named(path: &Path, error: &dyn std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

pub fn published(folder: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten();
    entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| {
            let monitor = name.strip_prefix(MONITOR)?.strip_suffix(STILL)?;
            is_a_monitor(monitor).then(|| monitor.to_owned())
        })
        .collect()
}

pub fn still(folder: &Path, monitor: Option<&str>) -> Option<PathBuf> {
    let name = monitor.map_or_else(|| BACKGROUND.into(), |name| format!("{MONITOR}{name}"));
    let file = folder.join(name + STILL);
    file.is_file().then_some(file)
}

pub fn portrait(folder: &Path) -> Option<PathBuf> {
    let file = folder.join(PICTURE);
    file.is_file().then_some(file)
}

pub fn fit(folder: &Path) -> Fit {
    let text = std::fs::read(folder.join(FIT)).unwrap_or_default();
    Fit::ALL
        .into_iter()
        .find(|known| known.name().as_bytes() == text.trim_ascii())
        .unwrap_or_default()
}

pub fn effects(folder: &Path) -> Option<Effects> {
    let text = std::fs::read_to_string(folder.join(EFFECTS)).ok()?;
    read_effects(&text).ok()
}

pub fn theme_file(folder: &Path) -> PathBuf {
    folder.join(THEME)
}

pub fn theme(folder: &Path) -> Option<String> {
    std::fs::read_to_string(theme_file(folder)).ok()
}

pub fn publish(what: &Publish, folder: &Path) -> Result<(), String> {
    let shape = match what.layout.as_deref() {
        Some(KEPT) => {
            let own = own_layout(folder, plain_read);
            Some(own.ok_or("there is no layout of your own yet: use a TOML file")?)
        }
        Some(name) => Some(Shape::read(name)?),
        None => None,
    };
    let mut changes = Changes {
        picture: what.picture.clone().map(Some),
        effects: what.effects.map(Some),
        shape: shape.map(Some),
        panels: what.panels.map(Some),
        ..Changes::default()
    };
    if let Some(path) = &what.theme {
        let text = std::fs::read_to_string(path).map_err(|error| named(path, &error))?;
        Palette::parse(&text).map_err(|error| named(path, &error))?;
        changes.theme = Some(Some(text));
    }
    if what.background.is_some() || !what.monitors.is_empty() {
        changes.background = Some(what.background.clone());
        changes.monitors = published(folder)
            .into_iter()
            .map(|monitor| (monitor, None))
            .collect();
        let new = what.monitors.iter();
        changes
            .monitors
            .extend(new.map(|(monitor, path)| (monitor.clone(), Some(path.clone()))));
        changes.fit = Some(what.fit);
    }
    change(&changes, folder)
}

pub fn change(what: &Changes, folder: &Path) -> Result<(), String> {
    if let Some(Some(theme)) = &what.theme {
        Palette::parse(theme)?;
    }
    let every = what
        .background
        .iter()
        .map(|path| (BACKGROUND.to_owned(), path));
    let monitors = what
        .monitors
        .iter()
        .map(|(monitor, path)| (format!("{MONITOR}{monitor}"), path));
    let backgrounds = every
        .chain(monitors)
        .map(|(name, path)| {
            let Some(path) = path else {
                return Ok((name, None));
            };
            let (picture, film) = open(path).map_err(|error| named(path, &error))?;
            Ok((name, Some((jpeg(&reduce(picture))?, film))))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let picture = what
        .picture
        .as_ref()
        .map(|path| {
            let Some(path) = path else {
                return Ok(None);
            };
            let (picture, _) = open(path).map_err(|error| named(path, &error))?;
            jpeg(&square(&picture)).map(Some)
        })
        .transpose()?;

    let effects = what
        .effects
        .map(|effects| {
            let text = effects.map(|effects| toml::to_string(&effects.checked()));
            text.transpose().map_err(|error| error.to_string())
        })
        .transpose()?;

    let own = match (&what.shape, &what.kept) {
        (Some(Some(Shape::Own(own))), _) | (_, Some(own)) => {
            own.check()?;
            Some(own.text()?)
        }
        _ => None,
    };

    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::set_permissions(folder, Permissions::from_mode(0o755)))
        .map_err(|error| named(folder, &error))?;
    let replace = |name: &str, new: Option<&[u8]>| match new {
        Some(mut bytes) => write(folder, name, &mut bytes),
        None => remove(folder, |file| file == name),
    };
    if let Some(theme) = &what.theme {
        replace(THEME, theme.as_ref().map(String::as_bytes))?;
    }
    if let Some(effects) = &effects {
        replace(EFFECTS, effects.as_ref().map(String::as_bytes))?;
    }
    if let Some(own) = &own {
        replace(OWN, Some(own.as_bytes()))?;
    }
    if let Some(shape) = &what.shape {
        let name = match shape {
            Some(Shape::Known(design)) => Some(design.name()),
            Some(Shape::Own(_)) => Some(KEPT),
            None => None,
        };
        replace(DESIGN, name.map(str::as_bytes))?;
    }
    if let Some(panels) = what.panels {
        replace(PANELS, panels.map(|panels| panels.name().as_bytes()))?;
    }
    if let Some(fit) = what.fit {
        replace(FIT, Some(fit.name().as_bytes()))?;
    }
    for (name, new) in backgrounds {
        let (still, film) = (format!("{name}{STILL}"), format!("{name}{FILM}"));
        remove(folder, |file| file == still || file == film)?;
        let Some((picture, moving)) = new else {
            continue;
        };
        if let Some(mut moving) = moving {
            write(folder, &film, &mut moving)?;
        }
        write(folder, &still, &mut picture.as_slice())?;
    }
    if let Some(picture) = picture {
        replace(PICTURE, picture.as_deref())?;
    }
    Ok(())
}

fn is_a_background(name: &str) -> bool {
    name == FIT
        || [STILL, FILM].into_iter().any(|end| {
            name.strip_suffix(end).is_some_and(|name| {
                name == BACKGROUND || name.strip_prefix(MONITOR).is_some_and(is_a_monitor)
            })
        })
}

fn remove(folder: &Path, wanted: impl Fn(&str) -> bool) -> Result<(), String> {
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(|error| named(folder, &error))?,
    };
    for entry in entries {
        let entry = entry.map_err(|error| named(folder, &error))?;
        if entry.file_name().to_str().is_some_and(&wanted) {
            let file = entry.path();
            std::fs::remove_file(&file).map_err(|error| named(&file, &error))?;
        }
    }
    Ok(())
}

pub fn forget(folder: &Path) -> Result<(), String> {
    remove(folder, |name| {
        [THEME, PICTURE, EFFECTS, DESIGN, OWN, PANELS].contains(&name) || is_a_background(name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane {
        area: Rectangle {
            x: 710.0,
            y: 300.0,
            width: 500.0,
            height: 480.0,
        },
        radius: 26.0,
        opacity: 0.6,
        has_border: true,
    };
    use image::Rgb;
    use zestwall_engine::Falling;

    fn me(folder: &Path) -> (User, Sources) {
        (
            User {
                name: "sam".into(),
                id: std::fs::metadata(folder).unwrap().uid(),
                ..User::default()
            },
            Sources {
                users: folder.join("users"),
                pictures: folder.join("pictures"),
                ..Sources::default()
            },
        )
    }

    fn picture(path: &Path, width: u32, height: u32) {
        image::RgbImage::from_pixel(width, height, Rgb([200, 40, 10]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn a_published_look_is_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let (user, sources) = me(folder.path());
        picture(&folder.path().join("wall.png"), 5000, 2500);
        picture(&folder.path().join("face.png"), 50, 90);
        std::fs::write(folder.path().join("theme"), "accent = \"#ffb779\"").unwrap();
        publish(
            &Publish {
                background: Some(folder.path().join("wall.png")),
                theme: Some(folder.path().join("theme")),
                picture: Some(folder.path().join("face.png")),
                ..Publish::default()
            },
            &sources.users.join("sam"),
        )
        .unwrap();
        let look = Look::load(&user, &sources);
        assert_eq!(
            look.palette.accent,
            iced::Color::from_rgb8(0xff, 0xb7, 0x79)
        );
        let background = look.backgrounds.every.unwrap();
        assert_eq!(background.size, Size::new(4320.0, 2160.0));
        assert!(background.reel.is_none());
        assert!(look.picture.is_some());
        let window = Size::new(1920.0, 1080.0);
        assert!(frost(&background.small, &Spot::whole(window), &PANE).is_some());

        forget(&sources.users.join("sam")).unwrap();
        let look = Look::load(&user, &sources);
        assert_eq!(look.palette, Palette::default());
        assert!(look.backgrounds.every.is_none());
    }

    #[test]
    fn an_own_layout_is_kept_while_another_one_is_used() {
        let folder = tempfile::tempdir().unwrap();
        let (user, mut sources) = me(folder.path());
        let own = sources.users.join("sam");
        sources.shape = Shape::Known(Design::Dock);
        sources.panels = Panels::Solid;
        let shown = || {
            let look = Look::load(&user, &sources);
            (look.shape, look.panels)
        };
        assert_eq!(shown(), (Shape::Known(Design::Dock), Panels::Solid));
        let layout = |name: &str| Publish {
            layout: Some(name.into()),
            ..Publish::default()
        };
        assert!(publish(&layout(KEPT), &own).is_err());
        assert!(publish(&layout("/none.toml"), &own).is_err());

        let mine = Own::from_design(Design::Corners);
        let file = folder.path().join("mine.toml");
        std::fs::write(&file, mine.text().unwrap()).unwrap();
        let chosen = Publish {
            panels: Some(Panels::Frosted),
            ..layout(&file.to_string_lossy())
        };
        publish(&chosen, &own).unwrap();
        let mine = Shape::Own(mine.into());
        assert_eq!(shown(), (mine.clone(), Panels::Frosted));

        publish(&layout("tiles"), &own).unwrap();
        assert_eq!(shown().0, Shape::Known(Design::Tiles));
        assert!(kept(&own).is_some());
        publish(&layout(KEPT), &own).unwrap();
        assert_eq!(shown().0, mine);

        std::fs::write(layout_file(&own), "[password]\n").unwrap();
        assert_eq!(shown().0, Shape::Known(Design::Dock));
        forget(&own).unwrap();
        assert!(kept(&own).is_none() && panels(&own).is_none());
        assert_eq!(shown(), (Shape::Known(Design::Dock), Panels::Solid));
    }

    #[test]
    fn effects_of_a_user_replace_the_common_ones() {
        let folder = tempfile::tempdir().unwrap();
        let (user, mut sources) = me(folder.path());
        let own = sources.users.join("sam");
        let falling = |falling| Effects {
            falling,
            ..Effects::default()
        };
        sources.effects = falling(Falling::Snow);
        assert_eq!(Look::load(&user, &sources).effects, sources.effects);
        let what = Publish {
            effects: Some(Effects {
                ripples: true,
                amount: 50.0,
                ..falling(Falling::None)
            }),
            ..Publish::default()
        };
        publish(&what, &own).unwrap();
        let look = Look::load(&user, &sources);
        assert!(look.effects.ripples);
        assert_eq!(
            (look.effects.falling, look.effects.amount),
            (Falling::None, 4.0)
        );
        assert_eq!(effects(&own), Some(look.effects));
        std::fs::write(own.join(EFFECTS), "falling = \"frogs\"").unwrap();
        assert_eq!(Look::load(&user, &sources).effects, sources.effects);
        forget(&own).unwrap();
        assert_eq!(effects(&own), None);
    }

    #[test]
    fn every_monitor_can_have_its_own_background() {
        let folder = tempfile::tempdir().unwrap();
        let (user, mut sources) = me(folder.path());
        let file = |name: &str, width| {
            let path = folder.path().join(name);
            picture(&path, width, 100);
            path
        };
        sources.background = Some(file("common.png", 100));
        sources.monitors = [("DP-9".to_owned(), file("other.png", 110))].into();
        let own = sources.users.join("sam");
        let widths = || {
            let backgrounds = Look::load(&user, &sources).backgrounds;
            let monitors: Vec<_> = backgrounds
                .monitors
                .iter()
                .map(|(monitor, background)| (monitor.clone(), background.size.width))
                .collect();
            let every = backgrounds.every.map(|background| background.size.width);
            (every, monitors, backgrounds.fit)
        };
        let common = (Some(100.0), vec![("DP-9".into(), 110.0)], Fit::Auto);
        assert_eq!(widths(), common);

        let left = ("DP-2".to_owned(), file("left.png", 120));
        let right = ("DP-1".to_owned(), file("right.png", 130));
        let what = Publish {
            monitors: [left, right].into(),
            ..Publish::default()
        };
        publish(&what, &own).unwrap();
        let wanted = vec![("DP-1".into(), 130.0), ("DP-2".into(), 120.0)];
        assert_eq!(widths(), (None, wanted, Fit::Auto));

        let what = Publish {
            background: Some(file("wide.png", 140)),
            fit: Fit::Spread,
            ..Publish::default()
        };
        publish(&what, &own).unwrap();
        assert_eq!(widths(), (Some(140.0), vec![], Fit::Spread));

        forget(&own).unwrap();
        assert_eq!(widths(), common);
        assert_eq!(std::fs::read_dir(&own).unwrap().count(), 0);
    }

    #[test]
    fn one_background_is_changed_and_the_others_stay() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("sam");
        let file = |name: &str| {
            let path = folder.path().join(name);
            picture(&path, 20, 10);
            Some(path)
        };
        let what = Publish {
            background: file("wall.png"),
            monitors: [("DP-1".to_owned(), file("one.png").unwrap())].into(),
            fit: Fit::Spread,
            ..Publish::default()
        };
        publish(&what, &own).unwrap();
        std::fs::write(own.join("monitor-DP-1.film"), "old").unwrap();
        let changes = Changes {
            monitors: [
                ("DP-1".to_owned(), file("other.png")),
                ("DP-2".to_owned(), file("two.png")),
            ]
            .into(),
            theme: Some(Some("accent = \"#ffb779\"\n".into())),
            ..Changes::default()
        };
        change(&changes, &own).unwrap();
        assert!(still(&own, None).is_some() && still(&own, Some("DP-1")).is_some());
        assert!(!own.join("monitor-DP-1.film").exists());
        assert_eq!(published(&own), ["DP-1".into(), "DP-2".into()].into());
        assert_eq!(fit(&own), Fit::Spread);
        assert!(theme(&own).unwrap().contains("ffb779"));

        let changes = Changes {
            background: Some(None),
            theme: Some(None),
            ..Changes::default()
        };
        change(&changes, &own).unwrap();
        assert!(still(&own, None).is_none() && theme(&own).is_none());
        assert_eq!(published(&own).len(), 2);
    }

    #[test]
    fn names_of_monitors_are_checked() {
        for name in ["DP-1", "HDMI-A-1", "eDP-1", "Virtual-1"] {
            assert!(is_a_monitor(name), "{name}");
        }
        for name in ["", "../DP-1", "DP 1", "DP-1.jpg", &"a".repeat(33)] {
            assert!(!is_a_monitor(name), "{name}");
        }
    }

    #[test]
    fn nothing_is_published_when_one_file_is_wrong() {
        let folder = tempfile::tempdir().unwrap();
        picture(&folder.path().join("wall.png"), 10, 10);
        std::fs::write(folder.path().join("theme"), "accent = 1").unwrap();
        let target = folder.path().join("users/sam");
        let error = publish(
            &Publish {
                background: Some(folder.path().join("wall.png")),
                theme: Some(folder.path().join("theme")),
                ..Publish::default()
            },
            &target,
        )
        .unwrap_err();
        assert!(error.contains("accent"), "{error}");
        assert!(!target.exists());
    }

    #[test]
    fn files_of_other_users_and_links_are_not_read() {
        let folder = tempfile::tempdir().unwrap();
        let (user, _) = me(folder.path());
        let file = folder.path().join("file");
        std::fs::write(&file, "text").unwrap();
        assert_eq!(read_owned(&file, user.id).unwrap(), b"text");
        assert!(read_owned(&file, user.id + 1).is_err());
        let link = folder.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(read_owned(&link, user.id).is_err());
        assert!(read_owned(folder.path(), user.id).is_err());
    }

    #[test]
    fn a_broken_picture_leaves_the_plain_background() {
        let folder = tempfile::tempdir().unwrap();
        let (user, sources) = me(folder.path());
        let own = sources.users.join("sam");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("background.jpg"), "not a picture").unwrap();
        std::fs::write(own.join(PICTURE), "").unwrap();
        let look = Look::load(&user, &sources);
        assert!(look.backgrounds.every.is_none() && look.picture.is_none());
    }

    #[test]
    fn the_frosted_picture_has_round_corners() {
        let window = Size::new(1920.0, 1080.0);
        let small = RgbaImage::from_pixel(640, 360, image::Rgba([9, 9, 9, 255]));
        let Some(Handle::Rgba {
            width,
            height,
            pixels,
            ..
        }) = frost(&soften(&small), &Spot::whole(window), &PANE)
        else {
            panic!("no picture");
        };
        let alpha = |x: u32, y: u32| pixels[((y * width + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(width - 1, height - 1), 0);
        assert_eq!(alpha(width / 2, 0), 255);
        assert_eq!(alpha(width / 2, height / 2), 255);
    }

    #[test]
    fn a_picture_of_any_shape_can_be_frosted() {
        for (width, height) in [(1, 1), (640, 1), (1, 640), (640, 360)] {
            for window in [
                (1.0, 1.0),
                (300.0, 200.0),
                (1920.0, 1080.0),
                (1080.0, 1920.0),
            ] {
                let window = Size::new(window.0, window.1);
                let whole = Spot::whole(window);
                let small = RgbaImage::new(width, height);
                frost(&soften(&small), &whole, &PANE);
                let light = light(&small, Rectangle::with_size(Size::new(1.0, 1.0)));
                assert_eq!(light, Some(0.0));
            }
        }
    }
}
