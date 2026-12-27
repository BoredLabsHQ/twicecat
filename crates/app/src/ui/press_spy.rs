//! Reports a left press over its content without taking it.
//!
//! `mouse_area(..).on_press(..)` captures the press, and a sweeten column picks
//! an item only from a press nobody captured
//! (`sweeten-0.14.0/src/widget/column.rs:636-650`). The rail needs both: the
//! app must know which item was pressed, to tell a click from the end of a
//! drag.

use iced::advanced::Shell;
use iced::{Element, Event, mouse, touch};

use super::wrapper::{EventHook, Wrapper};

/// Publishes `message` when the left button, or a finger, goes down over
/// `content`.
pub fn press_spy<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    message: M,
) -> Element<'a, M> {
    Element::new(Wrapper {
        content: content.into(),
        hook: PressSpy { message },
    })
}

struct PressSpy<M> {
    message: M,
}

impl<M: Clone> EventHook<M> for PressSpy<M> {
    /// Whoever captured the press (a button inside, say) keeps it.
    fn after(&self, event: &Event, over: bool, shell: &mut Shell<'_, M>) {
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if pressed && !shell.is_event_captured() && over {
            shell.publish(self.message.clone());
        }
    }
}
