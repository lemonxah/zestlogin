use iced::advanced::renderer::Style;
use iced::{Color, Event, Point, Size, mouse, window};
use iced_test::core::renderer::Headless;
use iced_test::core::{Font, Pixels, clipboard};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use zestlogin::app::{App, Message, Pointer};
use zestlogin::config::Config;
use zestlogin::film::{self, Film, Playing, Reel};
use zestlogin::layout::{self, Fit};
use zestlogin::look::{Background, Backgrounds, Look, Publish, Sources, publish};
use zestlogin::memory::Memory;
use zestlogin::palette::Palette;
use zestlogin::screens::Monitor;
use zestlogin::users::User;
use zestlogin::view;
use zestwall_engine::{Falling, Settings as Effects};

const COVER: zestwall_engine::Size = zestwall_engine::Size::new(640.0, 160.0);

fn make(folder: &Path, name: &str, source: &str, more: &[&str]) -> std::path::PathBuf {
    let path = folder.join(name);
    let done = Command::new("/usr/bin/ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            source,
        ])
        .args(more)
        .arg(&path)
        .status()
        .unwrap();
    assert!(done.success(), "{name}");
    path
}

const SCREEN: Size = Size::new(640.0, 360.0);
const HALVES: &str = "color=red:size=320x160:rate=20:duration=0.5[a];color=blue:size=320x160:rate=20:duration=0.5[b];[a][b]hstack";

#[test]
#[ignore = "needs ffmpeg and bubblewrap"]
fn videos_and_gifs_play_in_a_loop() {
    let folder = tempfile::tempdir().unwrap();
    for (name, more) in [
        ("a.mp4", &["-pix_fmt", "yuv420p"][..]),
        ("a.webm", &[]),
        ("a.mkv", &[]),
        ("a.gif", &[]),
    ] {
        let path = make(folder.path(), name, HALVES, more);
        let file = File::open(&path).unwrap();
        let (picture, moves) = film::first(&file, COVER).unwrap();
        assert!(moves, "{name}");
        assert_eq!(picture.dimensions(), (640, 160), "{name}");
        let red = picture.get_pixel(100, 80).0;
        let blue = picture.get_pixel(500, 80).0;
        assert!(red[0] > 230 && red[2] < 25, "{name}: {red:?}");
        assert!(blue[2] > 230 && blue[0] < 25, "{name}: {blue:?}");

        let (tell, hear) = channel();
        let start = Instant::now();
        let mut film = Film::play(&Reel::new(file), COVER, Playing::default(), move || {
            let _ = tell.send(());
        })
        .unwrap();
        while film.shown.as_ref().is_none_or(|frame| frame.number < 25) {
            hear.recv_timeout(Duration::from_secs(5)).expect(name);
            film.advance();
        }
        assert!(start.elapsed() > Duration::from_millis(1000), "{name}");
    }
}

#[test]
#[ignore = "needs ffmpeg and bubblewrap"]
fn other_files_are_refused() {
    let folder = tempfile::tempdir().unwrap();
    let list = folder.path().join("list.m3u8");
    std::fs::write(&list, "#EXTM3U\n#EXTINF:1,\n/etc/hostname\n").unwrap();
    let text = folder.path().join("text.mp4");
    std::fs::write(&text, "not a film").unwrap();
    for path in [list, text] {
        let what = Publish {
            background: Some(path.clone()),
            ..Publish::default()
        };
        let target = folder.path().join("users");
        let error = publish(&what, &target).unwrap_err();
        assert!(error.contains(path.to_str().unwrap()), "{error}");
        assert!(!target.exists());
    }
    let still = make(folder.path(), "one.gif", HALVES, &["-frames:v", "1"]);
    let (_, moves) = film::first(&File::open(still).unwrap(), COVER).unwrap();
    assert!(!moves);
}

fn draw(app: &App, monitor: &str, size: Size) -> image::RgbaImage {
    draw_window(app, window::Id::unique(), monitor, size)
}

fn draw_window(app: &App, id: window::Id, monitor: &str, size: Size) -> image::RgbaImage {
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(16.0),
        Some("wgpu"),
    ))
    .expect("a graphics card");
    let mut interface = UserInterface::build(
        view::window(app, id, Some(monitor)),
        size,
        Cache::new(),
        &mut renderer,
    );
    let _ = interface.update(
        &[Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        )],
        mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard::Null,
        &mut Vec::new(),
    );
    let style = Style {
        text_color: Color::WHITE,
    };
    interface.draw(
        &mut renderer,
        &iced::Theme::Dark,
        &style,
        mouse::Cursor::Unavailable,
    );
    let whole = Size::new(size.width as u32, size.height as u32);
    let pixels = renderer.screenshot(whole, 1.0, Color::BLACK);
    image::RgbaImage::from_raw(whole.width, whole.height, pixels).unwrap()
}

