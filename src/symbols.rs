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
pub static EYE: LazyLock<Handle> = symbol!(
    r#"<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/>"#
);
pub static CLOSED_EYE: LazyLock<Handle> = symbol!(
    r#"<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/><path d="M4 20L20 4"/>"#
);
pub static PERSON: LazyLock<Handle> =
    symbol!(r#"<circle cx="12" cy="8.5" r="4"/><path d="M4.5 20a7.5 7.5 0 0 1 15 0"/>"#);
pub static PEOPLE: LazyLock<Handle> = symbol!(
    r#"<circle cx="9" cy="8.5" r="3.5"/><path d="M2.5 19.5a6.5 6.5 0 0 1 13 0M15.5 5.3a3.5 3.5 0 0 1 0 6.4M18 14.2a6.5 6.5 0 0 1 3.5 5.3"/>"#
);
pub static BACK: LazyLock<Handle> =
    symbol!(r#"<path d="M9.5 5L4 10.5 9.5 16M4.5 10.5H15a5 5 0 0 1 0 10h-3"/>"#);
pub static KEYBOARD: LazyLock<Handle> = symbol!(
    r#"<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6 10h.01M9 10h.01M12 10h.01M15 10h.01M18 10h.01M8 14h8"/>"#
);
pub static SPEAKER: LazyLock<Handle> = symbol!(
    r#"<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5zM15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"/>"#
);
pub static BATTERY: LazyLock<Handle> =
    symbol!(r#"<rect x="2.5" y="7.5" width="16" height="9" rx="2"/><path d="M21.5 10.5v3"/>"#);
pub static CHARGING: LazyLock<Handle> = symbol!(
    r#"<rect x="2.5" y="7.5" width="16" height="9" rx="2"/><path d="M21.5 10.5v3M11.5 9l-3 3.2h4l-3 3"/>"#
);
pub static ERASE: LazyLock<Handle> =
    symbol!(r#"<path d="M8.5 6h12v12h-12L3 12zM12 9.5l5 5M17 9.5l-5 5"/>"#);
pub static SHIFT: LazyLock<Handle> = symbol!(r#"<path d="M12 4.5l7 7.5h-3.5v6.5h-7V12H5z"/>"#);
pub static WINDOW: LazyLock<Handle> = symbol!(
    r#"<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M3 9h18M6 6.8h.01M8.5 6.8h.01"/>"#
);
pub static SORT: LazyLock<Handle> = symbol!(r#"<path d="M8 9.5l4-4 4 4M8 14.5l4 4 4-4"/>"#);
pub static CHECK: LazyLock<Handle> = symbol!(r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#);
pub static ALERT: LazyLock<Handle> =
    symbol!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 7.5v5.5M12 16.4h.01"/>"#);
pub static NO_KEYBOARD: LazyLock<Handle> = symbol!(
    r#"<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6 10h.01M9 10h.01M12 10h.01M15 10h.01M18 10h.01M8 14h8M4 20.5L20 3.5"/>"#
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
