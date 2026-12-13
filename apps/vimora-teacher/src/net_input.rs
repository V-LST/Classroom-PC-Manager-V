//! Bounded, ordered remote input. Only consecutive pointer moves may be replaced.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use vimora_core::InputEvent;

#[derive(Clone, Default)]
pub(crate) struct InputQueue {
    events: Arc<Mutex<VecDeque<InputEvent>>>,
    ready: Arc<Notify>,
}

impl InputQueue {
    /// False means the session must be ended, not that a key-up can be silently lost.
    pub(crate) fn push(&self, event: InputEvent) -> bool {
        let mut events = self.events.lock().unwrap();
        if matches!(event, InputEvent::MouseMove { .. })
            && matches!(events.back(), Some(InputEvent::MouseMove { .. }))
        {
            events.pop_back();
        }
        if events.len() >= 256 {
            return false;
        }
        events.push_back(event);
        drop(events);
        self.ready.notify_one();
        true
    }

    pub(crate) async fn recv(&self) -> InputEvent {
        loop {
            let ready = self.ready.notified();
            if let Some(event) = self.events.lock().unwrap().pop_front() {
                return event;
            }
            ready.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vimora_core::MouseButton;

    #[tokio::test]
    async fn motion_coalesces_without_crossing_button_transitions() {
        let q = InputQueue::default();
        assert!(q.push(InputEvent::MouseMove { x: 0.1, y: 0.1 }));
        assert!(q.push(InputEvent::MouseMove { x: 0.2, y: 0.2 }));
        assert!(q.push(InputEvent::MouseButton {
            button: MouseButton::Left,
            down: true
        }));
        assert!(q.push(InputEvent::MouseMove { x: 0.3, y: 0.3 }));
        assert!(q.push(InputEvent::MouseButton {
            button: MouseButton::Left,
            down: false
        }));
        assert!(matches!(q.recv().await, InputEvent::MouseMove { x, .. } if x == 0.2));
        assert!(matches!(
            q.recv().await,
            InputEvent::MouseButton { down: true, .. }
        ));
        assert!(matches!(q.recv().await, InputEvent::MouseMove { x, .. } if x == 0.3));
        assert!(matches!(
            q.recv().await,
            InputEvent::MouseButton { down: false, .. }
        ));
    }

    #[test]
    fn overloaded_input_is_bounded_and_reported() {
        let q = InputQueue::default();
        for _ in 0..256 {
            assert!(q.push(InputEvent::Text("x".into())));
        }
        assert!(!q.push(InputEvent::Text("overflow".into())));
        assert_eq!(q.events.lock().unwrap().len(), 256);
    }
}
