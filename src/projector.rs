use crate::film::{Frame, Planes};
use iced::advanced::image::Id;
use iced::wgpu;
use iced::widget::image::Handle;
use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse};
use image::RgbaImage;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use zestwall_engine::{SCENE_FLOATS, SHADER, SPRITE_FLOATS, drawings};

const LABEL: Option<&str> = Some("zestlogin background");
const SPRITE: usize = SPRITE_FLOATS * 4;
const FEWEST_SPRITES: usize = 64;

#[derive(Debug, Clone)]
pub enum Picture {
    Film {
        frame: Arc<Frame>,
        soft: bool,
    },
    Still {
        picture: Handle,
        life: Arc<RgbaImage>,
    },
}

#[derive(Debug, Clone)]
pub struct Grid {
    pub size: (u32, u32),
    pub cells: Arc<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct Overlay {
    pub waves: Option<Grid>,
    pub spot: [f32; 4],
    pub gas: Option<Grid>,
    pub haze: [f32; 4],
    pub sprites: Arc<Vec<u8>>,
    pub has_drawings: bool,
}

#[derive(Debug, Clone)]
pub struct Projection {
    pub picture: Option<Picture>,
    pub part: Rectangle,
    pub overlay: Overlay,
    pub window: u64,
    pub radius: f32,
    pub opacity: f32,
}

impl<Message> shader::Program<Message> for Projection {
    type State = ();
    type Primitive = Self;

    fn draw(&self, (): &(), _: mouse::Cursor, _: Rectangle) -> Self {
        self.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Nothing,
    Film(u64, bool),
    Still(Id),
}

enum Life {
    Endless,
    Film(Weak<u64>),
    Still(Weak<RgbaImage>),
}

impl Life {
    fn goes_on(&self) -> bool {
        match self {
            Self::Endless => true,
            Self::Film(film) => film.strong_count() > 0,
            Self::Still(still) => still.strong_count() > 0,
        }
    }
}

struct Place {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    sheets: [u64; 3],
    sprites: Option<wgpu::Buffer>,
}

struct Screen {
    life: Life,
    number: u64,
    size: (u32, u32),
    textures: [wgpu::Texture; 3],
    places: BTreeMap<u64, Place>,
}

struct Sheet {
    texture: wgpu::Texture,
    size: (u32, u32),
    number: u64,
    cells: Option<Arc<Vec<u8>>>,
}

struct Drawings {
    texture: wgpu::Texture,
    are_loaded: bool,
}

pub struct Projector {
    pictures: wgpu::RenderPipeline,
    hazes: wgpu::RenderPipeline,
    flakes: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    linear: bool,
    largest: u32,
    sheets: [Sheet; 2],
    drawings: Drawings,
    screens: BTreeMap<Key, Screen>,
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    entries: [&str; 2],
    buffers: &[wgpu::VertexBufferLayout<'_>],
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: LABEL,
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: LABEL,
        bind_group_layouts: &[layout],
        push_constant_ranges: &[],
    });
    let topology = if buffers.is_empty() {
        wgpu::PrimitiveTopology::TriangleList
    } else {
        wgpu::PrimitiveTopology::TriangleStrip
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: LABEL,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some(entries[0]),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology,
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entries[1]),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

impl shader::Pipeline for Projector {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: LABEL,
            entries: &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniform),
                entry(1, fragment, sampler),
                entry(2, fragment, texture),
                entry(3, fragment, texture),
                entry(4, fragment, texture),
                entry(5, fragment, texture),
                entry(6, fragment, texture),
                entry(7, fragment, texture),
            ],
        });
        let flake = wgpu::VertexBufferLayout {
            array_stride: SPRITE as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        };
        Self {
            pictures: pipeline(device, &layout, format, ["corner", "pixel"], &[]),
            hazes: pipeline(device, &layout, format, ["corner", "haze"], &[]),
            flakes: pipeline(device, &layout, format, ["flake", "speck"], &[flake]),
            layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: LABEL,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..wgpu::SamplerDescriptor::default()
            }),
            linear: format.is_srgb(),
            largest: device.limits().max_texture_dimension_2d,
            sheets: [
                Sheet::new(device, (1, 1), wgpu::TextureFormat::R16Float, 0),
                Sheet::new(device, (1, 1), wgpu::TextureFormat::Rgba16Float, 0),
            ],
            drawings: Drawings {
                texture: layered(device, (1, 1), wgpu::TextureFormat::Rgba8Unorm, 1),
                are_loaded: false,
            },
            screens: BTreeMap::new(),
        }
    }
}

fn texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    layered(device, (width, height), format, 1)
}

