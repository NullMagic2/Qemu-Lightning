//! Module: lightning.manager.chooser
//! Purpose: Pick files and folders with the desktop's chooser.
//! Created: 2026-12-25
//! Architecture: HexTk uses the portal when one runs and its own dialog otherwise. The chooser is
//! kept alive by its response handler and answers through one callback.
use crate::{
    app::App,
    i18n::tr,
    icons::{Glyph, Ink},
    widgets::{self, report, UiResult},
};
use hextk::{
    dialog::ResponseId,
    entry::Entry,
    file_chooser::{FileChooserAction, FileChooserNative},
    file_filter::FilterMimeDatabase,
    widget_box::WidgetBox,
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

const MACHINE_PATTERNS: &str = "*.json;*.qcow2;*.qcow;*.raw;*.img";
const FOLDER_ICON: u32 = 16;
const PATH_GAP: i16 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Machine,
    Icon,
    File,
    Folder,
}

impl App {
    /// Show the chooser and call back only when a path was accepted.
    pub fn choose_path(&self, title: &str, pick: Pick, chosen: impl Fn(PathBuf) + 'static) {
        report(self.open_chooser(title, pick, Rc::new(chosen)));
    }

    fn open_chooser(&self, title: &str, pick: Pick, chosen: Rc<dyn Fn(PathBuf)>) -> UiResult {
        let action = if pick == Pick::Folder {
            FileChooserAction::SelectFolder
        } else {
            FileChooserAction::Open
        };
        let chooser = Rc::new(FileChooserNative::new(
            Some(tr(title)),
            Some(self.window()),
            action,
            Some(tr("Open")),
            Some(tr("Cancel")),
            self.context().clone(),
            FilterMimeDatabase::new(),
        )?);
        let files = chooser.chooser();
        files.set_local_only(true)?;

        if pick == Pick::Icon {
            let images = files.add_pattern_filter(
                tr("Icon images"),
                "*.png;*.jpg;*.jpeg;*.webp;*.PNG;*.JPG;*.JPEG;*.WEBP",
            )?;
            files.set_filter(Some(&images))?;
        } else if pick == Pick::Machine {
            let machines = files
                .add_pattern_filter(tr("Qemu definitions and disk images"), MACHINE_PATTERNS)?;
            files.add_pattern_filter(tr("All files"), "*")?;
            files.set_filter(Some(&machines))?;
        }
        chooser.native_dialog().set_modal(true)?;
        // The handler owns the chooser until it answers, then lets it go.
        let held = RefCell::new(Some(chooser.clone()));
        chooser
            .native_dialog()
            .connect_response(move |(_, response)| {
                let Some(chooser) = held.borrow_mut().take() else {
                    return;
                };

                if *response == ResponseId::ACCEPT {
                    if let Ok(Some(path)) = chooser.get_filename() {
                        chosen(path);
                    }
                }
            });
        chooser.show()?;
        Ok(())
    }

    /// A path entry with a browse button. Remote paths can only be typed.
    pub fn path_field(&self, value: &str, pick: Pick) -> UiResult<(WidgetBox, Entry)> {
        let line = widgets::row(PATH_GAP);
        let entry = Entry::new(value)?;
        widgets::grow(&line, entry.clone())?;

        if !self.read(|state| state.remote) {
            let browse = widgets::icon_button(
                Glyph::Folder,
                FOLDER_ICON,
                Ink::Normal,
                tr("Choose a path"),
                "ql-neutral ql-small",
            )?;
            let app = self.clone();
            let field = entry.clone();
            browse.connect_clicked(move |_| {
                let field = field.clone();
                app.choose_path("Choose a path", pick, move |path| {
                    report(field.set_text(&path.to_string_lossy()).map_err(Into::into));
                });
            })?;
            widgets::add(&line, browse)?;
        }
        Ok((line, entry))
    }
}
