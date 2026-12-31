//! Module: lightning.manager.widgets
//! Purpose: Build the small set of styled HexTk controls that every page shares.
//! Created: 2026-12-25
//! Architecture: Thin constructors over plain HexTk widgets. Styling is by CSS class only, and a
//! ButtonBox is the styled panel because plain boxes and frames ignore most of it.
use crate::icons::{self, Glyph};
use hextk::{
    box_layout::BoxOrientation,
    combo_box::ComboBoxText,
    gdk_desktop::GdkScreen,
    gdk_event::GdkEventMask,
    scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy},
    style_context::StyleEnvironment,
    text_layout::TextEllipsizeMode,
    theme,
    widget::{WidgetDrawContext, WidgetState},
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins},
    widget_object::{OwnedWidget, WidgetObject},
    Button, ButtonBox, ButtonBoxStyle, GdkRectangle, Label, Menu, MenuProperty, MenuPropertyValue,
    Window,
};

/// Toolkit errors differ between HexTk versions, so callers only ever see this one.
pub type UiResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The only styled container: background, border, radius and padding come from its class.
pub type Panel = ButtonBox;

const ICON_GAP: u32 = 8;
/// Distance from a drop-down field's edge to its text.
const LIST_INSET: i32 = 27;

/// A drawing or layout failure must not close the manager, so it is only logged.
pub fn report(result: UiResult) {
    if let Err(error) = result {
        eprintln!("Qemu interface: {error}");
    }
}

pub fn column(spacing: i16) -> WidgetBox {
    WidgetBox::new(BoxOrientation::Vertical, spacing)
}

pub fn row(spacing: i16) -> WidgetBox {
    WidgetBox::new(BoxOrientation::Horizontal, spacing)
}

/// Append a widget at its natural size.
pub fn add(parent: &WidgetBox, child: impl WidgetObject) -> UiResult {
    parent.pack_start(OwnedWidget::new(child), false, false, 0)?;
    Ok(())
}

/// Append a widget that takes the remaining space.
pub fn grow(parent: &WidgetBox, child: impl WidgetObject) -> UiResult {
    parent.pack_start(OwnedWidget::new(child), true, true, 0)?;
    Ok(())
}

pub fn add_end(parent: &WidgetBox, child: impl WidgetObject) -> UiResult {
    parent.pack_end(OwnedWidget::new(child), false, false, 0)?;
    Ok(())
}

/// Add every space-separated class to a widget.
pub fn style(widget: &impl WidgetObject, classes: &str) -> UiResult {
    let context = widget.widget_state().get_style_context()?;

    for class in classes.split_whitespace() {
        context.add_class(class)?;
    }
    Ok(())
}

pub fn set_class(widget: &WidgetState, class: &str, enabled: bool) -> UiResult {
    let context = widget.get_style_context()?;

    if context.has_class(class) != enabled {
        if enabled {
            context.add_class(class)?;
        } else {
            context.remove_class(class);
        }
    }
    Ok(())
}

pub fn set_shown(widget: &WidgetState, shown: bool) -> UiResult {
    match (widget.is_visible(), shown) {
        (false, true) => widget.show()?,
        (true, false) => widget.hide()?,
        _ => {}
    }
    Ok(())
}

pub fn center(widget: &impl WidgetObject) -> UiResult {
    align(widget, WidgetLayoutAxis::Vertical, WidgetAlignment::Center)
}

pub fn align(
    widget: &impl WidgetObject,
    axis: WidgetLayoutAxis,
    alignment: WidgetAlignment,
) -> UiResult {
    widget.widget_state().set_alignment(axis, alignment);
    Ok(())
}

pub fn margins(widget: &impl WidgetObject, [left, top, right, bottom]: [i16; 4]) -> UiResult {
    widget.widget_state().set_margins(WidgetMargins {
        left,
        right,
        top,
        bottom,
    });
    Ok(())
}

pub fn name(widget: &impl WidgetObject, text: &str) -> UiResult {
    widget.widget_state().get_accessible()?.set_name(Some(text));
    Ok(())
}

/// Input kinds that HexTk accepts by their standard GDK bits only.
pub mod interest {
    use hextk::gdk_event::GdkEventMask;

    pub const KEY_PRESS: GdkEventMask = bit(10);
    pub const KEY_RELEASE: GdkEventMask = bit(11);
    pub const ENTER_NOTIFY: GdkEventMask = bit(12);
    pub const LEAVE_NOTIFY: GdkEventMask = bit(13);
    pub const FOCUS_CHANGE: GdkEventMask = bit(14);

