//! Module: lightning.manager.drag
//! Purpose: Share explicit display drag gestures with the authenticated guest service.
//! Created: 2026-10-09
//! Architecture: Per-VM copy-only state; the interface and the backend share no native pointers.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    task::{Context, Poll, Waker},
    time::Instant,
};

#[derive(Default)]
pub struct State {
    pub console: Mutex<Option<PathBuf>>,
    pub armed: AtomicBool,
    pub local_gesture: AtomicBool,
    pub incoming: Mutex<Vec<Drop>>,
    pub(crate) outgoing: Mutex<Outgoing>,
}

#[derive(Default)]
pub(crate) struct Outgoing {
    pub offer: Option<(Instant, Vec<PathBuf>)>,
    waiter: Option<Waker>,
}

impl State {
    /// Update armed state and wake any UI waiter immediately on disarm.
    pub fn set_armed(&self, armed: bool) {
        self.set_gesture(armed, false);
    }

    pub fn set_gesture(&self, armed: bool, local: bool) {
        let Ok(mut slot) = self.outgoing.lock() else {
            return;
        };
        if !local && self.local_gesture.load(Ordering::Acquire) {
            return;
        }
        self.local_gesture.store(armed && local, Ordering::Release);
        self.armed.store(armed, Ordering::Release);
        if !armed {
            slot.offer.take();
            slot.wake();
        }
    }

    /// Publish exported guest files and wake any waiting display drag task immediately.
    pub fn publish_outgoing(&self, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        let mut slot = self.outgoing.lock().map_err(|_| "Drag state unavailable")?;
        if !self.armed.load(Ordering::Acquire) {
            return Err("Drag gesture ended");
        }
        slot.offer = Some((Instant::now(), paths));
        slot.wake();
        Ok(())
    }

    /// Wake the UI directly, without blocking a worker thread on every click.
    pub fn poll_outgoing(&self, cx: &Context<'_>) -> Poll<Option<(Instant, Vec<PathBuf>)>> {
        let Ok(mut slot) = self.outgoing.lock() else {
            return Poll::Ready(None);
        };
        if !self.local_gesture.load(Ordering::Acquire) {
            return Poll::Ready(None);
        }
        if let Some(offer) = slot.offer.take() {
            return Poll::Ready(Some(offer));
        }
        slot.waiter = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Outgoing {
    fn wake(&mut self) {
        if let Some(waiter) = self.waiter.take() {
            waiter.wake();
        }
    }
}

pub struct Drop {
    pub files: Vec<(String, String)>,
    pub x: u64,
    pub y: u64,
}
pub type Registry = Arc<Mutex<HashMap<uuid::Uuid, Weak<State>>>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::AtomicUsize, task::Wake};

    #[test]
    fn wake_on_publish_and_disarm() {
        #[derive(Default)]
        struct Count(AtomicUsize);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let count = Arc::new(Count::default());
        let waker = Waker::from(count.clone());
        let cx = Context::from_waker(&waker);
        let state = State::default();
        state.set_gesture(true, true);
        assert!(state.poll_outgoing(&cx).is_pending());
        state
            .publish_outgoing(vec![PathBuf::from("guest.txt")])
            .unwrap();
        assert_eq!(count.0.load(Ordering::Relaxed), 1);
        let Poll::Ready(Some((_, paths))) = state.poll_outgoing(&cx) else {
            panic!()
        };
        assert_eq!(paths, vec![PathBuf::from("guest.txt")]);
        assert!(state.poll_outgoing(&cx).is_pending());
        state.set_gesture(false, true);
        assert_eq!(count.0.load(Ordering::Relaxed), 2);
        assert!(matches!(state.poll_outgoing(&cx), Poll::Ready(None)));
    }
}
