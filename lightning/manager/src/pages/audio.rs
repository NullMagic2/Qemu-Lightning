//! Native per-VM audio controls. No duplicate editor or separate Save action.
mod host;
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    model::{AudioChange, AudioDriver, HardwareChange, Machine, Request, SoundCard},
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    combo_box::ComboBoxText,
    scale::Scale,
    switch::{Switch, SwitchChangeKind},
    widget_box::WidgetBox,
    widget_object::{OwnedWidget, WidgetObject},
    Button,
};
use std::{cell::Cell, rc::Rc, sync::mpsc};
use uuid::Uuid;

#[derive(Clone)]
struct Edit {
    app: App,
    id: Uuid,
    enabled: bool,
}

impl Edit {
    fn send(&self, change: AudioChange) {
        if self.enabled
            && self
                .app
                .current()
                .is_some_and(|v| v.machine.id == self.id && v.state == "stopped")
        {
            self.app.request(Request::SetHardware {
                id: self.id,
                setting: HardwareChange::Audio(change),
            });
        }
    }

    fn toggle(
        &self,
        title: &str,
        active: bool,
        apply: fn(bool) -> AudioChange,
    ) -> UiResult<Switch> {
        let toggle = Switch::new();
        toggle.set_active(active)?;
        toggle.widget().set_sensitive(self.enabled)?;
        widgets::name(&toggle, tr(title))?;
        let edit = self.clone();
        toggle.on_changed(move |ev| {
            if ev.kind == SwitchChangeKind::Active {
                edit.send(apply(ev.current.active));
            }
        });
        Ok(toggle)
    }

    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        page: &WidgetBox,
        title: &str,
        value: T,
        options: &[(T, &str)],
        apply: fn(T) -> AudioChange,
    ) -> UiResult {
        let combo = widgets::drop_down()?;
        let mut values = Vec::new();
        for &(id, label) in options {
            combo.append_text(tr(label))?;
            values.push(id);
        }
        combo.set_active(values.iter().position(|v| *v == value))?;
        combo.widget().set_sensitive(self.enabled)?;
        widgets::name(&combo, tr(title))?;
        let edit = self.clone();
        combo.connect_changed(move |c| {
            if let Some(i) = c.get_active().ok().flatten() {
                if let Some(&chosen) = values.get(i) {
                    edit.send(apply(chosen));
                }
            }
        });
        line(page, title, "", combo)
    }
}

fn line(page: &WidgetBox, title: &str, detail: &str, control: impl WidgetObject) -> UiResult {
    let row = widgets::setting(None, tr(title), tr(detail), Some(OwnedWidget::new(control)))?;
    widgets::style(&row, "ql-audio-line")?;
    widgets::add(page, row)
}

// Use a full-width native button so both the label and arrow are clickable.
fn section(app: &App, title: &str, summary: &str, open: bool, main: bool) -> UiResult<WidgetBox> {
    let column = widgets::column(6);
    let button = Button::new_empty();
    let header = widgets::row(10);
    header
        .widget()
        .set_expand(hextk::widget_layout::WidgetLayoutAxis::Horizontal, true)?;
    if main {
        let image = icons::glyph(Glyph::Sound, icons::SIZE, Ink::Normal)?;
        widgets::center(&image)?;
        widgets::add(&header, image)?;
    }
    let label = widgets::label(tr(title), "ql-strong")?;
    widgets::center(&label)?;
    widgets::add(&header, label)?;
    let text = widgets::label(summary, "ql-dim")?;
    text.set_xalign(1.);
    widgets::center(&text)?;
    widgets::grow(&header, text)?;
    let arrow = icons::glyph(if open { Glyph::Up } else { Glyph::Down }, 20, Ink::Normal)?;
    widgets::center(&arrow)?;
    widgets::add(&header, arrow)?;
    button.set_child(Some(&OwnedWidget::new(header)))?;
    widgets::style(&button, "ql-disclosure")?;
    widgets::name(&button, tr(title))?;
    let app = app.clone();
    button.connect_clicked(move |_| {
        app.update(|s| {
            if main {
                s.audio_open = !open;
            } else {
                s.advanced_audio_open = !open;
            }
        });
    })?;
    widgets::add(&column, button)?;
    Ok(column)
}

