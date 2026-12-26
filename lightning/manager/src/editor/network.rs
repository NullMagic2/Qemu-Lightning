//! Network mode and forwarding rules. Drafts stay local until the editor saves.
use super::{combo, hint, option, text_of, FORM_GAP};
use crate::{
    app::App,
    i18n::tr,
    icons::{Glyph, Ink},
    modal::{field, Choice, Modal},
    model::{Forward, Machine, Network},
    widgets::{self, report, UiResult},
};
use hextk::{
    combo_box::ComboBoxText,
    entry::Entry,
    geometry::PixelDimensions,
    image::{Image, ImagePixels},
    png::PngDecodeOptions,
    stack::Stack,
    switch::Switch,
    widget_box::WidgetBox,
    widget_object::OwnedWidget,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, OnceLock},
};

pub(super) struct Connection {
    mode: ComboBoxText,
    bridge: Entry,
    connected: Switch,
    internet: Switch,
    rules: Rc<Rules>,
}

impl Connection {
    pub(super) fn build(app: &App, page: &WidgetBox, machine: &Machine) -> UiResult<Self> {
        let active = match machine.network {
            Network::Nat { .. } => "nat",
            Network::Bridge { .. } => "bridge",
            Network::Isolated => "isolated",
            Network::None => "none",
        };
        let mode = combo(
            &[
                ("nat", "Shared internet · NAT"),
                ("bridge", "Host bridge"),
                ("isolated", "Restricted network"),
                ("none", "Disconnected"),
            ],
            active,
        )?;
        widgets::add(page, field("Connection", mode.clone())?)?;
        let connected = option(page, "Connect at startup", "", machine.network_connected)?;
        let stack = Stack::new();
        stack.set_homogeneous(false)?;
        let nat = widgets::column(FORM_GAP);
        let internet = option(
            &nat,
            "Internet only",
            "Block outbound access to the local network. Requires lightning-network.",
            machine.internet_only,
        )?;
        let rules = Rc::new(Rules {
            items: RefCell::new(match &machine.network {
                Network::Nat { forwards } => forwards.clone(),
                _ => Vec::new(),
            }),
            rows: widgets::column(0),
        });
        let heading = widgets::row(10);
        widgets::add(&heading, diagram()?)?;
        widgets::grow(
            &heading,
            widgets::label(tr("Port forwarding"), "ql-strong")?,
        )?;
        let add = widgets::button(Some(Glyph::Plus), tr("Add"), "ql-neutral ql-small")?;
        let draft = rules.clone();
        let target = app.clone();
        add.connect_clicked(move |_| report(draft.edit(&target, None)))?;
        widgets::add(&heading, add)?;
        widgets::add(&nat, heading)?;
        widgets::add(&nat, rules.rows.clone())?;
        rules.refresh(app)?;
        stack.add_named(OwnedWidget::new(nat), "nat".into())?;
        let bridge = Entry::new(match &machine.network {
            Network::Bridge { name } => name,
            _ => "br0",
        })?;
        stack.add_named(
            OwnedWidget::new(field("Bridge name", bridge.clone())?),
            "bridge".into(),
        )?;
        for (id, explanation) in [
            ("isolated", "No internet or LAN access."),
            ("none", "No network adapter will be attached."),
        ] {
            stack.add_named(
                OwnedWidget::new(widgets::paragraph(tr(explanation), "ql-dim", 48)?),
                id.into(),
            )?;
        }
        widgets::add(page, stack.clone())?;
        stack.set_visible_child_name(active)?;
        connected.widget().set_sensitive(active != "none")?;
        let link = connected.clone();
        mode.connect_changed(move |combo| {
            if let Ok(Some(id)) = combo.get_active_id() {
                report(
                    link.widget()
                        .set_sensitive(id != "none")
                        .map_err(Into::into),
                );
                report(stack.set_visible_child_name(&id).map_err(Into::into));
            }
        });
        Ok(Self {
            mode,
            bridge,
            connected,
            internet,
            rules,
        })
    }

    pub(super) fn link_tools(&self, tools: &Switch, clipboard: &Switch) -> UiResult {
        let tools = tools.clone();
        let clipboard = clipboard.clone();
        let update = move |nat: bool| -> UiResult {
            tools.widget().set_sensitive(nat)?;
            clipboard.widget().set_sensitive(nat && tools.is_active())?;
            Ok(())
        };
        update(self.mode.get_active_id().as_deref() == Some("nat"))?;
        self.mode.connect_changed(move |combo| {
            report(update(
                combo.get_active_id().ok().flatten().as_deref() == Some("nat"),
            ));
        });
        Ok(())
    }

