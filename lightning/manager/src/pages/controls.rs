//! Module: lightning.manager.pages.controls
//! Purpose: Show the start, pause or resume button and the power menu beside the tabs.
//! Created: 2026-12-25
//! Architecture: The menu also holds the display commands that need a running guest.
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    menu::{self, Item, Mark},
    model::{Action, Request},
    state::Power,
    widgets::{self, report, UiResult},
};
use hextk::{widget_box::WidgetBox, widget_object::OwnedWidget, Button};

const CARET: u32 = 18;
const POWER_GAP: i16 = 8;

/// The main power button for a state, shared with the display and application pages.
pub fn toggle(app: &App, power: Power, text: bool) -> UiResult<Button> {
    let (glyph, caption, look) = match power {
        Power::Running | Power::Busy | Power::Stopping => (Glyph::Pause, "Pause", "ql-neutral"),
        Power::Paused => (Glyph::Play, "Resume", "ql-berry"),
        Power::Off => (Glyph::Play, "Start", "ql-berry"),
    };
    let shown = if text { tr(caption) } else { "" };
    let button = widgets::button(Some(glyph), shown, &format!("{look} ql-control"))?;
    widgets::name(&button, tr(caption))?;
    button
        .widget()
        .set_sensitive(!matches!(power, Power::Busy | Power::Stopping))?;
    let app = app.clone();
    button.connect_clicked(move |_| app.toggle_power())?;
    Ok(button)
}

pub fn fill(app: &App, line: &WidgetBox, power: Power, text: bool) -> UiResult {
    if matches!(power, Power::Off | Power::Stopping) {
        return Ok(());
    }
    let pause = toggle(app, power, text)?;
    pause.widget().set_tooltip_text(Some(tr(if power == Power::Paused { "Resume" } else { "Pause" })))?;
    widgets::grow(line, pause)?;
    let content = widgets::row(POWER_GAP);
    let icon = icons::glyph(Glyph::Power, icons::SIZE, Ink::Normal)?;
    let caret = icons::glyph(Glyph::Down, CARET, Ink::Normal)?;
    widgets::center(&icon)?;
    widgets::center(&caret)?;
    widgets::add(&content, icon)?;
    widgets::add(&content, caret)?;
    let button = Button::new_empty();
    button.set_child(Some(&OwnedWidget::new(content)))?;
    widgets::style(&button, "ql-neutral ql-power")?;
    widgets::center(&button)?;
    widgets::name(&button, tr("Power"))?;
    button.widget().set_tooltip_text(Some(tr("Power")))?;
    let app = app.clone();
    let anchor = button.widget().clone();
    button.connect_clicked(move |_| report(menu::open(&anchor, app.context(), items(&app))))?;
    widgets::grow(line, button)
}

fn items(app: &App) -> Vec<Item> {
    let act = |run: fn(&App)| {
        let app = app.clone();
        move || run(&app)
    };
    let mut items = vec![
        Item::new(Mark::Icon(Glyph::Restart), tr("Restart"), act(restart)),
        Item::new(Mark::Icon(Glyph::Power), tr("Shut down"), act(shut_down)),
        Item::new(
            Mark::Icon(Glyph::Close),
            tr("Force power off"),
            act(power_off),
        ),
        Item::new(
            Mark::Icon(Glyph::Keyboard),
            tr("Send Ctrl+Alt+Del"),
            act(|app| app.display().send_control_alt_delete()),
        )
        .divided(),
        Item::new(
            Mark::Icon(Glyph::Display),
            tr("Reconnect display"),
            act(App::reconnect_display),
        ),
    ];

    if let Some(view) = app
        .current()
        .filter(|v| !matches!(v.machine.network, crate::model::Network::None))
    {
        let connected = view.machine.network_connected;
        let caption = if connected {
            "Disconnect network"
        } else {
            "Connect network"
        };
        let handle = app.clone();
        items.push(Item::new(
            Mark::Icon(Glyph::Network),
            tr(caption),
            move || {
                handle.request(Request::SetNetwork {
                    id: view.machine.id,
                    connected: !connected,
                });
            },
        ));
    }
    if app.display().has_sound() {
        let muted = app.display().muted();
        let (glyph, caption) = if muted {
            (Glyph::Sound, "Unmute sound")
        } else {
            (Glyph::Muted, "Mute sound")
        };
        let handle = app.clone();
        items.push(Item::new(Mark::Icon(glyph), tr(caption), move || {
            handle.display().set_muted(!muted);
        }));
    }
    items
}

fn restart(app: &App) {
    let handle = app.clone();
    app.confirm(
        "Restart immediately?",
        "Unsaved work inside this guest can be lost.",
        "Restart",
        move || handle.action(Action::Reset),
    );
}

fn shut_down(app: &App) {
    let handle = app.clone();
    let name = app
        .current()
        .map(|view| view.machine.name)
        .unwrap_or_default();
    app.confirm("Shut down VM?", &name, "Shut down", move || {
        handle.action(Action::Shutdown)
    });
}

fn power_off(app: &App) {
    let handle = app.clone();
    app.confirm("Power off VM?", "This immediately powers off this VM. Unsaved guest data will be lost. The manager stays open.", "Power off", move || handle.action(Action::PowerOff));
}
