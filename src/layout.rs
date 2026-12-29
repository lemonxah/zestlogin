use crate::screens::Rows;
use iced::{Point, Rectangle, Size};

pub use zestwall_engine::Fit;

pub fn shared_size(size: Size) -> zestwall_engine::Size {
    zestwall_engine::Size::new(size.width, size.height)
}

pub fn shared_area(area: Rectangle) -> zestwall_engine::Area {
    zestwall_engine::Area::new(area.x, area.y, area.width, area.height)
}

const BESIDE: f32 = 560.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub area: Rectangle,
    pub canvas: Size,
}

impl Spot {
    pub fn whole(window: Size) -> Self {
        Self {
            area: Rectangle::with_size(window),
            canvas: window,
        }
    }

    pub fn part(&self, inner: Rectangle, picture: Size) -> Rectangle {
        let area = Rectangle::new(
            Point::new(self.area.x + inner.x, self.area.y + inner.y),
            inner.size(),
        );
        covered(area, self.canvas, picture)
    }
}

pub fn desk_size(monitors: &Rows) -> Size {
    monitors.iter().flatten().fold(Size::ZERO, |desk, monitor| {
        Size::new(
            desk.width.max(monitor.x + monitor.width),
            desk.height.max(monitor.y + monitor.height),
        )
    })
}

pub fn unit(window: Size) -> f32 {
    (window.height / 1080.0).clamp(0.7, 2.4)
}

pub fn radius(window: Size) -> f32 {
    26.0 * unit(window)
}

pub fn panel(window: Size) -> Rectangle {
    let unit = unit(window);
    let margin = (28.0 * unit).round();
    let width = (460.0 * unit)
        .round()
        .min(window.width - 2.0 * margin)
        .max(0.0);
    Rectangle::new(
        Point::new(margin, margin),
        Size::new(width, (window.height - 2.0 * margin).max(0.0)),
    )
}

pub fn board(window: Size) -> Rectangle {
    let panel = panel(window);
    let margin = panel.x;
    let left = panel.x + panel.width + margin;
    let beside = window.width - left - margin;
    let (x, width, part) = if beside >= BESIDE * unit(window) {
        (left, beside, 0.45)
    } else {
        (margin, window.width - 2.0 * margin, 0.29)
    };
    let height = window.height * part;
    Rectangle {
        x,
        y: window.height - margin - height,
        width: width.max(0.0),
        height,
    }
}

pub fn desk(rows: &[Vec<Size>], space: Size) -> f32 {
    let widest = rows
        .iter()
        .map(|row| row.iter().map(|size| size.width).sum::<f32>())
        .fold(1.0, f32::max);
    let height: f32 = rows
        .iter()
        .map(|row| row.iter().map(|size| size.height).fold(0.0, f32::max))
        .sum();
    (space.width / widest).min(space.height / height.max(1.0))
}

pub fn pixels(part: Rectangle) -> Rectangle<u32> {
    Rectangle {
        x: part.x.max(0.0).round() as u32,
        y: part.y.max(0.0).round() as u32,
        width: (part.width.round() as u32).max(1),
        height: (part.height.round() as u32).max(1),
    }
}

pub fn covered(area: Rectangle, window: Size, picture: Size) -> Rectangle {
    let scale = (window.width / picture.width).max(window.height / picture.height);
    let left = (picture.width - window.width / scale) / 2.0;
    let top = (picture.height - window.height / scale) / 2.0;
    Rectangle::new(
        Point::new(left + area.x / scale, top + area.y / scale),
        Size::new(area.width / scale, area.height / scale),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::Monitor;

    #[test]
    fn the_panel_fits_every_window() {
        for (width, height) in [(3840.0, 2160.0), (1920.0, 1080.0), (400.0, 300.0)] {
            let window = Size::new(width, height);
            let panel = panel(window);
            assert!(panel.x + panel.width <= width);
            assert!(panel.y + panel.height <= height);
        }
    }

    #[test]
    fn the_keyboard_is_beside_the_panel_or_under_the_field() {
        for (width, height) in [(3840.0, 2160.0), (1920.0, 1080.0), (1024.0, 600.0)] {
            let window = Size::new(width, height);
            let (panel, board) = (panel(window), board(window));
            assert!(board.x >= panel.x + panel.width);
            assert!(board.x + board.width <= width && board.y + board.height <= height);
        }
        let upright = board(Size::new(1080.0, 1920.0));
        assert!(upright.y > 0.66 * 1920.0 && upright.width > 900.0);
    }

    #[test]
    fn the_picture_of_the_desk_fits_its_space() {
        let small = Size::new(1920.0, 1080.0);
        let large = Size::new(2560.0, 1440.0);
        let space = Size::new(640.0, 300.0);
        assert_eq!(desk(&[vec![small, large, small]], space), 0.1);
        assert_eq!(desk(&[vec![large], vec![small]], space), 300.0 / 2520.0);
        assert!(desk(&[], space).is_finite());
    }

    #[test]
    fn monitors_show_neighbouring_parts() {
        let monitor = |x, y, width, height| Monitor {
            x,
            y,
            width,
            height,
            ..Monitor::default()
        };
        let rows = vec![vec![
            monitor(0.0, 0.0, 1920.0, 1080.0),
            monitor(1920.0, 0.0, 2560.0, 1440.0),
        ]];
        let canvas = desk_size(&rows);
        assert_eq!(canvas, Size::new(4480.0, 1440.0));
        let picture = Size::new(2240.0, 720.0);
        let parts: Vec<_> = rows[0]
            .iter()
            .map(|monitor| {
                let area = monitor.area();
                Spot { area, canvas }.part(Rectangle::with_size(area.size()), picture)
            })
            .collect();
        assert_eq!(parts[0].x + parts[0].width, parts[1].x);
        assert_eq!(parts[1].x + parts[1].width, picture.width);
        assert_eq!((parts[0].height, parts[1].height), (540.0, 720.0));
    }

    #[test]
    fn the_covered_part_of_a_wide_picture_starts_beside_the_cut() {
        let window = Size::new(1000.0, 1000.0);
        let part = covered(
            Rectangle::new(Point::ORIGIN, window),
            window,
            Size::new(4000.0, 2000.0),
        );
        assert_eq!(
            part,
            Rectangle::new(Point::new(1000.0, 0.0), Size::new(2000.0, 2000.0))
        );
    }
}