    const fn bit(place: u32) -> GdkEventMask {
        match GdkEventMask::from_bits(1 << place) {
            Some(mask) => mask,
            None => panic!("HexTk does not know this input kind"),
        }
    }
}

/// Choose the input a widget receives. Only possible before the widget has a native window.
pub fn listen(widget: &WidgetState, events: &[GdkEventMask]) -> UiResult {
    let all = events
        .iter()
        .fold(GdkEventMask::default(), |all, event| all.union(*event));
    widget.set_events(all)?;
    Ok(())
}

pub fn search(placeholder: &str) -> UiResult<hextk::SearchEntry> {
    let start = std::time::Instant::now();
    let search = hextk::SearchEntry::new(move || start.elapsed().as_nanos() as u64)?;
    search.entry().set_placeholder_text(Some(placeholder))?;
    name(&search, placeholder)?;
    style(&search, "ql-search")?;
    Ok(search)
}

/// A leading-aligned label on one line, cut with an ellipsis when it does not fit.
pub fn label(text: &str, classes: &str) -> UiResult<Label> {
    let label = Label::new(text);
    label.set_xalign(0.0);
    label.set_ellipsize(TextEllipsizeMode::End)?;
    style(&label, classes)?;
    Ok(label)
}

/// A leading-aligned label that wraps.
pub fn paragraph(text: &str, classes: &str, characters: i32) -> UiResult<Label> {
    let label = Label::new(text);
    label.set_xalign(0.0);
    label.set_line_wrap(true)?;
    label.set_max_width_chars(characters);
    style(&label, classes)?;
    Ok(label)
}

/// A button holding an optional icon and text, both optional but not both absent.
pub fn button(glyph: Option<Glyph>, text: &str, classes: &str) -> UiResult<Button> {
    let button = Button::new_empty();
    let content = row(ICON_GAP as i16);
    let ink = if classes.contains("ql-berry") {
        icons::Ink::Accent
    } else {
        icons::Ink::Normal
    };

    if let Some(glyph) = glyph {
        let image = icons::glyph(glyph, icons::SIZE, ink)?;
        center(&image)?;
        add(&content, image)?;
    }
    if !text.is_empty() {
        let caption = Label::new(text);
        style(&caption, "ql-caption")?;
        center(&caption)?;
        add(&content, caption)?;
        name(&button, text)?;
    }
    align(
        &content,
        WidgetLayoutAxis::Horizontal,
        WidgetAlignment::Center,
    )?;
    button.set_child(Some(&OwnedWidget::new(content)))?;
    style(&button, classes)?;
    center(&button)?;
    Ok(button)
}

/// A square button with only an icon; its text becomes the tooltip and accessible name.
pub fn icon_button(
    glyph: Glyph,
    size: u32,
    ink: icons::Ink,
    text: &str,
    classes: &str,
) -> UiResult<Button> {
    let button = Button::new_empty();
    button.set_child(Some(&OwnedWidget::new(icons::glyph(glyph, size, ink)?)))?;
    style(&button, classes)?;
    center(&button)?;
    name(&button, text)?;
    button.widget().set_tooltip_text(Some(text))?;
    Ok(button)
}

/// Change the picture of an icon button.
pub fn set_icon(button: &Button, glyph: Glyph, size: u32, ink: icons::Ink) -> UiResult {
    let icon = OwnedWidget::new(icons::glyph(glyph, size, ink)?);
    icon.show_all()?;
    button.set_child(Some(&icon))?;
    Ok(())
}

/// A panel without content yet. Expand gives its one child all the space.
pub fn empty_panel() -> UiResult<Panel> {
    let panel = Panel::vertical();
    panel.set_layout(ButtonBoxStyle::Expand)?;
    Ok(panel)
}

pub fn panel(child: impl WidgetObject, classes: &str) -> UiResult<Panel> {
    let panel = empty_panel()?;
    panel.add(OwnedWidget::new(child))?;
    style(&panel, classes)?;
    Ok(panel)
}

/// A vertical scroller whose bar keeps its own space beside the content.
pub fn scrolled(child: impl WidgetObject) -> UiResult<ScrolledWindow> {
    let scroll = ScrolledWindow::new()?;
    scroll.set_policies(ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::Never,
        vertical: ScrolledWindowPolicy::Automatic,
    })?;
    scroll.set_child(Some(OwnedWidget::new(child)))?;
    Ok(scroll)
}