fn advanced(edit: &Edit, m: &Machine) -> UiResult<WidgetBox> {
    let a = &m.audio;
    let body = widgets::column(0);
    let cards = [
        (SoundCard::Hda, "Intel HD Audio"),
        (SoundCard::Ac97, "AC’97"),
    ];
    let card = if a.card == SoundCard::Hda {
        cards[0].1
    } else {
        cards[1].1
    };
    let channels = tr(if a.channels == 2 { "Stereo" } else { "Mono" });
    let summary = format!("{card} · {channels} · {} kHz", a.rate as f64 / 1000.);
    let open = edit.app.read(|s| s.advanced_audio_open);
    let column = section(&edit.app, "Advanced audio", &summary, open, false)?;
    if !open {
        return Ok(column);
    }
    edit.choice(&body, "Sound card", a.card, &cards, AudioChange::Card)?;
    edit.choice(
        &body,
        "Audio backend",
        a.driver,
        &[
            (AudioDriver::Auto, "Automatic"),
            (AudioDriver::Pulse, "PulseAudio / PipeWire"),
            (AudioDriver::Alsa, "ALSA"),
        ],
        AudioChange::Driver,
    )?;
    edit.choice(
        &body,
        "Sample rate",
        a.rate,
        &[(44100, "44.1 kHz"), (48000, "48 kHz"), (96000, "96 kHz")],
        AudioChange::Rate,
    )?;
    edit.choice(
        &body,
        "Output channels",
        a.channels,
        &[(1, "Mono"), (2, "Stereo")],
        AudioChange::Channels,
    )?;
    edit.choice(
        &body,
        "Buffer size",
        a.buffer_ms,
        &[
            (25, "25 ms"),
            (50, "50 ms"),
            (100, "100 ms"),
            (200, "200 ms"),
        ],
        AudioChange::Buffer,
    )?;
    let timings = [
        (10, "10 ms"),
        (20, "20 ms"),
        (40, "40 ms"),
        (80, "80 ms"),
        (160, "160 ms"),
    ];
    let available: Vec<_> = timings
        .into_iter()
        .filter(|(ms, _)| *ms <= a.buffer_ms)
        .collect();
    edit.choice(
        &body,
        "Target latency",
        a.latency_ms,
        &available,
        AudioChange::Latency,
    )?;
    widgets::add(&column, body)?;
    Ok(column)
}

// Keep the stable server identifier independent of the device's friendly label.
fn endpoint_label(name: &str) -> String {
    if name.chars().count() <= 26 {
        name.into()
    } else {
        format!(
            "{}…{}",
            name.chars().take(16).collect::<String>(),
            name.chars()
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        )
    }
}

fn endpoint(
    edit: &Edit,
    title: &str,
    current: &str,
    change: fn(String) -> AudioChange,
    loading: Rc<Cell<bool>>,
) -> UiResult<ComboBoxText> {
    let combo = widgets::drop_down()?;
    combo.append(Some(""), tr("System default"))?;
    if !current.is_empty() {
        combo.append(Some(current), &endpoint_label(current))?;
    }
    combo.set_active(Some(usize::from(!current.is_empty())))?;
    combo.widget().set_size_request(180, -1);
    widgets::name(&combo, tr(title))?;
    let edit = edit.clone();
    combo.connect_changed(move |c| {
        if loading.get() {
            return;
        }
        if let Ok(Some(id)) = c.get_active_id() {
            edit.send(change(id));
        }
    });
    Ok(combo)
}

fn populate(combo: &ComboBoxText, devices: Vec<(String, String)>) -> UiResult {
    let selected = combo.get_active_id().unwrap_or_default();
    combo.remove_all();
    combo.append(Some(""), tr("System default"))?;
    let mut index = 0;
    for (i, (key, name)) in devices.iter().enumerate() {
        if key == &selected {
            index = i + 1;
        }
        combo.append(Some(key), &endpoint_label(name))?;
    }
    // A disconnected USB device stays selected until explicitly changed.
    if !selected.is_empty() && index == 0 {
        combo.append(Some(&selected), &endpoint_label(&selected))?;
        index = devices.len() + 1;
    }
    combo.set_active(Some(index))?;
    Ok(())
}

fn background<T: Send + 'static>(
    app: &App,
    job: impl FnOnce() -> T + Send + 'static,
    done: impl Fn(T) + 'static,
) -> UiResult {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("audio-settings".into())
        .spawn(move || {
            let _ = tx.send(job());
        })?;
    app.main_loop().timeout_add(40, move || {
        match rx.try_recv() {
            Ok(value) => done(value),
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(_) => {}
        }
        false
    })?;
    Ok(())
}