fn layered(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    levels: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: LABEL,
        size: extent(width, height),
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn fill(queue: &wgpu::Queue, texture: &wgpu::Texture, bytes: &[u8]) {
    let size = texture.size();
    let row = bytes.len() / size.height as usize;
    queue.write_texture(
        texture.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row as u32),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

impl Drawings {
    fn load(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if std::mem::replace(&mut self.are_loaded, true) {
            return;
        }
        let levels = drawings();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        self.texture = layered(device, levels[0].size, format, levels.len() as u32);
        for (number, level) in (0..).zip(&levels) {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: number,
                    ..self.texture.as_image_copy()
                },
                &level.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(level.size.0 * 4),
                    rows_per_image: Some(level.size.1),
                },
                extent(level.size.0, level.size.1),
            );
        }
    }
}

impl Sheet {
    fn new(
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        number: u64,
    ) -> Self {
        Self {
            texture: texture(device, size, format),
            size,
            number,
            cells: None,
        }
    }

    fn load(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, grid: &Grid) {
        if self.size != grid.size {
            *self = Self::new(device, grid.size, self.texture.format(), self.number + 1);
        }
        let is_known = self
            .cells
            .as_ref()
            .is_some_and(|known| Arc::ptr_eq(known, &grid.cells));
        if !is_known {
            fill(queue, &self.texture, &grid.cells);
            self.cells = Some(grid.cells.clone());
        }
    }
}

impl Picture {
    fn planes(frame: &Frame, soft: bool) -> &Planes {
        match &frame.soft {
            Some(planes) if soft => planes,
            _ => &frame.sharp,
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Film { frame, soft } => {
                let planes = Self::planes(frame, *soft);
                Some((planes.width, planes.height))
            }
            Self::Still {
                picture: Handle::Rgba { width, height, .. },
                ..
            } => Some((*width, *height)),
            Self::Still { .. } => None,
        }
    }
}

impl Screen {
    fn new(device: &wgpu::Device, picture: Option<&Picture>) -> Self {
        let grey = wgpu::TextureFormat::R8Unorm;
        let empty = || texture(device, (1, 1), grey);
        let size = picture.and_then(Picture::size).unwrap_or((1, 1));
        let (life, textures) = match picture {
            None => (Life::Endless, [empty(), empty(), empty()]),
            Some(Picture::Film { frame, soft }) => (
                Life::Film(Arc::downgrade(&frame.film)),
                Picture::planes(frame, *soft)
                    .parts()
                    .map(|plane| texture(device, (plane.width, plane.height), grey)),
            ),
            Some(Picture::Still { life, .. }) => {
                let whole = texture(device, size, wgpu::TextureFormat::Rgba8Unorm);
                (Life::Still(Arc::downgrade(life)), [whole, empty(), empty()])
            }
        };
        Self {
            life,
            number: 0,
            size,
            textures,
            places: BTreeMap::new(),
        }
    }

    fn load(&mut self, queue: &wgpu::Queue, picture: &Picture) {
        match picture {
            Picture::Film { frame, soft } => {
                if std::mem::replace(&mut self.number, frame.number) != frame.number {
                    let planes = Picture::planes(frame, *soft).parts();
                    for (texture, plane) in self.textures.iter().zip(planes) {
                        fill(queue, texture, plane.data);
                    }
                }
            }
            Picture::Still { picture, .. } => {
                if std::mem::replace(&mut self.number, 1) != 1
                    && let Handle::Rgba { pixels, .. } = picture
                {
                    fill(queue, &self.textures[0], pixels);
                }
            }
        }
    }

    fn place(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        sheets: &[Sheet; 2],
        drawings: &Drawings,
        window: u64,
    ) -> &mut Place {
        let [water, gas] = sheets;
        let numbers = [water.number, gas.number, u64::from(drawings.are_loaded)];
        if self
            .places
            .get(&window)
            .is_some_and(|place| place.sheets != numbers)
        {
            self.places.remove(&window);
        }
        self.places.entry(window).or_insert_with(|| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: LABEL,
                size: (SCENE_FLOATS * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let view = |texture: &wgpu::Texture| {
                texture.create_view(&wgpu::TextureViewDescriptor::default())
            };
            let [picture, blue, red] = self.textures.each_ref().map(view);
            let [water, gas] = [water, gas].map(|sheet| view(&sheet.texture));
            let drawings = view(&drawings.texture);
            let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: LABEL,
                layout,
                entries: &[
                    entry(0, buffer.as_entire_binding()),
                    entry(1, wgpu::BindingResource::Sampler(sampler)),
                    entry(2, wgpu::BindingResource::TextureView(&picture)),
                    entry(3, wgpu::BindingResource::TextureView(&blue)),
                    entry(4, wgpu::BindingResource::TextureView(&red)),
                    entry(5, wgpu::BindingResource::TextureView(&water)),
                    entry(6, wgpu::BindingResource::TextureView(&gas)),
                    entry(7, wgpu::BindingResource::TextureView(&drawings)),
                ],
            });
            Place {
                buffer,
                group,
                sheets: numbers,
                sprites: None,
            }
        })
    }
}