#[test]
#[ignore = "needs ffmpeg, bubblewrap and a graphics card"]
fn a_wide_film_is_spread_over_the_monitors() {
    let folder = tempfile::tempdir().unwrap();
    let path = make(folder.path(), "a.mp4", HALVES, &["-pix_fmt", "yuv420p"]);
    let own = folder.path().join("sam");
    let user = User {
        name: "sam".into(),
        id: nix::unistd::getuid().as_raw(),
        ..User::default()
    };
    let sources = Sources {
        users: folder.path().into(),
        ..Sources::default()
    };
    let monitor = |name: &str, x| Monitor {
        name: name.into(),
        width: 320.0,
        height: 160.0,
        x,
        scale: 1.0,
        ..Monitor::default()
    };
    for (fit, wanted) in [
        (
            Fit::Auto,
            [[254, 0, 0], [254, 0, 0], [0, 0, 254], [0, 0, 254]],
        ),
        (
            Fit::Repeat,
            [[254, 0, 0], [0, 0, 254], [254, 0, 0], [0, 0, 254]],
        ),
    ] {
        let what = Publish {
            background: Some(path.clone()),
            fit,
            ..Publish::default()
        };
        publish(&what, &own).unwrap();
        let mut app = App::new(
            Config::default(),
            vec![user.clone()],
            Vec::new(),
            Memory::default(),
            chrono::Local::now(),
        );
        app.handle(Message::Monitors(vec![vec![
            monitor("DP-1", 0.0),
            monitor("DP-2", 320.0),
        ]]));
        let look = Look::load(&user, &sources);
        app.handle(Message::Loaded("sam".into(), Box::new(look)));
        app.instant += Duration::from_secs(2);
        let reels = app.reels();
        assert_eq!(reels.len(), 1);
        let (reel, cover) = &reels[0];
        let (tell, hear) = channel();
        let cover = layout::shared_size(*cover);
        let film = Film::play(reel, cover, Playing::default(), move || {
            let _ = tell.send(());
        });
        app.films.insert(reel.id, film.unwrap());
        hear.recv_timeout(Duration::from_secs(5)).unwrap();
        app.handle(Message::Film(reel.id));
        let frame = app.films[&reel.id].shown.clone().unwrap();
        assert_eq!(Arc::strong_count(&frame.film), 2);
        let mut seen = Vec::new();
        for name in ["DP-1", "DP-2"] {
            app.looks.get_mut("sam").unwrap().backgrounds.every =
                app.look().backgrounds.every.clone().map(|mut background| {
                    let green = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]));
                    background.still =
                        iced::widget::image::Handle::from_rgba(1, 1, green.into_raw());
                    background
                });
            let picture = draw(&app, name, Size::new(320.0, 160.0));
            for x in [40, 280] {
                seen.push(picture.get_pixel(x, 80).0);
            }
        }
        for (seen, wanted) in seen.iter().zip(wanted) {
            let close = (0..3).all(|part| seen[part].abs_diff(wanted[part]) < 12);
            assert!(close, "{fit:?}: {seen:?} and not {wanted:?}");
        }
    }
}

fn dressed(effects: Effects) -> App {
    let user = User {
        name: "sam".into(),
        ..User::default()
    };
    let mut app = App::new(
        Config::default(),
        vec![user],
        Vec::new(),
        Memory::default(),
        chrono::Local::now(),
    );
    app.size = SCREEN;
    let stripes = image::RgbaImage::from_fn(640, 360, |x, _| {
        let light = if x / 8 % 2 == 0 { 60 } else { 200 };
        image::Rgba([light, light, light, 255])
    });
    let look = Look {
        backgrounds: Backgrounds {
            every: Some(Background::new(stripes.into(), None)),
            ..Backgrounds::default()
        },
        effects,
        ..Look::default()
    };
    app.handle(Message::Loaded("sam".into(), Box::new(look)));
    app.instant += Duration::from_secs(2);
    app
}

fn differs(one: &image::RgbaImage, other: &image::RgbaImage) -> usize {
    one.pixels()
        .zip(other.pixels())
        .filter(|(one, other)| (0..3).any(|part| one.0[part].abs_diff(other.0[part]) > 24))
        .count()
}

