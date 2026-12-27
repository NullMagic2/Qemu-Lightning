//! Module: lightning.manager.state
//! Purpose: Hold what the window shows, apart from the widgets that show it.
//! Created: 2026-12-25
//! Architecture: Plain data with no toolkit types, so selection and filtering are unit tested.
use crate::model::{Machine, UsbDevice, View};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Display,
    Usb,
    Applications,
    Snapshots,
    Settings,
}

impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Display,
        Self::Usb,
        Self::Applications,
        Self::Snapshots,
        Self::Settings,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }

    /// The tab a number of places away, stopping at both ends.
    pub fn moved(self, places: isize) -> Self {
        let last = Self::ALL.len() - 1;
        Self::ALL[self.index().saturating_add_signed(places).min(last)]
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Display => "Display",
            Self::Usb => "USB",
            Self::Applications => "Applications",
            Self::Snapshots => "Snapshots",
            Self::Settings => "Settings",
        }
    }
}

/// Power state as the interface groups it; anything unknown counts as busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Off,
    Stopping,
    Running,
    Paused,
    Busy,
}

impl Power {
    pub fn of(view: &View) -> Self {
        match view.state.as_str() {
            "stopped" => Self::Off,
            "shutdown" | "stopping" => Self::Stopping,
            "running" | "prelaunch" => Self::Running,
            "paused" | "suspended" => Self::Paused,
            _ => Self::Busy,
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused | Self::Busy => "paused",
            Self::Off | Self::Stopping => "off",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Powered off",
            Self::Stopping => "Shutting down…",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Busy => "Needs attention",
        }
    }

    pub fn on(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsbList {
    pub machine: Machine,
    pub devices: Vec<UsbDevice>,
    pub reserved: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbArtwork {
    Catalog(&'static str),
    Custom(std::sync::Arc<[u8]>),
}

#[derive(Default)]
pub struct State {
    pub views: Vec<View>,
    pub selected: Option<Uuid>,
    /// VMs running in another manager window of the same user that this window
    /// explicitly connected to by clicking Start.
    pub attached: HashSet<Uuid>,
    pub query: String,
    pub tab: Tab,
    /// The display fills the window; the desktop may also have made the window full screen.
    pub expanded: bool,
    pub remote: bool,
    pub audio_open: bool,
    pub advanced_audio_open: bool,
    pub snapshots: Option<Vec<String>>,
    pub usb: Option<UsbList>,
    pub usb_pending: HashSet<String>,
    pub usb_session_icons: std::collections::BTreeMap<String, UsbArtwork>,
    pub usb_art_revision: u64,
}

impl State {
    pub fn current(&self) -> Option<&View> {
        self.views
            .iter()
            .find(|view| Some(view.machine.id) == self.selected)
    }

    /// True when this window may show and connect to a running VM's live session:
    /// the current OS user owns the VM, and either this window started it or the
    /// user explicitly clicked Start in this window to attach to it.
    pub fn is_attached(&self, view: &View) -> bool {
        view.user_owned && (view.owned || self.attached.contains(&view.machine.id))
    }

    /// Power state presented by this manager window. A second manager instance
    /// starts disconnected (Powered off) until the user explicitly clicks Start.
    pub fn power_of(&self, view: &View) -> Power {
        let actual = Power::of(view);
        if actual == Power::Off || self.is_attached(view) {
            actual
        } else {
            Power::Off
        }
    }

    pub fn attach(&mut self, id: Uuid) {
        self.attached.insert(id);
    }

    /// Machines whose names contain the search text, in library order.
    pub fn listed(&self) -> Vec<&View> {
        let query = self.query.trim().to_lowercase();
        self.views
            .iter()
            .filter(|view| view.machine.name.to_lowercase().contains(&query))
            .collect()
    }

    /// Take a new list. Returns true when the selected machine changed.
    pub fn replace(&mut self, views: Vec<View>) -> bool {
        let previous = self.selected;
        self.views = views;
        self.attached.retain(|id| {
            self.views
                .iter()
                .any(|v| v.machine.id == *id && v.user_owned && Power::of(v) != Power::Off)
        });

        if self.current().is_none() {
            self.selected = self
                .views
                .iter()
                .find(|view| view.user_owned)
                .map(|view| view.machine.id);
        }
        let changed = self.selected != previous;

        if changed {
            self.forget_pages();
        }
        changed
    }

    pub fn select(&mut self, id: Uuid) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.forget_pages();
        }
        self.tab = Tab::Display;
    }

    fn forget_pages(&mut self) {
        self.audio_open = false;
        self.advanced_audio_open = false;
        self.snapshots = None;
        self.usb = None;
        self.usb_pending.clear();
    }

    pub fn any_active(&self) -> bool {
        self.views
            .iter()
            .any(|view| view.owned && !matches!(Power::of(view), Power::Off | Power::Stopping))
    }
}

/// Snapshot names as the backend prints them, one per line; an empty list is a sentence.
pub fn snapshot_names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|name| crate::model::snapshot_name(name).is_ok())
        .map(str::to_owned)
        .collect()
}
