//! Module: lightning.manager.display.bell
//! Purpose: Wake the interface from the display thread and the display thread from the interface.
//! Created: 2026-12-25
//! Architecture: The interface side is a future for the HexTk context; the thread side is an
//! eventfd that joins the guest socket in one poll call.
use std::{
    future::poll_fn,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::Mutex,
    task::{Poll, Waker},
};

#[derive(Default)]
pub struct Bell(Mutex<Ring>);

#[derive(Default)]
struct Ring {
    rung: bool,
    waiting: Option<Waker>,
}

impl Bell {
    pub fn ring(&self) {
        let waker = {
            let mut ring = self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            ring.rung = true;
            ring.waiting.take()
        };

        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Wait for the next ring. Rings before the wait are not lost, only merged.
    pub async fn rung(&self) {
        poll_fn(|task| {
            let mut ring = self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            if std::mem::take(&mut ring.rung) {
                return Poll::Ready(());
            }
            ring.waiting = Some(task.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// An eventfd that a poll call can wait on.
pub struct Signal(OwnedFd);

impl Signal {
    pub fn new() -> io::Result<Self> {
        // SAFETY: a fresh descriptor is owned by nothing else.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };

        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the descriptor was just created and checked.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn raise(&self) {
        let one = 1_u64;
        // SAFETY: the buffer is eight readable bytes; a full counter is already raised.
        unsafe { libc::write(self.0.as_raw_fd(), (&raw const one).cast(), 8) };
    }

    pub fn clear(&self) {
        let mut count = 0_u64;
        // SAFETY: the buffer is eight writable bytes and the descriptor does not block.
        unsafe { libc::read(self.0.as_raw_fd(), (&raw mut count).cast(), 8) };
    }

    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}
