//! Module: lightning.manager.modal
//! Purpose: Show questions, notices and forms on a dimmed layer inside the manager window.
//! Created: 2026-12-25
//! Architecture: Layers stack in one Overlay above the page. Choices run callbacks instead of a
//! nested main loop, so guests keep running behind an open dialog. The display below shows a still
//! picture until the dialog closes.
use crate::{
    app::App,
    i18n::tr,
    icons::{Glyph, Ink},
    layers,
    widgets::{self, report, UiResult},
};
use hextk::{
    dialog::{DialogFlags, MessageButtons, MessageDialog, MessageType, ResponseId},
    entry::Entry,
    overlay::OverlayChildId,
    scrolled_window::ScrolledWindow,
    text_view::TextView,
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::{OwnedWidget, WidgetObject},
    EventBox,
};
use std::rc::Rc;

pub const NARROW: i32 = 370;
pub const WIDE: i32 = 640;
const TOP: i16 = 84;
const EDGE: i16 = 12;
const GAP: i16 = 16;
const CROSS_ICON: u32 = 16;
const TEXT_CHARACTERS: i32 = 46;
const TEXT_HEIGHT: i32 = 340;

/// One footer button. Its action returns true when the dialog may close.
pub struct Choice {
    pub text: String,
    pub primary: bool,
    pub run: Rc<dyn Fn() -> bool>,
}

impl Choice {
    pub fn cancel() -> Self {
        Self::plain("Cancel", || true)
    }

    pub fn plain(text: &str, run: impl Fn() -> bool + 'static) -> Self {
        Self {
            text: tr(text).to_owned(),
            primary: false,
            run: Rc::new(run),
        }
    }

    pub fn primary(text: &str, run: impl Fn() -> bool + 'static) -> Self {
        Self {
            primary: true,
            ..Self::plain(text, run)
        }
    }
}

/// An open dialog in the window's overlay.
pub struct Layer {
    id: OverlayChildId,
    serial: u64,
    accept: Option<Rc<dyn Fn() -> bool>>,
}

pub struct Modal {
    pub title: String,
    pub width: i32,
    pub body: OwnedWidget,
    pub choices: Vec<Choice>,
    pub focus: Option<OwnedWidget>,
}

impl Modal {
    pub fn new(title: &str, body: impl WidgetObject, choices: Vec<Choice>) -> Self {
        Self {
            title: tr(title).to_owned(),
            width: NARROW,
            body: OwnedWidget::new(body),
            choices,
            focus: None,
        }
    }

    pub fn wide(mut self) -> Self {
        self.width = WIDE;
        self
    }

    pub fn focused(mut self, widget: impl WidgetObject) -> Self {
        self.focus = Some(OwnedWidget::new(widget));
        self
    }
}

/// A labelled input: caption above, control below.
pub fn field(caption: &str, control: impl WidgetObject) -> UiResult<WidgetBox> {
    const FIELD_GAP: i16 = 6;
    let column = widgets::column(FIELD_GAP);
    widgets::add(&column, widgets::label(tr(caption), "ql-field")?)?;
    widgets::name(&control, tr(caption))?;
    widgets::add(&column, control)?;
    Ok(column)
}