/// One settings line: icon and text on the left, a control on the right, a rule below.
pub fn setting(
    glyph: Option<Glyph>,
    title: &str,
    detail: &str,
    control: Option<OwnedWidget>,
) -> UiResult<Panel> {
    const GAP: i16 = 10;
    const TEXT_GAP: i16 = 2;
    let line = row(GAP);

    if let Some(glyph) = glyph {
        let image = icons::glyph(glyph, icons::SIZE, icons::Ink::Normal)?;
        center(&image)?;
        add(&line, image)?;
    }
    let text = column(TEXT_GAP);
    center(&text)?;
    add(&text, label(title, "ql-strong")?)?;

    if !detail.is_empty() {
        const DETAIL_CHARACTERS: i32 = 64;
        add(&text, paragraph(detail, "ql-dim", DETAIL_CHARACTERS)?)?;
    }
    grow(&line, text)?;

    if let Some(control) = control {
        control
            .widget_state()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        control
            .widget_state()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        // A combo box asks for spare width, which belongs to the text.
        control
            .widget_state()
            .set_expand(WidgetLayoutAxis::Horizontal, false)?;
        line.pack_end(control, false, false, 0)?;
    }
    panel(line, "ql-row")
}

/// A settings row with a custom leading widget (such as a 56 px USB artwork column).
pub fn setting_with_leading(
    leading: Option<OwnedWidget>,
    title: &str,
    detail: &str,
    control: Option<OwnedWidget>,
    row_class: &str,
    title_class: &str,
) -> UiResult<Panel> {
    const GAP: i16 = 10;
    const TEXT_GAP: i16 = 2;
    let line = row(GAP);

    if let Some(leading) = leading {
        leading
            .widget_state()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        line.pack_start(leading, false, false, 0)?;
    }
    let text = column(TEXT_GAP);
    center(&text)?;
    add(&text, label(title, title_class)?)?;

    if !detail.is_empty() {
        const DETAIL_CHARACTERS: i32 = 64;
        add(&text, paragraph(detail, "ql-dim", DETAIL_CHARACTERS)?)?;
    }
    grow(&line, text)?;

    if let Some(control) = control {
        control
            .widget_state()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        control
            .widget_state()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        control
            .widget_state()
            .set_expand(WidgetLayoutAxis::Horizontal, false)?;
        line.pack_end(control, false, false, 0)?;
    }
    panel(line, row_class)
}

/// A list is a window with styles of its own, and gets its screen only when it opens.
fn share_theme(menu: &Menu) {
    let Some(window) = menu.toplevel() else {
        return;
    };
    if let Some(screen) = window.get_screen() {
        let styles = window.environment().style_environment();
        theme::default_style_engine().bind_screen(&styles, &screen.identity());
    }
}

/// A drop-down list with left-aligned entries that opens exactly over its field.
pub fn drop_down() -> UiResult<ComboBoxText> {
    let combo = ComboBoxText::new()?;
    let list = combo.combo_box();
    list.text_renderer().renderer().set_alignment(0.0, 0.5)?;
    // HexTk places the list at the field's text, which lies inside the field.
    let menu = list.popup_menu()?;
    menu.set_property(
        MenuProperty::RectAnchorDx,
        MenuPropertyValue::Integer(-LIST_INSET),
    )?;
    let list = menu.downgrade();
    menu.widget().connect_mapping_changed(move |_| {
        if let Some(menu) = list.upgrade() {
            share_theme(&menu);
        }
    })?;
    Ok(combo)
}

/// Remove and return nothing from a box, so a page can be filled again.
pub fn clear(parent: &WidgetBox) -> UiResult {
    let children = OwnedWidget::new(parent.clone()).children()?;

    for child in children {
        child.remove_from_parent()?;
        child.widget_state().destroy();
    }
    Ok(())
}

/// Where a panel outside the window finds the window's styles.
#[derive(Clone)]
pub struct StyleSource {
    pub window: Window,
    pub screen: GdkScreen,
    pub styles: StyleEnvironment,
}

/// A panel that is painted without being placed in the window. Its style rule must not name an
/// ancestor, because the panel has none.
pub fn painted_panel(source: &StyleSource, class: &str) -> UiResult<Panel> {
    let panel = empty_panel()?;
    let look = panel.widget().get_style_context()?;
    look.set_screen(Some(&source.screen), Some(&source.styles));
    style(&panel, class)?;
    panel.widget().show()?;
    Ok(panel)
}

/// Paint such a panel at one place of the widget that is being drawn.
pub fn paint_panel(panel: &Panel, area: GdkRectangle, context: &WidgetDrawContext) -> UiResult {
    let widget = panel.widget();

    if widget.allocation() != area {
        widget.size_allocate(area)?;
    }
    widget.draw(context)?;
    Ok(())
}
