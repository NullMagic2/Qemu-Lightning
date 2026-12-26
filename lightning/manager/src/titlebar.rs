//! Module: lightning.manager.titlebar
//! Purpose: Draw the brand, language menu and window buttons.
//! Created: 2026-12-25
//! Architecture: Set as the window's own title bar, so HexTk moves, maximizes and shows the
//! window menu for presses that no button here takes.
use crate::{
    app::App,
    i18n::{self, tr, Language},
    icons::{self, Glyph, Ink},
    menu::{self, Item, Mark},
    widgets::{self, report, Panel, UiResult},
};
use hextk::{box_layout::BoxOrientation, widget_object::OwnedWidget, Button, Label, Separator};

const HEIGHT: i32 = 58;
const LOGO: u32 = 42;
const FLAG: [u32; 2] = [29, 20];
const CARET: u32 = 17;
const BUTTON_ICON: u32 = 21;
const BRAND_GAP: i16 = 14;
const GROUP_GAP: i16 = 20;
const BUTTON_GAP: i16 = 19;
const LANGUAGE_GAP: i16 = 9;

pub fn build(app: &App, progress: &Label) -> UiResult<Panel> {
    let bar = widgets::row(GROUP_GAP);
    let brand = widgets::row(BRAND_GAP);
    let logo = icons::picture(icons::APPLICATION_ICON, LOGO, LOGO)?;
    widgets::center(&logo)?;
    widgets::add(&brand, logo)?;
    let name = Label::new("Qemu Lightning");
    widgets::style(&name, "ql-brand")?;
    widgets::add(&brand, name)?;
    widgets::add(&bar, brand)?;
    widgets::grow(&bar, progress.clone())?;

    let buttons = widgets::row(BUTTON_GAP);
    widgets::center(&buttons)?;

    for (glyph, text, classes) in [
        (Glyph::Minimize, "Minimize", "ql-round"),
        (Glyph::Maximize, "Maximize", "ql-round"),
        (Glyph::Close, "Close", "ql-round ql-close"),
    ] {
        let button = widgets::icon_button(glyph, BUTTON_ICON, Ink::Normal, tr(text), classes)?;
        button.set_focus_on_click(false)?;
        if glyph == Glyph::Maximize {
            follow_window(app, &button)?;
        }
        let app = app.clone();
        button.connect_clicked(move |_| window_action(&app, glyph))?;
        widgets::add(&buttons, button)?;
    }
    widgets::add_end(&bar, buttons)?;
    let divider = Separator::new(BoxOrientation::Vertical);
    widgets::style(&divider, "ql-divider")?;
    widgets::center(&divider)?;
    widgets::add_end(&bar, divider)?;
    widgets::add_end(&bar, language(app)?)?;
    let head = widgets::panel(bar, "ql-head")?;
    head.widget().set_size_request(-1, HEIGHT);
    Ok(head)
}

/// The middle button shows what it will do next.
fn follow_window(app: &App, button: &Button) -> UiResult {
    let window = app.window().clone();
    let target = button.clone();
    let update = move || {
        let glyph = if window.is_maximized() {
            Glyph::Unmaximize
        } else {
            Glyph::Maximize
        };
        report(widgets::set_icon(&target, glyph, BUTTON_ICON, Ink::Normal));
    };
    update();
    app.window()
        .widget()
        .connect_notify(Some("is-maximized"), move |_| update());
    Ok(())
}

fn window_action(app: &App, glyph: Glyph) {
    if glyph == Glyph::Close {
        app.request_close();
        return;
    }
    let maximized = app.window().is_maximized();
    let Some(window) = app.window().native_adapter() else {
        return;
    };
    app.context().spawn_local(async move {
        let act = async {
            match (glyph, maximized) {
                (Glyph::Minimize, _) => window.iconify().await?,
                (_, true) => window.unmaximize().await?,
                (_, false) => window.maximize().await?,
            }
            UiResult::Ok(())
        };
        report(act.await);
    });
}

fn language(app: &App) -> UiResult<Button> {
    let content = widgets::row(LANGUAGE_GAP);
    let current = i18n::current();
    let flag = icons::picture(current.flag(), FLAG[0], FLAG[1])?;
    let caret = icons::glyph(Glyph::Down, CARET, Ink::Normal)?;
    let code = Label::new(current.code().to_uppercase());
    widgets::center(&flag)?;
    widgets::center(&caret)?;
    widgets::add(&content, flag)?;
    widgets::add(&content, code)?;
    widgets::add(&content, caret)?;
    let button = Button::new_empty();
    button.set_child(Some(&OwnedWidget::new(content)))?;
    widgets::style(&button, "ql-lang")?;
    widgets::center(&button)?;
    widgets::name(&button, tr("Language"))?;
    button.widget().set_tooltip_text(Some(tr("Language")))?;
    let app = app.clone();
    let anchor = button.widget().clone();
    button.connect_clicked(move |_| {
        let items = Language::ALL
            .into_iter()
            .map(|language| {
                let app = app.clone();
                Item::new(Mark::Flag(language.flag()), language.name(), move || {
                    if let Err(error) = i18n::choose(language) {
                        app.error(&error.to_string());
                    }
                    report(app.rebuild());
                })
                .checked(language == i18n::current())
            })
            .collect();
        report(menu::open(&anchor, app.context(), items));
    })?;
    Ok(button)
}