impl App {
    /// Open a dialog and return its serial for `close_modal`.
    pub fn show_modal(&self, modal: Modal) -> UiResult<u64> {
        let serial = self.next_serial();
        let content = widgets::column(GAP);
        let head = widgets::row(GAP);
        widgets::grow(
            &head,
            widgets::paragraph(&modal.title, "ql-h1", TEXT_CHARACTERS)?,
        )?;

        let cross = widgets::icon_button(
            Glyph::Close,
            CROSS_ICON,
            Ink::Normal,
            tr("Close"),
            "ql-round ql-close",
        )?;
        let app = self.clone();
        cross.connect_clicked(move |_| app.close_modal(serial))?;
        widgets::add_end(&head, cross)?;
        widgets::add(&content, head)?;
        content.pack_start(modal.body, true, true, 0)?;
        let mut accept = None;

        if !modal.choices.is_empty() {
            const CHOICE_GAP: i16 = 9;
            let footer = widgets::row(CHOICE_GAP);
            widgets::align(&footer, WidgetLayoutAxis::Horizontal, WidgetAlignment::End)?;

            for choice in modal.choices {
                let classes = if choice.primary {
                    "ql-berry"
                } else {
                    "ql-neutral"
                };
                let button = widgets::button(None, &choice.text, classes)?;
                let app = self.clone();
                let run = choice.run.clone();
                button.connect_clicked(move |_| app.choose(serial, run.clone()))?;

                if choice.primary {
                    accept = Some(choice.run);
                }
                widgets::add(&footer, button)?;
            }
            widgets::add(&content, footer)?;
        }
        let card = widgets::panel(content, "ql-modal")?;
        card.widget().set_size_request(modal.width, -1);
        widgets::align(&card, WidgetLayoutAxis::Horizontal, WidgetAlignment::Center)?;
        widgets::align(&card, WidgetLayoutAxis::Vertical, WidgetAlignment::Center)?;
        widgets::margins(&card, [EDGE, EDGE, EDGE, EDGE])?;

        if modal.width == NARROW {
            widgets::align(&card, WidgetLayoutAxis::Vertical, WidgetAlignment::Start)?;
            widgets::margins(&card, [EDGE, TOP, EDGE, EDGE])?;
        }
        // The event box keeps pointer input away from the page behind the dialog.
        let shield = EventBox::new();
        shield.set_visible_window(false)?;
        // HexTk clips an overlay child to the corners in the child's own style.
        widgets::style(&shield, "ql-shield")?;
        shield.add(&OwnedWidget::new(widgets::panel(card, "ql-overlay")?))?;
        layers::show_window_behind(self, &shield.widget())?;
        let layer = OwnedWidget::new(shield);
        layer.show_all()?;
        let id = self.overlay().add_overlay(&layer)?;
        self.push_layer(Layer {
            id,
            serial,
            accept,
        });
        self.display().set_covered(true)?;
        self.trap_focus(Some(&layer.widget_state()))?;

        if let Some(focus) = modal.focus {
            self.window().set_focus(Some(&focus))?;
        }
        self.window().widget().queue_draw()?;
        Ok(serial)
    }

    fn choose(&self, serial: u64, run: Rc<dyn Fn() -> bool>) {
        if run() {
            self.close_modal(serial);
        }
    }

    pub fn close_modal(&self, serial: u64) {
        let Some(layer) = self.take_layer(serial) else {
            return;
        };
        // The clicked button lives in this layer, so it is released after its handler returns.
        let app = self.clone();
        self.context().post(move || {
            match app.overlay().remove(layer.id) {
                Ok(widget) => widget.widget_state().destroy(),
                Err(error) => report(Err(error.into())),
            }
            if app.top_layer(|_| ()).is_none() {
                report(app.display().set_covered(false));
                report(app.trap_focus(None));
            }
            report(app.window().widget().queue_draw().map_err(Into::into));
        });
    }

    /// Escape closes the top dialog. Returns false when there is none.
    pub fn dismiss_modal(&self) -> bool {
        let Some(serial) = self.top_layer(Layer::serial) else {
            return false;
        };
        self.close_modal(serial);
        true
    }

    /// Enter in a dialog's text field presses its primary button.
    pub fn accept_modal(&self) {
        let top = self.top_layer(|layer| (layer.serial, layer.accept.clone()));

        if let Some((serial, Some(accept))) = top {
            self.choose(serial, accept);
        }
    }

    pub fn accept_on_enter(&self, entry: &Entry) {
        let app = self.clone();
        entry.connect_activate(move |_| app.accept_modal());
    }

    pub fn confirm(&self, title: &str, detail: &str, action: &str, run: impl Fn() + 'static) {
        let _ = self.confirm_modal(title, detail, action, run);
    }

