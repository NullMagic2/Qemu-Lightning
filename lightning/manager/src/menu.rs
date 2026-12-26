//! Module: lightning.manager.menu
//! Purpose: Show the design's rounded pop-up menus below a button.
//! Created: 2026-12-25
//! Architecture: One popover per opening; it destroys itself after closing. An item closes the
//! menu before it runs, so an action may rebuild the page under it.
use crate::{
    icons::{self, Glyph, Ink},
    widgets::{self, report, UiResult},
};
use hextk::{
    box_layout::BoxOrientation,
    context::MainContext,
    popover::{Popover, PopoverPosition},
    widget::WidgetState,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
    Button, Label, Separator,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const WIDTH: i32 = 176;
const FLAG: [u32; 2] = [21, 14];
const GAP: i16 = 10;

/// Nothing else owns an open menu, so its own signal holds it and lets it go.
fn keep_until_closed(popover: &Popover, context: &MainContext) {
    let held = Rc::new(RefCell::new(Some(popover.clone())));
    let context = context.clone();
    popover.connect_closed(move |_| {
        let held = held.clone();
        // The closing signal is still running on this menu.
        context.post(move || {
            if let Some(popover) = held.borrow_mut().take() {
                popover.widget().destroy();
            }
        });
    });
}

/// HexTk paints a menu into its own rounded window and once more, square, into the window below.
/// Only the first belongs on the screen. The menu is also rounded only by a layout that finds its
/// native window, so a second layout follows the first picture.
fn round_when_shown(popover: &Popover, context: &MainContext) -> UiResult {
    let context = context.clone();
    let shown = Cell::new(false);
    popover.widget().connect_draw(move |draw| {
        let own = draw
            .widget
            .get_window()
            .map(|window| window.native_window());
        let target = draw.context.target_window().ok().flatten();

        if target.map(|window| window.native_window()) != own {
            return true;
        }
        if !shown.replace(true) {
            let menu = draw.widget.clone();
            context.post(move || report(menu.queue_resize().map_err(Into::into)));
        }
        false
    })?;
    Ok(())
}

/// The picture before an item's text.
pub enum Mark {
    Icon(Glyph),
    Flag(&'static str),
}

pub struct Item {
    mark: Mark,
    text: String,
    checked: bool,
    divided: bool,
    run: Rc<dyn Fn()>,
}

impl Item {
    pub fn new(mark: Mark, text: &str, run: impl Fn() + 'static) -> Self {
        Self {
            mark,
            text: text.to_owned(),
            checked: false,
            divided: false,
            run: Rc::new(run),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Draw a line above this item.
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }
}

fn entry(item: &Item) -> UiResult<Button> {
    let line = widgets::row(GAP);
    let mark = match item.mark {
        Mark::Icon(glyph) => icons::glyph(glyph, icons::SIZE, Ink::Normal)?,
        Mark::Flag(source) => icons::picture(source, FLAG[0], FLAG[1])?,
    };
    widgets::center(&mark)?;
    widgets::add(&line, mark)?;
    let text = Label::new(item.text.as_str());
    text.set_xalign(0.0);
    widgets::grow(&line, text)?;

    if item.checked {
        widgets::add_end(&line, icons::glyph(Glyph::Check, icons::SIZE, Ink::Normal)?)?;
    }
    let button = Button::new_empty();
    button.set_child(Some(&OwnedWidget::new(line)))?;
    button.set_alignment(0.0, 0.5);
    widgets::align(&button, WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill)?;
    Ok(button)
}

pub fn open(anchor: &WidgetState, context: &MainContext, items: Vec<Item>) -> UiResult {
    let list = widgets::column(0);
    list.widget().set_size_request(WIDTH, -1);
    let popover = Popover::new(Some(anchor))?;

    for item in items {
        if item.divided {
            widgets::add(&list, Separator::new(BoxOrientation::Horizontal))?;
        }
        let button = entry(&item)?;
        let weak = popover.downgrade();
        let context = context.clone();
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                let _ = popover.popdown();
            }
            let run = item.run.clone();
            context.post(move || run());
        })?;
        widgets::add(&list, button)?;
    }
    widgets::style(&popover, "ql")?;
    popover.set_position(PopoverPosition::Bottom)?;
    popover.set_transitions_enabled(false)?;
    let content = OwnedWidget::new(list);
    content.show_all()?;
    popover.set_child(Some(&content))?;
    keep_until_closed(&popover, context);
    round_when_shown(&popover, context)?;
    popover.popup()?;
    Ok(())
}
