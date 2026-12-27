//! Keeps the mouse wheel away from closed pick lists.
//!
//! Ctrl + wheel is the zoom gesture, but a closed iced `pick_list` under the
//! pointer takes it as "select the next option"
//! (`iced_widget-0.14.2/src/pick_list.rs:480-520`), so zooming would mute a
//! room or swap an audio device. An open menu still scrolls: its list is an
//! overlay.

use iced::{Element, Event, mouse};

use super::wrapper::{EventHook, Wrapper};

/// `content` that never sees a mouse wheel event.
pub fn no_wheel<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(Wrapper {
        content: content.into(),
        hook: NoWheel,
    })
}

struct NoWheel;

impl<M> EventHook<M> for NoWheel {
    fn hides(&self, event: &Event) -> bool {
        matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }))
    }
}
