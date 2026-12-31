//! HexTk owns tab navigation, focus, scrolling and the sliding indicator.
use crate::{
    app::App,
    i18n::tr,
    state::Tab,
    widgets::{self, UiResult},
};
use hextk::{MenuEnvironment, MenuItem, SlidingController};
use std::cell::Cell;

pub struct Tabs {
    strip: SlidingController,
    items: Vec<MenuItem>,
    text: Cell<bool>,
}

impl Tabs {
    pub fn build(app: &App) -> UiResult<Self> {
        let env = MenuEnvironment::default();
        env.set_window_environment(&app.window().environment());
        let current = app.read(|state| state.tab);
        let app = app.clone();
        Self::new(&env, current, move |tab| {
            if app.read(|state| state.tab) != tab {
                app.update(|state| state.tab = tab);
            }
        })
    }

    fn new(env: &MenuEnvironment, current: Tab, changed: impl Fn(Tab) + 'static) -> UiResult<Self> {
        let strip = SlidingController::new(env);
        widgets::center(&strip)?;
        strip.widget().set_size_request(-1, 47);
        let mut items = Vec::new();
        for tab in Tab::ALL {
            let title = tr(tab.title());
            let item = strip.append(title)?;
            widgets::name(&item, title)?;
            item.widget().set_tooltip_text(Some(title))?;
            items.push(item);
        }
        strip.select(&items[current.index()])?;
        let ids = Tab::ALL.map(|tab| items[tab.index()].id());
        strip.connect_changed(move |item| {
            if let Some(index) = ids.iter().position(|id| *id == item.id()) {
                changed(Tab::ALL[index]);
            }
        });
        Ok(Self {
            strip,
            items,
            text: Cell::new(true),
        })
    }

    pub fn widget(&self) -> SlidingController {
        self.strip.clone()
    }

    pub fn render(&self, tab: Tab, text: bool) -> UiResult {
        if self.text.get() != text {
            for (item, page) in self.items.iter().zip(Tab::ALL) {
                item.set_label(if text {
                    tr(page.title())
                } else {
                    match page {
                        Tab::Display => "▣",
                        Tab::Usb => "USB",
                        Tab::Applications => "☷",
                        Tab::Snapshots => "◷",
                        Tab::Settings => "⚙",
                    }
                })?;
            }
            self.text.set(text);
        }
        // Reselecting during a refresh would cancel an in-flight wheel gesture.
        let target = &self.items[tab.index()];
        if self.strip.selected().as_ref().map(MenuItem::id) != Some(target.id()) {
            self.strip.select(target)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn native_selection_survives_refresh_and_compact_mode() {
        let changes = Rc::new(Cell::new(None));
        let log = changes.clone();
        let tabs = Tabs::new(&MenuEnvironment::default(), Tab::Usb, move |tab| {
            log.set(Some(tab))
        })
        .unwrap();
        tabs.render(Tab::Usb, false).unwrap();
        assert_eq!(tabs.strip.selected().unwrap().id(), tabs.items[1].id());
        assert_eq!(changes.take(), None);
        tabs.strip.select(&tabs.items[4]).unwrap();
        assert_eq!(changes.take(), Some(Tab::Settings));
        tabs.render(Tab::Settings, true).unwrap();
        assert_eq!(changes.take(), None);
        assert_eq!(
            tabs.items[4].get_label().unwrap().as_deref(),
            Some(tr("Settings"))
        );
        tabs.render(Tab::Display, true).unwrap();
        assert_eq!(tabs.strip.selected().unwrap().id(), tabs.items[0].id());
    }
}
