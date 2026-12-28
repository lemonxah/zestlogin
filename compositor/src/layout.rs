use smithay::output::Mode;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};
use zestlogin::config::{self, Rotation};

pub type Area = Rectangle<i32, Logical>;

pub fn transform(rotation: Rotation) -> Transform {
    match rotation {
        Rotation::None => Transform::Normal,
        Rotation::Quarter => Transform::_90,
        Rotation::Half => Transform::_180,
        Rotation::ThreeQuarters => Transform::_270,
    }
}

pub fn logical_size(mode: Mode, scale: f64, transform: Transform) -> Size<i32, Logical> {
    transform
        .transform_size(mode.size)
        .to_f64()
        .to_logical(scale)
        .to_i32_round()
}

pub fn choose_mode(modes: &[Mode], preferred: usize, wanted: Option<config::Mode>) -> usize {
    let Some(wanted) = wanted else {
        return preferred;
    };
    let size = (i32::from(wanted.width), i32::from(wanted.height)).into();
    let fitting = modes
        .iter()
        .enumerate()
        .filter(|(_, mode)| mode.size == size);
    let best = match wanted.rate {
        Some(rate) => fitting
            .map(|(at, mode)| (at, (f64::from(mode.refresh) / 1000.0 - rate).abs()))
            .filter(|(_, distance)| *distance < 1.0)
            .min_by(|one, other| one.1.total_cmp(&other.1))
            .map(|(at, _)| at),
        None => fitting
            .max_by_key(|(at, mode)| (mode.refresh, std::cmp::Reverse(*at)))
            .map(|(at, _)| at),
    };
    best.unwrap_or(preferred)
}

pub fn in_rows(rows: &[Vec<Size<i32, Logical>>]) -> Vec<Area> {
    let width = |row: &Vec<Size<i32, Logical>>| row.iter().map(|size| size.w).sum::<i32>();
    let height = |row: &Vec<Size<i32, Logical>>| row.iter().map(|size| size.h).max().unwrap_or(0);
    let widest = rows.iter().map(width).max().unwrap_or(0);
    let mut areas = Vec::new();
    let mut top = 0;
    for (at, row) in rows.iter().enumerate() {
        let is_last = at + 1 == rows.len();
        let mut left = (widest - width(row)) / 2;
        for size in row {
            let gap = if is_last { 0 } else { height(row) - size.h };
            areas.push(Area::new((left, top + gap).into(), *size));
            left += size.w;
        }
        top += height(row);
    }
    areas
}

pub fn keep_inside(
    areas: &[Area],
    from: Point<f64, Logical>,
    to: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let holds = |point| move |area: &&Area| area.to_f64().contains(point);
    if areas.iter().any(|area| holds(to)(&area)) {
        return to;
    }
    let Some(area) = areas.iter().find(holds(from)).or(areas.first()) else {
        return to;
    };
    let area = area.to_f64();
    let last = |start: f64, length: f64| (start + length - 1.0).max(start);
    (
        to.x.clamp(area.loc.x, last(area.loc.x, area.size.w)),
        to.y.clamp(area.loc.y, last(area.loc.y, area.size.h)),
    )
        .into()
}

pub fn middle(area: Area) -> Point<f64, Logical> {
    let area = area.to_f64();
    (
        area.loc.x + area.size.w / 2.0,
        area.loc.y + area.size.h / 2.0,
    )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: i32, height: i32, refresh: i32) -> Mode {
        Mode {
            size: (width, height).into(),
            refresh,
        }
    }

    fn wanted(width: u16, height: u16, rate: Option<f64>) -> Option<config::Mode> {
        Some(config::Mode {
            width,
            height,
            rate,
        })
    }

    const SMALL: (i32, i32) = (1920, 1080);
    const LARGE: (i32, i32) = (2560, 1440);

    fn areas(rows: &[&[(i32, i32)]]) -> Vec<Area> {
        let rows: Vec<Vec<_>> = rows
            .iter()
            .map(|row| row.iter().map(|size| (*size).into()).collect())
            .collect();
        in_rows(&rows)
    }

    fn places(rows: &[&[(i32, i32)]]) -> Vec<(i32, i32)> {
        areas(rows)
            .iter()
            .map(|area| (area.loc.x, area.loc.y))
            .collect()
    }

    #[test]
    fn monitors_of_a_row_are_next_to_each_other() {
        assert_eq!(
            places(&[&[SMALL, LARGE, SMALL]]),
            [(0, 0), (1920, 0), (4480, 0)]
        );
    }

    #[test]
    fn rows_are_centred_and_touch_each_other() {
        assert_eq!(
            places(&[&[SMALL], &[SMALL, LARGE]]),
            [(1280, 0), (0, 1080), (1920, 1080)]
        );
        assert_eq!(
            places(&[&[SMALL, LARGE], &[LARGE]]),
            [(0, 360), (1920, 0), (960, 1440)]
        );
    }

    #[test]
    fn modes_are_chosen_by_size_and_rate() {
        let modes = [
            mode(2560, 1440, 59_951),
            mode(2560, 1440, 169_880),
            mode(2560, 1440, 119_998),
            mode(1920, 1080, 60_000),
        ];
        assert_eq!(choose_mode(&modes, 0, None), 0);
        assert_eq!(choose_mode(&modes, 0, wanted(2560, 1440, Some(120.0))), 2);
        assert_eq!(choose_mode(&modes, 0, wanted(2560, 1440, None)), 1);
        assert_eq!(choose_mode(&modes, 0, wanted(1920, 1080, None)), 3);
        assert_eq!(choose_mode(&modes, 0, wanted(2560, 1440, Some(75.0))), 0);
        assert_eq!(choose_mode(&modes, 0, wanted(3840, 2160, None)), 0);
    }

    #[test]
    fn scale_and_rotation_change_the_size() {
        let mode = mode(3840, 2160, 60_000);
        let size = |scale, rotation| {
            let size = logical_size(mode, scale, transform(rotation));
            (size.w, size.h)
        };
        assert_eq!(size(1.0, Rotation::None), (3840, 2160));
        assert_eq!(size(1.5, Rotation::Half), (2560, 1440));
        assert_eq!(size(2.0, Rotation::Quarter), (1080, 1920));
    }

    #[test]
    fn the_pointer_stays_on_the_monitors() {
        let areas = areas(&[&[SMALL, LARGE]]);
        let keep = |from: (f64, f64), to: (f64, f64)| {
            let point = keep_inside(&areas, from.into(), to.into());
            (point.x, point.y)
        };
        assert_eq!(keep((1900.0, 500.0), (1930.0, 510.0)), (1930.0, 510.0));
        assert_eq!(keep((100.0, 100.0), (-5.0, 90.0)), (0.0, 90.0));
        assert_eq!(keep((100.0, 1070.0), (100.0, 1200.0)), (100.0, 1079.0));
        assert_eq!(keep((1930.0, 1400.0), (1900.0, 1400.0)), (1920.0, 1400.0));
        assert_eq!(keep((9.0, 9000.0), (9.0, 9000.0)), (9.0, 1079.0));
    }
}
