//! Local artwork overrides. Changing a picture never sends a USB request.
mod custom;
use crate::{
    app::App,
    chooser::Pick,
    i18n::tr,
    icons::{Glyph, Ink},
    modal::{Choice, Modal},
    model::UsbDevice,
    paths,
    state::UsbArtwork,
    usb_icons,
    widgets::{self as w, report, UiResult},
};
use hextk::{
    combo_box::ComboBoxText, entry::Entry, widget_box::WidgetBox, widget_object::OwnedWidget,
    Button, Label,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs, io,
    path::Path,
    rc::Rc,
    sync::OnceLock,
};

type Choices = BTreeMap<String, String>;
const BROWSE_COLUMNS: usize = 6;
const SEARCH_COLUMNS: usize = 3;

fn read_file(path: &Path) -> io::Result<Choices> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Choices::new()),
        Err(e) => Err(e),
    }
}

fn save_file(path: &Path, key: &str, choice: Option<&str>) -> io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut entries = read_file(path)?;
    if let Some(choice) = choice {
        entries.insert(key.to_owned(), choice.to_owned());
    } else {
        entries.remove(key);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut f = options.open(&tmp)?;
    let result = (|| {
        f.write_all(&serde_json::to_vec_pretty(&entries)?)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn configuration() -> std::path::PathBuf {
    paths::configuration().join("qemu-lightning/usb-icons.json")
}

fn identity(device: &UsbDevice, unique: bool) -> (String, bool) {
    let id = format!("{:04x}:{:04x}", device.vendor, device.product);
    if let Some(serial) = device
        .serial
        .as_deref()
        .map(str::trim)
        .filter(|s| unique && !s.is_empty())
    {
        // The name also disambiguates different disks behind the same bridge.
        (
            format!("{id}:{}:{serial}:{}", serial.len(), device.name),
            true,
        )
    } else {
        (
            format!("{id}:{}:{}:{}", device.bus, device.address, device.name),
            false,
        )
    }
}

struct Target {
    key: String,
    persistent: bool,
    name: String,
    default: &'static str,
    current: UsbArtwork,
    exact: bool,
}

impl Target {
    fn new(app: &App, device: &UsbDevice, default: &'static str) -> Self {
        let unique = app.read(|s| {
            !s.remote
                && s.usb.as_ref().is_some_and(|list| {
                    list.devices
                        .iter()
                        .filter(|other| {
                            other.vendor == device.vendor
                                && other.product == device.product
                                && other.serial == device.serial
                        })
                        .count()
                        <= 1
                })
        });
        let (key, persistent) = identity(device, unique);
        let current = if persistent {
            let file = configuration();
            read_file(&file)
                .ok()
                .and_then(|map| custom::load(&file, map.get(&key)?))
        } else {
            app.read(|s| s.usb_session_icons.get(&key).cloned())
        }
        .unwrap_or(UsbArtwork::Catalog(default));
        let resolved = crate::usb::resolve_icon(device);
        let exact = resolved.exact && resolved.path == default;
        let name = if device.name.is_empty() {
            format!("USB {:04x}:{:04x}", device.vendor, device.product)
        } else {
            device.name.clone()
        };
        Self {
            key,
            persistent,
            name,
            default,
            current,
            exact,
        }
    }
    fn commit(&self, app: &App, selected: &UsbArtwork) -> bool {
        let choice = (*selected != UsbArtwork::Catalog(self.default)).then_some(selected);
        if self.persistent {
            if let Err(e) = custom::persist(&configuration(), &self.key, choice) {
                app.notice(tr("Could not save icon"), &e.to_string());
                return false;
            }
        }
        app.update(|s| {
            if !self.persistent {
                if let Some(p) = choice {
                    s.usb_session_icons.insert(self.key.clone(), p.to_owned());
                } else {
                    s.usb_session_icons.remove(&self.key);
                }
            }
            s.usb_art_revision = s.usb_art_revision.wrapping_add(1);
        });
        true
    }
}

pub(super) fn button(
    app: &App,
    device: &UsbDevice,
    default: &'static str,
    fallback: &str,
    side: u32,
) -> UiResult<Button> {
    let target = Rc::new(Target::new(app, device, default));
    let button = Button::new_empty();
    let image = custom::render(&target.current, fallback, side)?;
    button.set_child(Some(&OwnedWidget::new(image)))?;
    w::style(&button, "usb-picture")?;
    w::center(&button)?;
    let title = format!("{} · {}", tr("Change device icon"), target.name);
    w::name(&button, &title)?;
    button.widget().set_tooltip_text(Some(&title))?;
    let app = app.clone();
    button.connect_clicked(move |_| report(open(&app, target.clone())))?;
    Ok(button)
}

struct Art {
    path: &'static str,
    name: &'static str,
    category: &'static str,
    maker: &'static str,
    family: &'static str,
    label: String,
    search: String,
}

fn catalog() -> &'static [Art] {
    static ALL: OnceLock<Vec<Art>> = OnceLock::new();
    ALL.get_or_init(|| {
        usb_icons::CATALOG_INFO
            .iter()
            .map(|&(path, name, category, maker, family, model)| {
                let label = if model.is_empty() {
                    name.to_owned()
                } else {
                    format!("{maker} {model}")
                };
                let search = normalize(&format!("{maker} {label} {name} {category} {path}"));
                Art {
                    maker,
                    family,
                    path,
                    name,
                    category,
                    label,
                    search,
                }
            })
            .collect()
    })
}

fn normalize(text: &str) -> String {
    text.trim().to_lowercase().replace(['-', '/', '·'], " ")
}

// Use a single button for the picture and caption so clicking either picks the icon.
fn icon_tile(art: &Art, searching: bool) -> UiResult<Button> {
    let tile = Button::new_empty();
    w::style(&tile, "usb-tile")?;
    let title = if searching {
        art.label.as_str()
    } else {
        art.name
    };
    w::name(&tile, title)?;
    tile.widget().set_tooltip_text(Some(title))?;
    let icon = usb_icons::device_image(art.path, "unknown", 58, 58)?;
    if searching {
        w::style(&tile, "usb-result")?;
        let content = w::column(2);
        w::center(&content)?;
        w::add(&content, icon)?;
        let label = w::paragraph(title, "usb-caption", 23)?;
        label.set_xalign(0.5);
        label.set_justify(hextk::LabelJustification::Center)?;
        label.set_lines(2);
        // Reserve the second line even for short names so the photos line up.
        label.widget().set_size_request(-1, 36);
        w::margins(&label, [5, 0, 5, 0])?;
        w::add(&content, label)?;
        tile.set_child(Some(&OwnedWidget::new(content)))?;
    } else {
        tile.set_child(Some(&OwnedWidget::new(icon)))?;
    }
    Ok(tile)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Known,
    All,
    Drives,
    Maker(&'static str),
}

impl Scope {
    fn accepts(self, art: &Art, default: &str, exact: bool) -> bool {
        match self {
            Self::Known => art.path == default || (exact && art.family == default),
            Self::All => true,
            Self::Drives => flash(art),
            Self::Maker(name) => {
                art.maker == name
                    && (flash(art) || !catalog().iter().any(|a| a.path == default && flash(a)))
            }
        }
    }
}

fn flash(art: &Art) -> bool {
    art.category == "Flash drives"
        || catalog()
            .iter()
            .any(|a| a.path == art.family && a.category == "Flash drives")
}

struct Picker {
    scopes: Vec<Scope>,
    scope: ComboBoxText,
    controls: WidgetBox,
    exact: bool,
    selected: RefCell<UsbArtwork>,
    page: Cell<usize>,
    list: Vec<&'static Art>,
    preview: WidgetBox,
    caption: Label,
    grid: WidgetBox,
    tiles: RefCell<Vec<(Button, &'static str)>>,
    search: Entry,
    counter: Label,
    previous: Button,
    next: Button,
    reset: Button,
    default: &'static str,
}

impl Picker {
    fn draw(self: &Rc<Self>) -> UiResult {
        let scope = self.scopes[self.scope.combo_box().get_active()?.unwrap_or(0)];
        let known = scope == Scope::Known;
        w::set_shown(&self.controls.widget(), !known)?;
        let query = if known {
            String::new()
        } else {
            normalize(&self.search.get_text()?)
        };
        let searching = !query.trim().is_empty();
        let columns = if searching {
            SEARCH_COLUMNS
        } else {
            BROWSE_COLUMNS
        };
        let per_page = columns * 2;
        self.grid.widget().set_size_request(
            -1,
            if known {
                76
            } else if searching {
                222
            } else {
                162
            },
        );
        let found: Vec<_> = self
            .list
            .iter()
            .filter(|art| {
                scope.accepts(art, self.default, self.exact)
                    && query
                        .split_whitespace()
                        .all(|term| art.search.contains(term))
            })
            .copied()
            .collect();
        let pages = found.len().div_ceil(per_page);
        let page = self.page.get().min(pages.saturating_sub(1));
        self.page.set(page);
        for widget in [
            self.previous.widget(),
            self.counter.widget(),
            self.next.widget(),
        ] {
            w::set_shown(&widget, pages > 1)?;
        }
        self.previous.widget().set_sensitive(page > 0)?;
        self.next.widget().set_sensitive(page + 1 < pages)?;
        self.counter.set_text(if found.is_empty() {
            "0 / 0".to_owned()
        } else {
            format!("{} / {pages}", page + 1)
        })?;
        self.tiles.borrow_mut().clear();
        w::clear(&self.grid)?;
        if found.is_empty() {
            w::add(&self.grid, w::label(tr("No matching icons"), "ql-dim")?)?;
        }
        for group in found
            .iter()
            .skip(page * per_page)
            .take(per_page)
            .copied()
            .collect::<Vec<_>>()
            .chunks(columns)
        {
            let line = w::row(10);
            for art in group {
                let tile = icon_tile(art, searching)?;
                let path = art.path;
                let weak = Rc::downgrade(self);
                tile.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        report(p.select(UsbArtwork::Catalog(path)));
                    }
                })?;
                self.tiles.borrow_mut().push((tile.clone(), path));
                w::add(&line, tile)?;
            }
            if known && found.len() == 1 {
                let info = w::column(4);
                w::center(&info)?;
                let art = group[0];
                let title = if self.exact && !art.maker.is_empty() {
                    format!("{} · {}", art.maker, tr("Automatic"))
                } else {
                    tr("Automatic").to_owned()
                };
                w::add(&info, w::label(&title, "ql-usb-name")?)?;
                let note = if self.exact {
                    tr("No other verified variations for this device.")
                } else {
                    tr("No verified variations. Using the generic icon.")
                };
                w::add(&info, w::label(note, "ql-dim")?)?;
                w::grow(&line, info)?;
            }
            w::add(&self.grid, line)?;
        }
        OwnedWidget::new(self.grid.clone()).show_all()?;
        let current = self.selected.borrow().clone();
        self.select(current)
    }

    fn select(&self, selected: UsbArtwork) -> UiResult {
        let image = custom::render(&selected, "unknown", 64)?;
        self.reset
            .widget()
            .set_sensitive(selected != UsbArtwork::Catalog(self.default))?;
        let name = match &selected {
            UsbArtwork::Catalog(path) => self
                .list
                .iter()
                .find(|a| a.path == *path)
                .map(|a| a.name)
                .unwrap_or(""),
            UsbArtwork::Custom(_) => tr("Custom icon"),
        };
        self.caption.set_text(name)?;
        w::clear(&self.preview)?;
        w::add(&self.preview, image)?;
        OwnedWidget::new(self.preview.clone()).show_all()?;
        for (tile, visible) in self.tiles.borrow().iter() {
            w::set_class(
                tile.widget(),
                "selected",
                selected == UsbArtwork::Catalog(visible),
            )?;
        }
        self.selected.replace(selected);
        Ok(())
    }
}

fn picker_body(target: &Target) -> UiResult<(WidgetBox, Rc<Picker>, Button)> {
    let body = w::column(12);
    let summary = w::row(12);
    let preview = w::row(0);
    w::add(&summary, preview.clone())?;
    let names = w::column(3);
    w::center(&names)?;
    w::add(&names, w::label(&target.name, "ql-usb-name")?)?;
    let caption = w::label("", "ql-dim")?;
    w::add(&names, caption.clone())?;
    if !target.persistent {
        w::add(&names, w::label(tr("This session only"), "ql-field")?)?;
    }
    w::grow(&summary, names)?;
    let reset = w::button(
        Some(Glyph::Restart),
        tr("Reset to default"),
        "ql-neutral usb-reset",
    )?;
    w::add_end(&summary, reset.clone())?;
    w::add(&body, summary)?;
    let browse = w::row(10);
    let scope = w::drop_down()?;
    w::name(&scope, tr("Browse icons"))?;
    let drive = catalog()
        .iter()
        .any(|a| a.path == target.default && flash(a));
    let mut scopes = vec![Scope::Known];
    scope.append(None, tr("Known variations"))?;
    if drive {
        scopes.push(Scope::Drives);
        scope.append(None, tr("All flash drives"))?;
    }
    let makers: std::collections::BTreeSet<_> = catalog()
        .iter()
        .filter(|a| !a.maker.is_empty() && (!drive || flash(a)))
        .map(|a| a.maker)
        .collect();
    for maker in makers {
        scopes.push(Scope::Maker(maker));
        scope.append(None, maker)?;
    }
    scopes.push(Scope::All);
    scope.append(None, tr("All icons"))?;
    scope.set_active(Some(0))?;
    w::grow(&browse, scope.clone())?;
    let import = w::button(Some(Glyph::Folder), tr("Custom icon…"), "ql-neutral")?;
    w::add(&browse, import.clone())?;
    w::add(&body, browse)?;
    let controls = w::row(8);
    let search = Entry::new("")?;
    search.set_placeholder_text(Some(tr("Search icons")))?;
    w::name(&search, tr("Search icons"))?;
    let line = w::row(8);
    w::add(&line, crate::icons::glyph(Glyph::Search, 18, Ink::Dim)?)?;
    search.set_has_frame(false);
    w::grow(&line, search.clone())?;
    w::grow(&controls, w::panel(line, "ql-search")?)?;
    let previous = w::icon_button(
        Glyph::Previous,
        16,
        Ink::Normal,
        tr("Previous page"),
        "ql-round",
    )?;
    let next = w::icon_button(Glyph::Next, 16, Ink::Normal, tr("Next page"), "ql-round")?;
    let counter = Label::new("");
    counter.widget().set_size_request(56, -1);
    w::center(&counter)?;
    w::style(&counter, "ql-dim")?;
    w::add(&controls, previous.clone())?;
    w::add(&controls, counter.clone())?;
    w::add(&controls, next.clone())?;
    OwnedWidget::new(controls.clone()).show_all()?;
    controls.widget().set_no_show_all(true)?;
    w::add(&body, controls.clone())?;
    let grid = w::column(10);
    grid.widget().set_size_request(-1, 162);
    w::add(&body, grid.clone())?;
    let mut list: Vec<_> = catalog().iter().collect();
    let category = list
        .iter()
        .find(|a| a.path == target.default)
        .map(|a| a.category);
    list.sort_by_key(|a| {
        (
            UsbArtwork::Catalog(a.path) != target.current,
            a.path != target.default,
            Some(a.category) != category,
            a.path.starts_with("variants/"),
        )
    });
    let picker = Rc::new(Picker {
        tiles: RefCell::default(),
        selected: RefCell::new(target.current.clone()),
        scopes,
        scope: scope.clone(),
        controls,
        exact: target.exact,
        page: Cell::new(0),
        list,
        preview,
        caption,
        grid,
        search: search.clone(),
        counter,
        previous,
        next,
        reset,
        default: target.default,
    });
    let weak = Rc::downgrade(&picker);
    scope.connect_changed(move |_| {
        if let Some(p) = weak.upgrade() {
            p.page.set(0);
            report(p.search.set_text("").map_err(Into::into));
            report(p.draw());
        }
    });
    for (button, forward) in [(&picker.previous, false), (&picker.next, true)] {
        let weak = Rc::downgrade(&picker);
        button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.page.set(if forward {
                    p.page.get() + 1
                } else {
                    p.page.get().saturating_sub(1)
                });
                report(p.draw());
            }
        })?;
    }
    let weak = Rc::downgrade(&picker);
    search.widget().connect_notify(Some("text"), move |_| {
        if let Some(p) = weak.upgrade() {
            p.page.set(0);
            report(p.draw());
        }
    });
    let weak = Rc::downgrade(&picker);
    picker.reset.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            p.page.set(0);
            p.selected.replace(UsbArtwork::Catalog(p.default));
            report(p.scope.set_active(Some(0)).map_err(Into::into));
            report(p.search.set_text("").map_err(Into::into));
            report(p.draw());
        }
    })?;
    picker.draw()?;
    Ok((body, picker, import))
}