    pub(super) fn apply(&self, machine: &mut Machine) {
        machine.network = match self.mode.get_active_id().as_deref() {
            Some("bridge") => Network::Bridge {
                name: text_of(&self.bridge),
            },
            Some("none") => Network::None,
            Some("isolated") => Network::Isolated,
            _ => Network::Nat {
                forwards: self.rules.items.borrow().clone(),
            },
        };
        machine.network_connected = self.connected.is_active();
        machine.internet_only = self.internet.is_active();
        if !matches!(machine.network, Network::Nat { .. }) {
            machine.file_transfers = false;
        }
    }
}

fn diagram() -> UiResult<Image> {
    static ART: OnceLock<Arc<ImagePixels>> = OnceLock::new();
    let pixels = if let Some(pixels) = ART.get() {
        pixels.clone()
    } else {
        let pixels = Arc::new(ImagePixels::from_png(
            include_bytes!("../../assets/forward.png"),
            PngDecodeOptions::pixbuf(),
        )?);
        ART.get_or_init(|| pixels).clone()
    };
    Ok(Image::new_from_scaled_pixels(
        pixels,
        PixelDimensions::new(84, 28)?,
    )?)
}

struct Rules {
    items: RefCell<Vec<Forward>>,
    rows: WidgetBox,
}

impl Rules {
    fn later(self: &Rc<Self>, app: &App) {
        let (draft, target) = (self.clone(), app.clone());
        app.context().post(move || report(draft.refresh(&target)));
    }

    fn refresh(self: &Rc<Self>, app: &App) -> UiResult {
        widgets::clear(&self.rows)?;
        if self.items.borrow().is_empty() {
            hint(
                &self.rows,
                "No ports forwarded. New rules listen on this computer only.",
            )?;
        }
        for (index, rule) in self.items.borrow().iter().enumerate() {
            let protocol = if rule.udp { "UDP" } else { "TCP" };
            let address = if rule.lan { "0.0.0.0" } else { "127.0.0.1" };
            let title = format!(
                "{protocol}   {address}:{}  →  {}",
                rule.host_port, rule.guest_port
            );
            let buttons = widgets::row(6);
            let edit = widgets::button(None, tr("Edit"), "ql-neutral ql-small")?;
            let (draft, target) = (Rc::downgrade(self), app.clone());
            edit.connect_clicked(move |_| {
                if let Some(draft) = draft.upgrade() {
                    report(draft.edit(&target, Some(index)));
                }
            })?;
            let remove =
                widgets::icon_button(Glyph::Trash, 16, Ink::Normal, tr("Remove"), "ql-round")?;
            let (draft, target, expected) = (Rc::downgrade(self), app.clone(), rule.clone());
            remove.connect_clicked(move |_| {
                if let Some(draft) = draft.upgrade() {
                    let mut items = draft.items.borrow_mut();
                    if items.get(index) == Some(&expected) {
                        items.remove(index);
                        draft.later(&target);
                    }
                }
            })?;
            widgets::add(&buttons, edit)?;
            widgets::add(&buttons, remove)?;
            let scope = if rule.lan {
                tr("All host interfaces")
            } else {
                tr("This computer")
            };
            widgets::add(
                &self.rows,
                widgets::setting(None, &title, scope, Some(OwnedWidget::new(buttons)))?,
            )?;
        }
        OwnedWidget::new(self.rows.clone()).show_all()?;
        Ok(())
    }

    fn edit(self: &Rc<Self>, app: &App, index: Option<usize>) -> UiResult {
        let page = widgets::column(FORM_GAP);
        let form = RuleForm::build(
            &page,
            index.and_then(|i| self.items.borrow().get(i).cloned()),
        )?;
        let focus = form.host.clone();
        let (draft, target) = (self.clone(), app.clone());
        let save = Choice::primary("Apply", move || {
            let mut items = draft.items.borrow_mut();
            match form.read(&items, index) {
                Ok(rule) => match index {
                    Some(i) => items[i] = rule,
                    None => items.push(rule),
                },
                Err(message) => {
                    target.error(tr(message));
                    return false;
                }
            }
            draft.later(&target);
            true
        });
        app.show_modal(
            Modal::new("Port forwarding", page, vec![Choice::cancel(), save])
                .wide()
                .focused(focus),
        )?;
        Ok(())
    }
}

struct RuleForm {
    host: Entry,
    guest: Entry,
    protocol: ComboBoxText,
    lan: Switch,
}

