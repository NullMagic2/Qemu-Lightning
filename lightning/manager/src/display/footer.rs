//! Windowed controls live outside the guest's input and drawing surface.
use crate::{
    app::App,
    i18n::tr,
    icons::{Glyph, Ink},
    model::{AudioChange, HardwareChange, Network, Request, View},
    state::Power,
    widgets::{self, UiResult},
};
use hextk::{widget_box::WidgetBox, Button, ProgressBar, ProgressBarEllipsize};
use std::cell::RefCell;

pub const HEIGHT: i32 = 38;
pub const GAP: i32 = 12;
const ICON: u32 = 21;

pub struct Footer {
    pub row: WidgetBox,
    fullscreen: Button,
    sound: Button,
    network: Button,
    progress: ProgressBar,
    last: RefCell<Option<(Option<bool>, Option<bool>, String)>>,
}

fn audible(app: &App, view: &View) -> Option<bool> {
    let power = Power::of(view);
    if power == Power::Off {
        return Some(view.machine.audio.output);
    }
    if !power.on() || !view.machine.audio.output {
        return None;
    }
    view.muted.map(|m| !m).or_else(|| {
        let display = app.display();
        display.has_sound().then(|| !display.muted())
    })
}

fn mute(app: &App) {
    let Some(view) = app.current() else { return };
    let Some(on) = audible(app, &view) else {
        return;
    };
    let id = view.machine.id;
    if Power::of(&view) == Power::Off {
        app.request(Request::SetHardware {
            id,
            setting: HardwareChange::Audio(AudioChange::Output(!on)),
        });
    } else if view.muted.is_some() {
        app.request(Request::SetMuted { id, muted: on });
    } else {
        app.display().set_muted(on);
    }
}

fn link(view: &View) -> Option<bool> {
    (!matches!(view.machine.network, Network::None)
        && matches!(Power::of(view), Power::Running | Power::Paused | Power::Off))
    .then_some(view.machine.network_connected)
}

fn describe(button: &Button, text: &str, enabled: bool) -> UiResult {
    button.widget().set_sensitive(enabled)?;
    button.widget().set_tooltip_text(Some(text))?;
    widgets::name(button, text)
}

impl Footer {
    pub fn new() -> UiResult<Self> {
        let row = widgets::row(8);
        let space = widgets::column(0);
        let progress = ProgressBar::new();
        progress.set_show_text(true)?;
        progress.set_ellipsize(ProgressBarEllipsize::End)?;
        widgets::center(&progress)?;
        widgets::grow(&space, progress.clone())?;
        widgets::grow(&row, space)?;
        let button = |glyph, label| -> UiResult<Button> {
            let b =
                widgets::icon_button(glyph, ICON, Ink::Normal, tr(label), "ql-neutral ql-quick")?;
            b.widget().set_size_request(HEIGHT, HEIGHT);
            b.set_focus_on_click(false)?;
            widgets::add(&row, b.clone())?;
            Ok(b)
        };
        let fullscreen = button(Glyph::Expand, "Full screen")?;
        let sound = button(Glyph::Sound, "Mute sound")?;
        let network = button(Glyph::Wifi, "Disconnect network")?;
        Ok(Self {
            row,
            fullscreen,
            sound,
            network,
            progress,
            last: RefCell::default(),
        })
    }

    pub fn attach(&self, app: &App) -> UiResult {
        let handle = app.clone();
        self.fullscreen
            .connect_clicked(move |_| handle.toggle_fullscreen())?;
        let handle = app.clone();
        self.sound.connect_clicked(move |_| mute(&handle))?;
        let handle = app.clone();
        self.network.connect_clicked(move |_| {
            if let Some(view) = handle.current() {
                if let Some(connected) = link(&view) {
                    handle.request(Request::SetNetwork {
                        id: view.machine.id,
                        connected: !connected,
                    });
                }
            }
        })?;
        Ok(())
    }

    pub fn update_progress(&self) -> UiResult {
        let status = lightning_protocol::progress::snapshot().or_else(|| {
            lightning_protocol::progress::recent_notice().map(|text| (String::new(), 0.0, text))
        });
        widgets::set_shown(&self.progress.widget(), status.is_some())?;
        if let Some((caption, fraction, phase)) = status {
            let text = if caption.is_empty() {
                tr(phase).to_owned()
            } else {
                format!("{}  ·  {caption}", tr(phase))
            };
            if self.progress.text().as_deref() != Some(&text) {
                self.progress.set_text(Some(&text))?;
                self.progress.set_fraction(fraction);
                self.progress.widget().queue_draw()?;
            }
        }
        Ok(())
    }

    pub fn render(&self, app: &App, expanded: bool, shortcut: &str) -> UiResult {
        widgets::set_shown(&self.row.widget(), !expanded)?;
        if expanded {
            return Ok(());
        }
        let view = app.current();
        let sound = view.as_ref().and_then(|v| audible(app, v));
        let network = view.as_ref().and_then(link);
        let tip = format!("{} ({shortcut})", tr("Full screen"));
        let key = (sound, network, tip.clone());
        if self.last.borrow().as_ref() == Some(&key) {
            return Ok(());
        }
        describe(&self.fullscreen, &tip, true)?;
        for (button, state, on, off, disable, enable) in [
            (
                &self.sound,
                sound,
                Glyph::Sound,
                Glyph::Muted,
                "Mute sound",
                "Unmute sound",
            ),
            (
                &self.network,
                network,
                Glyph::Wifi,
                Glyph::WifiOff,
                "Disconnect network",
                "Connect network",
            ),
        ] {
            let active = state == Some(true);
            widgets::set_icon(
                button,
                if active { on } else { off },
                ICON,
                if state.is_some() {
                    Ink::Normal
                } else {
                    Ink::Dim
                },
            )?;
            describe(
                button,
                tr(if active { disable } else { enable }),
                state.is_some(),
            )?;
        }
        self.last.replace(Some(key));
        Ok(())
    }
}
