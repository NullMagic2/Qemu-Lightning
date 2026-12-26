//! Module: lightning.manager.pages.tabs
//! Purpose: Switch pages with a pill that slides under the five tab buttons.
//! Created: 2026-12-25
//! Architecture: The tabs are native buttons in a row; the row paints the pill before them. The
//! slide is a frame-clock animation that ends itself.
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    keys::value,
    state::Tab,
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    gdk_event::{GdkEventMask, GdkEventPayload, GdkScrollDirection},
    widget::{WidgetDrawContext, WidgetEventKind, WidgetState},
    widget_layout::WidgetLayoutAxis,
    widget_object::OwnedWidget,
    Button, GdkRectangle,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const SLIDE: Duration = Duration::from_millis(280);
const FRAME_MS: u64 = 16;
/// Smooth scrolling needed for one tab, and the pause that starts a new gesture.
const SCROLL_STEP: f64 = 1.0;
const SCROLL_PAUSE: Duration = Duration::from_millis(160);

pub struct Tabs {
    frame: Panel,
    slider: Rc<Slider>,
    buttons: Vec<Button>,
    key: RefCell<Option<bool>>,
    app: App,
}

/// The moving pill, painted under the buttons in their own window.
/// Position counts tabs from the left and may be fractional.
struct Slider {
    pill: Panel,
    line: WidgetState,
    buttons: Vec<Button>,
    position: Cell<f64>,
    from: Cell<f64>,
    target: Cell<f64>,
    started: Cell<Instant>,
    moving: Cell<bool>,
}

impl Slider {
    /// The pill's place between the two buttons nearest to its position.
    fn area(&self) -> GdkRectangle {
        let position = self.position.get();
        let first = (position.floor() as usize).min(self.buttons.len() - 1);
        let second = (first + 1).min(self.buttons.len() - 1);
        let part = position - first as f64;
        let near = self.buttons[first].widget().allocation();
        let far = self.buttons[second].widget().allocation();
        let between =
            |one: i32, two: i32| (f64::from(one) + f64::from(two - one) * part).round() as i32;
        GdkRectangle {
            x: between(near.x, far.x),
            width: between(near.width, far.width),
            ..near
        }
    }

    fn paint(&self, context: &WidgetDrawContext) -> UiResult {
        widgets::paint_panel(&self.pill, self.area(), context)
    }

    /// Advance the slide with the design's ease-out curve. Returns false at the end.
    fn step(&self) -> bool {
        let elapsed = self.started.get().elapsed().as_secs_f64() / SLIDE.as_secs_f64();
        let eased = 1.0 - (1.0 - elapsed.min(1.0)).powi(3);
        let from = self.from.get();
        self.position.set(from + (self.target.get() - from) * eased);
        report(self.line.queue_draw().map_err(Into::into));
        let running = elapsed < 1.0;
        self.moving.set(running);
        running
    }

    fn slide(self: &Rc<Self>, app: &App, target: f64) -> UiResult {
        if self.target.replace(target) == target {
            return Ok(());
        }
        self.from.set(self.position.get());
        self.started.set(Instant::now());

        if !self.moving.replace(true) {
            let slider = self.clone();
            app.main_loop()
                .timeout_add(FRAME_MS, move || slider.step())?;
        }
        Ok(())
    }
}

impl Tabs {
    pub fn build(app: &App) -> UiResult<Self> {
        let pill = widgets::painted_panel(app.sky().source(), "ql-slider")?;
        let line = widgets::row(0);
        let mut buttons = Vec::new();

        for tab in Tab::ALL {
            let button = Button::new_empty();
            widgets::style(&button, "ql-tab")?;
            widgets::name(&button, tr(tab.title()))?;
            let handle = app.clone();
            button.connect_clicked(move |_| handle.update(|state| state.tab = tab))?;
            widgets::grow(&line, button.clone())?;
            buttons.push(button);
        }
        let start = app.read(|state| state.tab.index() as f64);
        let slider = Rc::new(Slider {
            pill,
            line: line.widget(),
            buttons: buttons.clone(),
            position: Cell::new(start),
            from: Cell::new(start),
            target: Cell::new(start),
            started: Cell::new(Instant::now()),
            moving: Cell::new(false),
        });
        let weak = Rc::downgrade(&slider);
        line.widget().connect_draw(move |draw| {
            if let Some(slider) = weak.upgrade() {
                report(slider.paint(&draw.context));
            }
            // The buttons are drawn next, above the pill.
            false
        })?;
        let frame = widgets::panel(line, "ql-tabs")?;
        widgets::center(&frame)?;
        connect_keys(app, &frame)?;
        connect_wheel(app, &frame)?;
        Ok(Self {
            frame,
            slider,
            buttons,
            key: RefCell::new(None),
            app: app.clone(),
        })
    }

