//! The sole source of geometry for painting, hit testing and IME placement.
use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct Painted {
    scale: f32,
    first: Point<f32>,
    last: Point<f32>,
}

#[derive(Clone, Default)]
pub(super) struct Viewport(Rc<Cell<Option<Painted>>>);

impl Viewport {
    pub fn clear(&self) {
        self.0.set(None);
    }

    pub fn video(
        &self,
        image: Arc<RenderImage>,
        ime: Option<(FocusHandle, Entity<ime::Composition>)>,
    ) -> impl IntoElement + use<> {
        let viewport = self.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let picture = ObjectFit::Contain.get_bounds(bounds, image.size(0));
                viewport.clear();
                if picture.size.width <= px(0.) || picture.size.height <= px(0.) {
                    return;
                }
                if window
                    .paint_image(bounds, picture, Default::default(), image, 0, false)
                    .is_ok()
                {
                    viewport.painted(picture, window.scale_factor());
                    if let Some((focus, input)) = ime {
                        window.handle_input(&focus, ElementInputHandler::new(picture, input), cx);
                    }
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full()
    }

    fn painted(&self, bounds: Bounds<Pixels>, scale: f32) {
        // GPUI snaps each painted edge independently, rounding half pixels
        // towards zero. The far edge is outside the last addressable pixel.
        let snap = |edge: Pixels| {
            let p = edge.as_f32() * scale;
            (p.abs() - 0.5).ceil().copysign(p)
        };
        self.0.set(Some(Painted {
            scale,
            first: point(snap(bounds.left()), snap(bounds.top())),
            last: point(snap(bounds.right()) - 1., snap(bounds.bottom()) - 1.),
        }));
    }

    pub fn map(&self, position: Point<Pixels>, dragging: bool) -> Option<(u16, u16)> {
        let painted = self.0.get()?;
        let axis = |value: Pixels, first: f32, last: f32| {
            let p = (value.as_f32() * painted.scale).round();
            if !p.is_finite()
                || !first.is_finite()
                || !last.is_finite()
                || first > last
                || (!dragging && !(first..=last).contains(&p))
            {
                return None;
            }
            let fraction = (p.clamp(first, last) - first) / (last - first).max(1.);
            Some((fraction * u16::MAX as f32).round() as u16)
        };
        Some((
            axis(position.x, painted.first.x, painted.last.x)?,
            axis(position.y, painted.first.y, painted.last.y)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, ObjectFit, Viewport, point, px, size};

    #[test]
    fn painted_bounds_handle_bars_dpi_drag_and_invalid_layout() {
        let v = Viewport::default();
        let at = |x, y| point(px(x), px(y));
        assert_eq!(v.map(at(590., 354.), false), None);
        for scale in [1., 1.25, 1.5] {
            let stage = Bounds::new(
                at(0., 92. * scale),
                size(px(1180. * scale), px(524. * scale)),
            );
            let picture = ObjectFit::Contain.get_bounds(stage, size(960.into(), 540.into()));
            v.painted(picture, scale);
            let (x, y) = v.map(at(590. * scale, 354. * scale), false).unwrap();
            assert!(x.abs_diff(32768) < 100 && y.abs_diff(32768) < 100);
            assert_eq!(v.map(at(60. * scale, 354. * scale), false), None);
            assert_eq!(
                v.map(at(1190. * scale, 830. * scale), true),
                Some((65535, 65535))
            );
            assert_eq!(v.map(at(590. * scale, 756. * scale), false), None);
            assert_eq!(v.map(at(f32::NAN, 0.), true), None);
        }
        let tall = Bounds::new(at(20., 30.), size(px(640.), px(720.)));
        v.painted(
            ObjectFit::Contain.get_bounds(tall, size(1920.into(), 1080.into())),
            1.,
        );
        assert_eq!(v.map(at(300., 120.), false), None);
        assert_eq!(v.map(at(20., 210.), false), Some((0, 0)));
        assert_eq!(v.map(at(659., 569.), false), Some((65535, 65535)));
        assert_eq!(v.map(at(659., 570.), false), None);
        assert_eq!(v.map(at(660., 569.), false), None);
        assert_eq!(v.map(at(660., 570.), true), Some((65535, 65535)));
        v.clear();
        assert_eq!(v.map(at(340., 390.), true), None);
    }

    #[test]
    fn physical_pixels_round_trip_through_viewer_and_host_at_native_resolution() {
        let v = Viewport::default();
        let host_pixel = |wire: u16, length: u32| (u32::from(wire) * (length - 1) + 32767) / 65535;
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for length in [720, 1080, 1280, 1366, 1440, 1920, 2560, 3840, 7680] {
                let logical = |physical: u32| px(physical as f32 / scale);
                let side = logical(length);
                v.painted(
                    Bounds::new(point(logical(37), logical(13)), size(side, side)),
                    scale,
                );
                for pixel in 0..length {
                    let position = point(logical(pixel + 37), logical(length - 1 - pixel + 13));
                    let (x, y) = v.map(position, false).unwrap();
                    assert_eq!(host_pixel(x, length), pixel);
                    assert_eq!(host_pixel(y, length), length - 1 - pixel);
                }
            }
        }
    }
}