fn open(app: &App, target: Rc<Target>) -> UiResult {
    let (body, picker, import) = picker_body(&target)?;
    let weak = Rc::downgrade(&picker);
    let owner = app.clone();
    import.connect_clicked(move |_| {
        let weak = weak.clone();
        let ui = owner.clone();
        owner.choose_path("Choose a custom icon", Pick::Icon, move |file| {
            if let Some(p) = weak.upgrade() {
                match custom::import(&file) {
                    Ok(art) => report(p.select(art)),
                    Err(_) => ui.notice(
                        tr("Could not open icon"),
                        tr("Choose a PNG, JPEG or WebP image up to 16 MB and 4096 × 4096 pixels."),
                    ),
                }
            }
        });
    })?;
    app.accept_on_enter(&picker.search);
    let owner = app.clone();
    let apply = Choice::primary("Apply", move || {
        target.commit(&owner, &picker.selected.borrow())
    });
    app.show_modal(Modal::new("Change device icon", body, vec![Choice::cancel(), apply]).wide())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_only_appear_on_search_results() -> UiResult {
        let drive = catalog()
            .iter()
            .find(|art| art.label == "SanDisk 3.2Gen1")
            .unwrap();
        let target = Target {
            name: drive.label.clone(),
            key: "test".into(),
            persistent: false,
            exact: true,
            current: UsbArtwork::Catalog(drive.path),
            default: drive.path,
        };
        let (_body, picker, _import) = picker_body(&target)?;
        let check_grid = |count, captions| -> UiResult {
            let tiles = picker.tiles.borrow();
            assert_eq!(tiles.len(), count);
            for (button, _) in tiles.iter() {
                let children = button.get_child().unwrap().children()?;
                assert_eq!(children.len(), if captions { 2 } else { 0 });
            }
            Ok(())
        };
        check_grid(1, false)?;
        picker
            .scope
            .set_active(picker.scopes.iter().position(|s| *s == Scope::All))?;
        check_grid(BROWSE_COLUMNS * 2, false)?;
        picker.search.set_text("SanDisk")?;
        check_grid(SEARCH_COLUMNS * 2, true)?;
        picker.next.clicked()?;
        assert_eq!(picker.page.get(), 1);
        picker.search.set_text("3.2gen1")?;
        assert_eq!(picker.page.get(), 0);
        check_grid(1, true)?;
        let result = picker.tiles.borrow()[0].0.get_child().unwrap();
        let parts = result.children()?;
        assert_eq!(
            parts[1].downcast_ref::<Label>().unwrap().text(),
            drive.label
        );
        picker.search.set_text("   ")?;
        check_grid(BROWSE_COLUMNS * 2, false)?;
        picker.search.set_text("Bamboo CTL-460")?;
        check_grid(1, true)?;
        picker.search.set_text("")?;
        check_grid(BROWSE_COLUMNS * 2, false)?;
        Ok(())
    }

    #[test]
    fn every_displayed_name_is_searchable() {
        for art in catalog() {
            assert!(normalize(&art.label)
                .split_whitespace()
                .all(|term| art.search.contains(term)));
        }
    }

    #[test]
    fn known_variations_are_linked_to_the_automatic_icon() {
        let resolve = |id: &str| {
            catalog()
                .iter()
                .find(|a| a.path.split('/').nth(1).unwrap().starts_with(id))
                .unwrap()
        };
        let black = resolve("165");
        let slider = resolve("002");
        assert!(Scope::Known.accepts(black, black.path, true));
        assert!(!Scope::Known.accepts(slider, black.path, true));
        assert!(Scope::Maker("SanDisk").accepts(slider, black.path, true));
        assert!(!Scope::Maker("SanDisk").accepts(resolve("012"), black.path, true));
        assert!(Scope::Known.accepts(resolve("125"), slider.path, true));
        assert!(!Scope::Known.accepts(resolve("125"), slider.path, false));
        let generic = resolve("136");
        assert_eq!(
            catalog()
                .iter()
                .filter(|a| Scope::Known.accepts(a, generic.path, false))
                .count(),
            1
        );
    }

    #[test]
    fn custom_image_is_copied_and_removed_on_reset() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("picked.png");
        let config = dir.path().join("usb-icons.json");
        fs::write(&source, b"invalid").unwrap();
        assert!(custom::import(&source).is_err());
        image::RgbaImage::from_pixel(100, 50, image::Rgba([15, 40, 80, 255]))
            .save(&source)
            .unwrap();
        let art = custom::import(&source).unwrap();
        let UsbArtwork::Custom(png) = &art else {
            panic!()
        };
        let normalized = image::load_from_memory(png).unwrap().into_rgba8();
        assert_eq!(normalized.dimensions(), (256, 256));
        assert_eq!(normalized.get_pixel(128, 0).0[3], 0);
        assert_eq!(normalized.get_pixel(128, 128).0[3], 255);
        custom::persist(&config, "a", Some(&art)).unwrap();
        fs::remove_file(source).unwrap();
        let id = read_file(&config).unwrap()["a"].clone();
        assert_eq!(custom::load(&config, &id), Some(art));
        assert!(custom::load(&config, "custom:../../other").is_none());
        custom::persist(&config, "a", None).unwrap();
        assert!(custom::load(&config, &id).is_none());
    }

    #[test]
    fn overrides_follow_serial_but_never_match_another_unit() {
        let mut drive = UsbDevice {
            vendor: 0x0781,
            product: 0x5567,
            bus: 1,
            address: 3,
            serial: Some("A123".into()),
            ..Default::default()
        };
        let key = identity(&drive, true);
        assert!(key.1);
        drive.address = 5;
        assert_eq!(identity(&drive, true), key);
        drive.serial = Some("B123".into());
        assert_ne!(identity(&drive, true), key);
        assert!(!identity(&drive, false).1);
        drive.serial = None;
        let temporary = identity(&drive, true);
        assert!(!temporary.1);
        drive.address = 6;
        assert_ne!(identity(&drive, true), temporary);
    }

    #[test]
    fn reset_removes_only_the_chosen_override() {
        let path = std::env::temp_dir().join(format!("ql-usb-icons-{}.json", uuid::Uuid::new_v4()));
        save_file(&path, "drive", Some(catalog()[0].path)).unwrap();
        save_file(&path, "tablet", Some(catalog()[1].path)).unwrap();
        assert_eq!(read_file(&path).unwrap()["drive"], catalog()[0].path);
        save_file(&path, "drive", None).unwrap();
        let remaining = read_file(&path).unwrap();
        assert!(!remaining.contains_key("drive"));
        assert_eq!(remaining["tablet"], catalog()[1].path);
        fs::write(&path, b"{").unwrap();
        assert!(save_file(&path, "tablet", None).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{");
        fs::remove_file(path).unwrap();
    }
}