    pub fn confirm_modal(
        &self,
        title: &str,
        detail: &str,
        action: &str,
        run: impl Fn() + 'static,
    ) -> Option<u64> {
        let body = widgets::paragraph(tr(detail), "ql-dim", TEXT_CHARACTERS);
        let result = body.and_then(|body| {
            self.show_modal(Modal::new(
                title,
                body,
                vec![
                    Choice::cancel(),
                    Choice::primary(action, move || {
                        run();
                        true
                    }),
                ],
            ))
        });
        match result {
            Ok(serial) => Some(serial),
            Err(error) => {
                report(Err(error));
                None
            }
        }
    }

    pub fn notice(&self, title: &str, detail: &str) {
        let body = widgets::paragraph(tr(detail), "ql-dim", TEXT_CHARACTERS);
        report(body.and_then(|body| {
            self.show_modal(Modal::new(
                title,
                body,
                vec![Choice::primary("Close", || true)],
            ))
            .map(drop)
        }));
    }

    pub fn error(&self, message: &str) {
        report((|| {
            let warning = MessageDialog::with_flags(
                Some(self.window()),
                DialogFlags { modal: true, destroy_with_parent: true, ..Default::default() },
                MessageType::Warning,
                MessageButtons::Close,
                tr("Needs attention"),
            )?;
            warning.set_secondary_text(Some(tr(message)))?;
            let dialog = warning.dialog();
            dialog.set_default_response(ResponseId::CLOSE)?;
            dialog.connect_response(|(dialog, _)| dialog.window().widget().destroy());
            dialog.window().widget().set_visible(true)?;
            dialog.window().get_group().add_grab(&OwnedWidget::new(warning))?;
            Ok(())
        })());
    }

    /// Ask for one line of text. An error from the action stays in the dialog.
    pub fn prompt(
        &self,
        title: &str,
        caption: &str,
        value: &str,
        action: &str,
        run: impl Fn(String) -> Result<(), String> + 'static,
    ) {
        report((|| {
            let entry = Entry::new(value)?;
            self.accept_on_enter(&entry);
            let problem = widgets::paragraph("", "ql-error", TEXT_CHARACTERS)?;
            problem.widget().set_no_show_all(true)?;
            let body = widgets::column(GAP);
            widgets::add(&body, field(caption, entry.clone())?)?;
            widgets::add(&body, problem.clone())?;
            let input = entry.clone();
            let accept = Choice::primary(action, move || {
                let text = input.get_text().unwrap_or_default();

                match run(text.trim().to_owned()) {
                    Ok(()) => true,
                    Err(message) => {
                        let _ = problem.set_text(tr(&message));
                        let _ = problem.widget().show();
                        false
                    }
                }
            });
            let modal = Modal::new(title, body, vec![Choice::cancel(), accept]).focused(entry);
            self.show_modal(modal)?;
            Ok(())
        })());
    }

    /// Show long text, editable when an action is given.
    pub fn text(
        &self,
        title: &str,
        value: &str,
        accept: Option<(&str, Rc<dyn Fn(String) -> Result<(), String>>)>,
    ) {
        report((|| {
            let view = TextView::new()?;
            view.set_monospace(true)?;
            view.set_editable(accept.is_some())?;
            let buffer = view.get_buffer();
            buffer.set_text(value)?;
            let scroll = ScrolledWindow::new()?;
            scroll.set_min_content_height(TEXT_HEIGHT);
            scroll.set_child(Some(OwnedWidget::new(view.clone())))?;
            let problem = widgets::paragraph("", "ql-error", TEXT_CHARACTERS)?;
            problem.widget().set_no_show_all(true)?;
            let body = widgets::column(GAP);
            widgets::grow(&body, widgets::panel(scroll, "ql-text")?)?;
            widgets::add(&body, problem.clone())?;
            let choices = match accept {
                None => vec![Choice::primary("Close", || true)],
                Some((action, run)) => vec![
                    Choice::cancel(),
                    Choice::primary(action, move || match run(buffer.text()) {
                        Ok(()) => true,
                        Err(message) => {
                            let _ = problem.set_text(tr(&message));
                            let _ = problem.widget().show();
                            false
                        }
                    }),
                ],
            };
            self.show_modal(Modal::new(title, body, choices).wide().focused(view))?;
            Ok(())
        })());
    }
}

impl Layer {
    pub fn serial(&self) -> u64 {
        self.serial
    }
}
