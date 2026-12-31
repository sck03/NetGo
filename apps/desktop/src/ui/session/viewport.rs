//! The sole source of geometry for painting, hit testing and IME placement.
use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct Viewport(Rc<Cell<Option<Bounds<Pixels>>>>);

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
                    viewport.0.set(Some(picture));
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

    pub fn map(&self, position: Point<Pixels>, dragging: bool) -> Option<(u16, u16)> {
        let bounds = self.0.get()?;
        let axis = |delta: Pixels, length: Pixels| {
            let fraction = delta / length;
            if length <= px(0.)
                || !fraction.is_finite()
                || (!dragging && !(0.0..=1.0).contains(&fraction))
            {
                return None;
            }
            Some((fraction.clamp(0., 1.) * u16::MAX as f32).round() as u16)
        };
        Some((
            axis(position.x - bounds.origin.x, bounds.size.width)?,
            axis(position.y - bounds.origin.y, bounds.size.height)?,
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
            v.0.set(Some(picture));
            assert_eq!(
                v.map(at(590. * scale, 354. * scale), false),
                Some((32768, 32768))
            );
            assert_eq!(v.map(picture.origin, false), Some((0, 0)));
            assert_eq!(v.map(at(60. * scale, 354. * scale), false), None);
            assert_eq!(
                v.map(at(1190. * scale, 830. * scale), true),
                Some((65535, 65535))
            );
            assert_eq!(v.map(at(590. * scale, 756. * scale), false), None);
            assert_eq!(v.map(at(f32::NAN, 0.), true), None);
        }
        let tall = Bounds::new(at(20., 30.), size(px(640.), px(720.)));
        v.0.set(Some(
            ObjectFit::Contain.get_bounds(tall, size(1920.into(), 1080.into())),
        ));
        assert_eq!(v.map(at(300., 120.), false), None);
        assert_eq!(v.map(at(660., 570.), false), Some((65535, 65535)));
        v.clear();
        assert_eq!(v.map(at(340., 390.), true), None);
    }
}