pub(crate) fn panel(app: &App, machine: &Machine, stopped: bool) -> UiResult<Panel> {
    let edit = Edit {
        app: app.clone(),
        id: machine.id,
        enabled: stopped,
    };
    let a = &machine.audio;
    let (local, open) = app.read(|s| (!s.remote, s.audio_open));
    let column = section(app, "Audio", "", open, true)?;
    if !open {
        return widgets::panel(column, "ql-row ql-audio");
    }
    let body = widgets::column(0);
    widgets::margins(&body, [24, 0, 4, 4])?;
    let mic = edit.toggle(
        "Microphone access",
        machine.microphone_passthrough,
        AudioChange::Microphone,
    )?;
    let loading = Rc::new(Cell::new(false));
    let selectable = local && a.driver != AudioDriver::Alsa;
    let sink = endpoint(
        &edit,
        "Output device",
        if a.driver == AudioDriver::Alsa {
            ""
        } else {
            &a.sink
        },
        AudioChange::Sink,
        loading.clone(),
    )?;
    let source = endpoint(
        &edit,
        "Input device",
        if a.driver == AudioDriver::Alsa {
            ""
        } else {
            &machine.microphone_source
        },
        AudioChange::Source,
        loading.clone(),
    )?;
    let test = widgets::button(Some(Glyph::Play), tr("Test sound"), "ql-neutral ql-small")?;
    let scale = Scale::horizontal_with_range(0., 100., 1.)?;
    scale.set_draw_value(false)?;
    scale.set_round_digits(0);
    scale.set_has_origin(true);
    scale.set_value(a.volume.into())?;
    scale.widget().set_size_request(155, 32);
    widgets::name(&scale, tr("VM volume"))?;
    let percent = widgets::label(&format!("{}%", a.volume), "ql-strong")?;
    percent.widget().set_size_request(46, -1);
    percent.set_xalign(1.);
    widgets::center(&percent)?;
    let busy = Rc::new(Cell::new(false));
    let refresh = Rc::new({
        let mic = mic.downgrade();
        let scale = scale.downgrade();
        let test = test.downgrade();
        let sink = sink.widget().downgrade();
        let source = source.widget().downgrade();
        let busy = busy.clone();
        move || -> UiResult {
            let (Some(mic), Some(scale), Some(test), Some(sink), Some(source)) = (
                mic.upgrade(),
                scale.upgrade(),
                test.upgrade(),
                sink.upgrade(),
                source.upgrade(),
            ) else {
                return Ok(());
            };
            scale.widget().set_sensitive(stopped)?;
            sink.set_sensitive(stopped && selectable)?;
            source.set_sensitive(stopped && selectable && mic.is_active())?;
            test.widget()
                .set_sensitive(local && scale.value() > 0. && !busy.get())?;
            Ok(())
        }
    });
    refresh()?;
    {
        let refresh = refresh.clone();
        mic.on_changed(move |_| report(refresh()));
    }
    let volume = Rc::new(Cell::new(a.volume));
    {
        let app = app.clone();
        let id = machine.id;
        let refresh = refresh.clone();
        let label = percent.clone();
        let volume = volume.clone();
        scale.connect_value_changed(move |v| {
            let n = v.round() as u8;
            if stopped && volume.replace(n) != n {
                report(label.set_text(format!("{n}%")).map_err(Into::into));
                report(refresh());
                app.queue_volume(id, n);
            }
        });
    }
    {
        let app = app.clone();
        let sink = sink.clone();
        let audio = a.clone();
        test.connect_clicked(move |_| {
            if busy.replace(true) {
                return;
            }
            report(refresh());
            let mut settings = audio.clone();
            settings.output = true;
            settings.volume = volume.get();
            settings.sink = sink.get_active_id().unwrap_or_default();
            let target = app.clone();
            let finish = busy.clone();
            let reset = refresh.clone();
            if let Err(error) = background(
                &app,
                move || host::preview(settings),
                move |result| {
                    finish.set(false);
                    report(reset());
                    if let Err(reason) = result {
                        target.error(&format!(
                            "{}\n{reason}",
                            tr("Could not play the test sound.")
                        ));
                    }
                },
            ) {
                busy.set(false);
                report(refresh());
                app.error(&error.to_string());
            }
        })?;
    }

    let outputs = widgets::row(10);
    widgets::add(&outputs, sink.clone())?;
    widgets::add(&outputs, test)?;
    line(&body, "Output device", "", outputs)?;
    let level = widgets::row(10);
    let icon = icons::glyph(Glyph::Sound, 18, Ink::Dim)?;
    widgets::center(&icon)?;
    widgets::add(&level, icon)?;
    widgets::grow(&level, scale)?;
    widgets::add(&level, percent)?;
    line(&body, "VM volume", "", level)?;
    line(
        &body,
        "Microphone access",
        "Allow this VM to use your microphone.",
        mic,
    )?;
    line(&body, "Input device", "", source.clone())?;
    if !local {
        super::note(&body, "Audio devices are managed on the remote host.")?;
    } else if !selectable {
        super::note(&body, "ALSA uses the system default devices.")?;
    }
    widgets::add(&body, advanced(&edit, machine)?)?;
    if selectable && stopped {
        background(app, host::Devices::query, move |devices| {
            if sink.widget().is_destroyed() {
                return;
            }
            loading.set(true);
            report(populate(&sink, devices.outputs));
            report(populate(&source, devices.inputs));
            loading.set(false);
        })?;
    }
    widgets::add(&column, body)?;
    widgets::panel(column, "ql-row ql-audio")
}
