use crate::power::Power;
use iced::widget::svg::Handle;
use std::sync::LazyLock;

macro_rules! symbol {
    ($path:literal) => {
        LazyLock::new(|| {
            Handle::from_memory(
                concat!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
                    $path,
                    "</svg>"
                )
                .as_bytes(),
            )
        })
    };
}

pub static ARROW: LazyLock<Handle> = symbol!(r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#);
pub static UP: LazyLock<Handle> = symbol!(r#"<path d="M6 15l6-6 6 6"/>"#);
pub static DOWN: LazyLock<Handle> = symbol!(r#"<path d="M6 9l6 6 6-6"/>"#);
pub static LEFT: LazyLock<Handle> = symbol!(r#"<path d="M15 6l-6 6 6 6"/>"#);
pub static RIGHT: LazyLock<Handle> = symbol!(r#"<path d="M9 6l6 6-6 6"/>"#);
pub static MONITORS: LazyLock<Handle> = symbol!(
    r#"<path d="M2.5 5h10v8h-10zM15.5 7.5h6v5.5h-6zM7.5 13v4M5 17h5M18.5 13v4M16.5 17h4"/>"#
);
static MOON: LazyLock<Handle> =
    symbol!(r#"<path d="M20 14.5A8.5 8.5 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5z"/>"#);
static TURN: LazyLock<Handle> = symbol!(r#"<path d="M20 12a8 8 0 1 1-2.6-5.9M20 3.5V8h-4.5"/>"#);
static SWITCH: LazyLock<Handle> = symbol!(r#"<path d="M12 3v8M6.8 6.5a8 8 0 1 0 10.4 0"/>"#);

pub fn power(power: Power) -> Handle {
    match power {
        Power::Suspend => MOON.clone(),
        Power::Restart => TURN.clone(),
        Power::ShutDown => SWITCH.clone(),
    }
}