#[test]
#[ignore = "needs a graphics card"]
fn effects_are_drawn_over_a_still_background() {
    let plain = draw(&dressed(Effects::default()), "none", SCREEN);
    let mut calm = dressed(Effects {
        ripples: true,
        ..Effects::default()
    });
    assert!(!calm.is_drifting());
    let flat = draw(&calm, "none", SCREEN);
    assert_eq!(differs(&plain, &flat), 0);

    for step in 0..12 {
        calm.instant += Duration::from_millis(16);
        let at = Point::new(200.0 + 10.0 * step as f32, 180.0);
        calm.point(None, Pointer::At(at));
        calm.point(None, Pointer::Pressed);
        calm.handle(Message::Frame(calm.instant));
    }
    assert!(calm.is_drifting());
    let waves = draw(&calm, "none", SCREEN);
    assert!(differs(&flat, &waves) > 500, "{}", differs(&flat, &waves));

    let mut trail = dressed(Effects {
        gas: true,
        particles: true,
        ..Effects::default()
    });
    assert!(!trail.is_drifting());
    let still = draw(&trail, "none", SCREEN);
    assert_eq!(differs(&plain, &still), 0);
    for step in 0..20 {
        trail.instant += Duration::from_millis(16);
        let at = Point::new(200.0 + 10.0 * step as f32, 180.0);
        trail.point(None, Pointer::At(at));
        trail.handle(Message::Frame(trail.instant));
    }
    assert!(trail.is_drifting());
    let gas = draw(&trail, "none", SCREEN);
    assert!(differs(&plain, &gas) > 2000, "{}", differs(&plain, &gas));
    for _ in 0..1200 {
        let next = trail.instant + Duration::from_millis(16);
        trail.handle(Message::Frame(next));
    }
    assert!(!trail.is_drifting());
    let gone = draw(&trail, "none", SCREEN);
    assert_eq!(differs(&plain, &gone), 0);

    let mut snow = dressed(Effects {
        falling: Falling::Snow,
        amount: 4.0,
        ..Effects::default()
    });
    assert!(snow.is_drifting());
    for _ in 0..60 {
        let next = snow.instant + Duration::from_millis(16);
        snow.handle(Message::Frame(next));
    }
    let snowy = draw(&snow, "none", SCREEN);
    assert!(differs(&plain, &snowy) > 100, "{}", differs(&plain, &snowy));
}

#[test]
#[ignore = "needs a graphics card"]
fn everything_that_falls_is_drawn() {
    let folder = std::env::var_os("ZESTLOGIN_PICTURES");
    let plain = draw(&dressed(Effects::default()), "none", SCREEN);
    let mut pictures: Vec<image::RgbaImage> = Vec::new();
    for falling in Falling::ALL {
        let mut app = dressed(Effects {
            falling,
            amount: 4.0,
            ..Effects::default()
        });
        for _ in 0..90 {
            let next = app.instant + Duration::from_millis(16);
            app.handle(Message::Frame(next));
        }
        let picture = draw(&app, "none", SCREEN);
        let count = differs(&plain, &picture);
        assert_eq!(count > 100, falling != Falling::None, "{falling:?} {count}");
        assert!(pictures.iter().all(|other| differs(other, &picture) > 100));
        if let Some(folder) = &folder {
            let name = format!("falling-{}.png", falling.name());
            picture.save(Path::new(folder).join(name)).unwrap();
        }
        pictures.push(picture);
    }
}

#[test]
#[ignore = "needs a graphics card and saves pictures in ZESTLOGIN_PICTURES"]
fn the_trail_of_the_pointer_is_saved_as_pictures() {
    let Some(folder) = std::env::var_os("ZESTLOGIN_PICTURES") else {
        return;
    };
    let wallpaper = std::env::var_os("ZESTLOGIN_WALLPAPER").map(|path| image::open(path).unwrap());
    let theme = std::env::var_os("ZESTLOGIN_THEME")
        .map(|path| Palette::parse(&std::fs::read_to_string(path).unwrap()).unwrap());
    let size = Size::new(1920.0, 1080.0);
    let mut app = dressed(Effects {
        gas: true,
        particles: true,
        ..Effects::default()
    });
    app.size = size;
    let mut look = app.look().clone();
    look.palette = theme.unwrap_or_default();
    look.backgrounds.every = wallpaper.map(|picture| Background::new(picture, None));
    app.handle(Message::Loaded("sam".into(), Box::new(look)));
    app.instant += Duration::from_secs(2);
    let id = window::Id::unique();
    app.main = Some(id);
    for step in 0..150 {
        app.instant += Duration::from_millis(16);
        let part = step as f32 / 90.0;
        if part < 1.0 {
            let at = Point::new(
                180.0 + 1500.0 * part,
                560.0 + 260.0 * (part * std::f32::consts::TAU * 1.4).sin(),
            );
            app.point(None, Pointer::At(at));
        }
        app.handle(Message::Frame(app.instant));
        if [30, 60, 89, 149].contains(&step) {
            draw_window(&app, id, "none", size)
                .save(Path::new(&folder).join(format!("trail-{step:03}.png")))
                .unwrap();
        }
    }
}