impl Place {
    fn load(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, sprites: &[u8]) {
        if sprites.is_empty() {
            return;
        }
        let needed = sprites.len() as u64;
        let buffer = match self.sprites.take() {
            Some(buffer) if buffer.size() >= needed => buffer,
            _ => device.create_buffer(&wgpu::BufferDescriptor {
                label: LABEL,
                size: (sprites.len() / SPRITE)
                    .max(FEWEST_SPRITES)
                    .next_power_of_two() as u64
                    * SPRITE as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        queue.write_buffer(&buffer, 0, sprites);
        self.sprites = Some(buffer);
    }
}

impl Projection {
    fn picture(&self, largest: u32) -> Option<(Key, &Picture)> {
        let picture = self.picture.as_ref()?;
        let (width, height) = picture.size()?;
        if width.max(height) > largest {
            return None;
        }
        let key = match picture {
            Picture::Film { frame, soft } => Key::Film(*frame.film, *soft),
            Picture::Still { picture, .. } => Key::Still(picture.id()),
        };
        Some((key, picture))
    }

    fn values(&self, bounds: &Rectangle, scale: f32, linear: bool) -> [f32; SCENE_FLOATS] {
        let yes = |is_so: bool| f32::from(u8::from(is_so));
        let [left, top, wide, high] = self.overlay.spot;
        let haze = self.overlay.haze;
        [
            self.part.x,
            self.part.y,
            self.part.width,
            self.part.height,
            left,
            top,
            wide,
            high,
            bounds.width,
            bounds.height,
            self.radius,
            self.opacity,
            yes(matches!(self.picture, Some(Picture::Film { .. }))),
            yes(linear),
            yes(self.overlay.waves.is_some()),
            scale,
            haze[0],
            haze[1],
            haze[2],
            haze[3],
        ]
    }
}

impl shader::Primitive for Projection {
    type Pipeline = Projector;

    fn prepare(
        &self,
        projector: &mut Projector,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let Projector {
            layout,
            sampler,
            linear,
            largest,
            sheets,
            drawings,
            screens,
            ..
        } = projector;
        screens.retain(|_, screen| screen.life.goes_on());
        let (key, picture) = self.picture(*largest).unzip();
        let screen = screens
            .entry(key.unwrap_or(Key::Nothing))
            .or_insert_with(|| Screen::new(device, picture));
        if let Some(picture) = picture {
            if picture.size() != Some(screen.size) {
                *screen = Screen::new(device, Some(picture));
            }
            screen.load(queue, picture);
        }
        let grids = [&self.overlay.waves, &self.overlay.gas];
        for (sheet, grid) in sheets.iter_mut().zip(grids) {
            if let Some(grid) = grid {
                sheet.load(device, queue, grid);
            }
        }
        if self.overlay.has_drawings {
            drawings.load(device, queue);
        }
        let place = screen.place(device, layout, sampler, sheets, drawings, self.window);
        let values = self.values(bounds, viewport.scale_factor(), *linear);
        let bytes: Vec<u8> = values.into_iter().flat_map(f32::to_ne_bytes).collect();
        queue.write_buffer(&place.buffer, 0, &bytes);
        place.load(device, queue, &self.overlay.sprites);
    }

    fn draw(&self, projector: &Projector, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let picture = self.picture(projector.largest);
        let key = picture.map_or(Key::Nothing, |(key, _)| key);
        let place = projector
            .screens
            .get(&key)
            .and_then(|screen| screen.places.get(&self.window));
        let Some(place) = place else {
            return true;
        };
        pass.set_bind_group(0, &place.group, &[]);
        if picture.is_some() {
            pass.set_pipeline(&projector.pictures);
            pass.draw(0..3, 0..1);
        }
        if self.overlay.gas.is_some() {
            pass.set_pipeline(&projector.hazes);
            pass.draw(0..3, 0..1);
        }
        let count = (self.overlay.sprites.len() / SPRITE) as u32;
        if let Some(sprites) = place.sprites.as_ref().filter(|_| count > 0) {
            pass.set_pipeline(&projector.flakes);
            pass.set_vertex_buffer(0, sprites.slice(..));
            pass.draw(0..4, 0..count);
        }
        true
    }
}