impl RuleForm {
    fn build(page: &WidgetBox, rule: Option<Forward>) -> UiResult<Self> {
        let host = Entry::new(
            &rule
                .as_ref()
                .map(|r| r.host_port.to_string())
                .unwrap_or_default(),
        )?;
        let guest = Entry::new(
            &rule
                .as_ref()
                .map(|r| r.guest_port.to_string())
                .unwrap_or_default(),
        )?;
        let protocol = combo(
            &[("tcp", "TCP"), ("udp", "UDP")],
            if rule.as_ref().is_some_and(|r| r.udp) {
                "udp"
            } else {
                "tcp"
            },
        )?;
        let pair = widgets::row(FORM_GAP);
        pair.set_homogeneous(true)?;
        widgets::grow(&pair, field("Host port", host.clone())?)?;
        widgets::grow(&pair, field("Guest port", guest.clone())?)?;
        widgets::add(page, pair)?;
        widgets::add(page, field("Protocol", protocol.clone())?)?;
        let lan = option(
            page,
            "All host interfaces",
            "Other computers may reach this port. Leave off for local access only.",
            rule.is_some_and(|r| r.lan),
        )?;
        Ok(Self {
            host,
            guest,
            protocol,
            lan,
        })
    }

    fn read(&self, items: &[Forward], index: Option<usize>) -> Result<Forward, &'static str> {
        let port = |entry: &Entry| {
            let text = text_of(entry);
            text.parse::<u16>()
                .ok()
                .filter(|&n| n > 0 && text.bytes().all(|b| b.is_ascii_digit()))
                .ok_or("Enter a port from 1 to 65535.")
        };
        let rule = Forward {
            host_port: port(&self.host)?,
            guest_port: port(&self.guest)?,
            udp: self.protocol.get_active_id().as_deref() == Some("udp"),
            lan: self.lan.is_active(),
        };
        if items
            .iter()
            .enumerate()
            .any(|(i, r)| Some(i) != index && r.host_port == rule.host_port && r.udp == rule.udp)
        {
            return Err("Duplicate forwarded host port.");
        }
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_forward_editor_validates_scope_protocol_and_duplicates() -> UiResult {
        let form = RuleForm::build(&widgets::column(0), None)?;
        form.guest.set_text("22")?;
        for invalid in ["", "0", "65536", "-1", "1.2", "+9"] {
            form.host.set_text(invalid)?;
            assert!(form.read(&[], None).is_err());
        }
        form.host.set_text("2222")?;
        let rule = form.read(&[], None).unwrap();
        assert_eq!(
            rule,
            Forward {
                host_port: 2222,
                guest_port: 22,
                udp: false,
                lan: false
            }
        );
        let saved = vec![rule.clone()];
        assert!(form.read(&saved, None).is_err());
        assert_eq!(form.read(&saved, Some(0)).unwrap(), rule);
        form.protocol.set_active_id(Some("udp"))?;
        form.lan.set_active(true)?;
        let rule = form.read(&saved, None).unwrap();
        assert!(rule.udp && rule.lan);
        let edit = RuleForm::build(&widgets::column(0), Some(rule.clone()))?;
        assert_eq!(edit.read(&[], None).unwrap(), rule);
        Ok(())
    }

    #[test]
    fn settings_network_switches_preserve_drafts_and_clear_incompatible_tools() -> UiResult {
        let (app, _dir) = super::super::tests::fixture()?;
        let mut vm = Machine::new("Test".into());
        vm.file_transfers = true;
        vm.network = Network::Nat {
            forwards: vec![Forward {
                host_port: 5555,
                guest_port: 55,
                udp: true,
                lan: false,
            }],
        };
        let original = vm.network.clone();
        let page = widgets::column(0);
        let form = Connection::build(&app, &page, &vm)?;
        OwnedWidget::new(page.clone()).show_all()?;
        let stack = OwnedWidget::new(page)
            .children()?
            .last()
            .unwrap()
            .downcast_ref::<Stack>()
            .unwrap()
            .clone();
        for id in ["bridge", "isolated", "none", "nat"] {
            form.mode.set_active_id(Some(id))?;
            assert_eq!(stack.visible_child_name().as_deref(), Some(id));
            assert_eq!(form.connected.widget().is_sensitive(), id != "none");
        }
        form.internet.set_active(true)?;
        form.connected.set_active(false)?;
        form.apply(&mut vm);
        assert_eq!(vm.network, original);
        assert!(vm.file_transfers && vm.internet_only && !vm.network_connected);
        form.mode.set_active_id(Some("bridge"))?;
        form.bridge.set_text("br-test")?;
        form.apply(&mut vm);
        assert_eq!(
            vm.network,
            Network::Bridge {
                name: "br-test".into()
            }
        );
        assert!(!vm.file_transfers);
        vm.validate().unwrap();
        Ok(())
    }
}
