//! A local preedit belongs to a single focused viewing interval. Only commits
//! cross the network. A delayed callback cannot type into a rebound session.
use super::*;
use std::ops::Range;

pub(super) struct Composition {
    viewer: WeakEntity<SessionWindow>,
    marked: Vec<u16>,
    selection: Range<usize>,
}

impl Composition {
    pub fn new(viewer: WeakEntity<SessionWindow>) -> Self {
        Self {
            viewer,
            marked: Vec::new(),
            selection: 0..0,
        }
    }

    pub fn composing(&self) -> bool {
        !self.marked.is_empty()
    }

    fn clear(&mut self) {
        self.marked.clear();
        self.selection = 0..0;
    }
}

pub(super) fn handles(event: &KeyDownEvent, composing: bool) -> bool {
    let key = &event.keystroke;
    let m = key.modifiers;
    composing
        || event.prefer_character_input
        || (!m.control
            && !m.platform
            && (!m.alt || cfg!(target_os = "macos"))
            && (key.key == "space"
                || key.key.chars().count() == 1
                || key
                    .key_char
                    .as_ref()
                    .is_some_and(|s| s.chars().any(|c| !c.is_control()))))
}

impl EntityInputHandler for Composition {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.marked.get(range.clone())?;
        *adjusted = Some(range);
        Some(String::from_utf16_lossy(text))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing().then_some(0..self.marked.len())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.clear();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear();
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        let id = cx.entity_id();
        let _ = self.viewer.update(cx, |this, _| {
            if this
                .ime
                .as_ref()
                .is_some_and(|active| active.entity_id() == id)
                && this.can_type(window)
            {
                this.send_input(vec![RemoteInput::Text {
                    text: text.into(),
                    id: None,
                }]);
            }
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.clear();
        if text.len() > netgo_core::remote::input::TEXT_LIMIT {
            return;
        }
        self.marked.extend(text.encode_utf16());
        let end = self.marked.len();
        self.selection = selected
            .filter(|r| r.start <= r.end && r.end <= end)
            .unwrap_or(end..end);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        picture: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let p = window.mouse_position();
        let mut origin = picture.origin;
        if picture.contains(&p) {
            origin = p;
        }
        Some(Bounds::new(origin, size(px(1.), px(18.))))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.selection.end)
    }
}

// Real-window tests use the same GPUI text protocol as the platform adapter.
// Returning a handler also lets them retain a stale callback across focus changes.
#[cfg(all(test, windows))]
impl SessionWindow {
    pub(in crate::ui) fn test_ime_handler(&self) -> impl gpui_kit::InputHandler + use<> {
        gpui_kit::ElementInputHandler::new(
            Bounds::default(),
            self.ime.clone().expect("viewer has no active IME handler"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyDownEvent, Keystroke, handles};
    #[test]
    fn local_text_and_physical_keys_are_exclusive() {
        let key = |s: &'static str| KeyDownEvent {
            keystroke: Keystroke::parse(s).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        assert!(handles(&key("a"), false));
        assert!(handles(&key("space"), false));
        assert!(!handles(&key("ctrl-a"), false));
        assert!(!handles(&key("left"), false));
        assert!(!handles(&key("enter"), false));
        assert!(handles(&key("enter"), true));
        assert!(handles(&key("backspace"), true));
    }
}