    pub fn widget(&self) -> Panel {
        self.frame.clone()
    }

    /// Update captions when text gives way to icons, then slide to the open tab.
    pub fn render(&self, tab: Tab, text: bool) -> UiResult {
        if self.key.replace(Some(text)) != Some(text) {
            for (button, tab) in self.buttons.iter().zip(Tab::ALL) {
                button.set_child(Some(&caption(tab, text)?))?;
            }
        }
        for (button, each) in self.buttons.iter().zip(Tab::ALL) {
            widgets::set_class(button.widget(), "selected", each == tab)?;
        }
        self.slider.slide(&self.app, tab.index() as f64)
    }
}

fn caption(tab: Tab, text: bool) -> UiResult<OwnedWidget> {
    let content = if text {
        // A caption that may shrink lets the window become narrow enough for icons.
        let label = widgets::label(tr(tab.title()), "")?;
        label.set_xalign(0.5);
        label
            .widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)?;
        OwnedWidget::new(label)
    } else {
        let glyph = match tab {
            Tab::Display => Glyph::Display,
            Tab::Usb => Glyph::Usb,
            Tab::Applications => Glyph::Apps,
            Tab::Snapshots => Glyph::Snapshots,
            Tab::Settings => Glyph::Settings,
        };
        OwnedWidget::new(icons::glyph(glyph, icons::SIZE, Ink::Normal)?)
    };
    content.show_all()?;
    Ok(content)
}

fn connect_keys(app: &App, frame: &Panel) -> UiResult {
    let app = app.clone();
    frame
        .widget()
        .connect_specific_event(WidgetEventKind::KeyPress, move |event| {
            let current = app.read(|state| state.tab);
            let next = match event.event.get_keyval() {
                Some(value::RIGHT) => current.moved(1),
                Some(value::LEFT) => current.moved(-1),
                Some(value::HOME) => Tab::Display,
                Some(value::END) => Tab::Settings,
                _ => return false,
            };
            app.update(|state| state.tab = next);
            true
        })?;
    Ok(())
}

/// One wheel notch, or an equal amount of smooth scrolling, moves one tab.
fn connect_wheel(app: &App, frame: &Panel) -> UiResult {
    let app = app.clone();
    let total = Cell::new(0.0);
    let last = Cell::new(Instant::now());
    let widget = frame.widget();
    widgets::listen(
        &widget,
        &[GdkEventMask::SCROLL, GdkEventMask::SMOOTH_SCROLL],
    )?;
    widget.connect_specific_event(WidgetEventKind::Scroll, move |event| {
        let GdkEventPayload::Scroll {
            direction, delta, ..
        } = event.event.payload()
        else {
            return false;
        };
        let amount = match direction {
            GdkScrollDirection::Up | GdkScrollDirection::Left => -SCROLL_STEP,
            GdkScrollDirection::Down | GdkScrollDirection::Right => SCROLL_STEP,
            GdkScrollDirection::Smooth if delta.x.abs() > delta.y.abs() => delta.x,
            GdkScrollDirection::Smooth => delta.y,
        };

        if last.replace(Instant::now()).elapsed() > SCROLL_PAUSE || total.get() * amount < 0.0 {
            total.set(0.0);
        }
        total.set(total.get() + amount);

        if total.get().abs() >= SCROLL_STEP {
            let places = total.get().signum() as isize;
            total.set(0.0);
            app.update(|state| state.tab = state.tab.moved(places));
        }
        true
    })?;
    Ok(())
}
