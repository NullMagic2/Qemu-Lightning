//! Module: lightning.manager.session
//! Purpose: Send one request at a time to the backend worker and remember why each was sent.
//! Created: 2026-12-25
//! Architecture: No widgets. The worker thread owns the VMs; this side owns only the queue, so a
//! reply is always matched to the action that asked for it.
use crate::{
    drag,
    model::{Action, Request},
    transfers,
    worker::{self, Command, Response},
};
use std::{collections::VecDeque, path::PathBuf, sync::mpsc, sync::Arc, thread::JoinHandle};
use uuid::Uuid;

const MAX_QUEUE: usize = 16;

/// What a pending request is for, which decides how its reply is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Connect,
    Refresh,
    Applications(Uuid),
    GuestTools,
    Console(Uuid),
    Shutdown,
    ClosingGuests,
    PowerOffAll,
    Close,
    Snapshots(Uuid),
    Usb(Uuid),
    User,
}

impl Origin {
    pub fn of(request: &Request) -> Self {
        match request {
            Request::List => Self::Refresh,
            Request::SetupTransfers(_) => Self::GuestTools,
            Request::Applications { id, .. } => Self::Applications(*id),
            Request::Console(id) => Self::Console(*id),
            Request::BeginShutdown(None) => Self::ClosingGuests,
            Request::BeginShutdown(Some(_)) | Request::Action {
                action: Action::Shutdown | Action::PowerOff, ..
            } => Self::Shutdown,
            Request::PowerOffWorkspace => Self::PowerOffAll,
            Request::CloseWorkspace { .. } => Self::Close,
            Request::Snapshots(id) => Self::Snapshots(*id),
            Request::UsbDevices(id) => Self::Usb(*id),
            _ => Self::User,
        }
    }
}

/// The worker thread ended without being asked to.
#[derive(Debug)]
pub struct Stopped;

pub struct Session {
    commands: mpsc::Sender<Command>,
    responses: mpsc::Receiver<Response>,
    worker: Option<JoinHandle<()>>,
    pending: Option<Origin>,
    queue: VecDeque<Command>,
    pub connected: bool,
}

impl Session {
    pub fn open(
        directory: PathBuf,
        binaries: PathBuf,
        drags: drag::Registry,
        accelerated: bool,
        decoder: Arc<dyn transfers::PhotoDecoder>,
        host_clipboard: Option<Arc<dyn lightning_manager_core::clipboard::HostClipboard>>,
    ) -> Self {
        let (commands, responses, worker) = worker::spawn_with_backends(
            directory,
            binaries,
            drags,
            accelerated,
            decoder,
            host_clipboard,
        );
        Self {
            commands,
            responses,
            worker: Some(worker),
            pending: None,
            queue: VecDeque::new(),
            connected: false,
        }
    }

    pub fn idle(&self) -> bool {
        self.pending.is_none() && self.queue.is_empty()
    }

    pub fn pending(&self) -> Option<Origin> {
        self.pending
    }

    /// Queue a command and send it at once when nothing else is running.
    pub fn send(&mut self, command: Command) -> Result<(), Stopped> {
        if self.queue.len() < MAX_QUEUE {
            self.queue.push_back(command);
        }
        self.advance()
    }

    /// Forget waiting work, for example before the workspace closes.
    pub fn clear(&mut self) {
        self.queue.clear();
    }

    pub fn advance(&mut self) -> Result<(), Stopped> {
        if self.pending.is_some() {
            return Ok(());
        }
        let ready = matches!(
            self.queue.front(),
            Some(Command::Connect(_) | Command::Run(Request::CloseWorkspace { .. }))
        ) || (self.connected && !self.queue.is_empty());

        if !ready {
            return Ok(());
        }
        let Some(command) = self.queue.pop_front() else {
            return Ok(());
        };
        self.pending = Some(match &command {
            Command::Connect(_) => Origin::Connect,
            Command::Run(request) => Origin::of(request),
        });
        self.commands.send(command).map_err(|_| {
            self.pending = None;
            self.connected = false;
            Stopped
        })
    }

    pub fn poll(&mut self) -> Option<(Origin, Response)> {
        let response = self.responses.try_recv().ok()?;
        let origin = self.pending.take().unwrap_or(Origin::User);

        match origin {
            Origin::Connect => self.connected = response.is_ok(),
            Origin::Refresh if response.is_err() => {
                self.connected = false;
                self.queue
                    .retain(|cmd| matches!(cmd, Command::Run(Request::CloseWorkspace { .. })));
            }
            _ => {}
        }
        Some((origin, response))
    }

    pub fn join(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
