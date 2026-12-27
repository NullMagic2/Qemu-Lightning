//! Exercise the real HexTk forms without a running desktop or the user's VM library.
use super::*;
use crate::{
    app::Parts, corners::Method, display::Display, drag, photo_decoder::Photos, session::Session,
    widgets::StyleSource,
};
use hextk::{
    application::ApplicationRuntime,
    gdk_desktop::{GdkDisplay, GdkScreen},
    overlay::Overlay,
    toolkit_init::GtkInitialization,
    Window,
};
use std::sync::Arc;

pub(super) fn fixture() -> UiResult<(App, tempfile::TempDir)> {
    let dir = tempfile::tempdir()?;
    let runtime = ApplicationRuntime::default();
    let window = Window::with_environment(&runtime.window_environment())?;
    let overlay = Overlay::new();
    window.set_child(Some(&OwnedWidget::new(overlay.clone())))?;
    let styles = StyleSource {
        screen: GdkScreen::new(&GdkDisplay::new("test")?, 0, "test")?,
        styles: GtkInitialization::new(&runtime).style_environment(),
        window,
    };
    let drags = drag::Registry::default();
    let session = Session::open(
        dir.path().into(),
        dir.path().into(),
        drags.clone(),
        false,
        Arc::new(Photos),
        None,
    );
    let app = App::new(Parts {
        corners: Method::Blend,
        runtime,
        styles,
        overlay,
        session,
        display: Display::new(drags)?,
    });
    Ok((app, dir))
}

#[test]
fn settings_editor_tabs_keep_values_and_disk_size() -> UiResult {
    let (app, _dir) = fixture()?;
    let mut machine = Machine::new("Test".into());
    let sections = Sections::new()?;
    let basics = Basics::build(&app, &sections.page("Basics")?, &machine)?;
    let storage = StorageForm::build(&app, &sections.page("Storage")?, &machine, Some(123))?;
    let audio = Audio::build(&sections.page("Audio")?, &machine)?;
    let integration = Integration::build(&sections.page("Acceleration")?, &machine)?;
    OwnedWidget::new(sections.column.clone()).show_all()?;
    let bar = OwnedWidget::new(sections.column.clone()).children()?[0]
        .downcast_ref::<StackSwitcher>()
        .unwrap()
        .clone();
    basics.description.set_text("Development VM")?;
    basics.hyperv.set_active(true)?;
    basics.kvm.set_active(false)?;
    assert!(!basics.hyperv.is_active() && !basics.hyperv.widget().is_sensitive());
    let audio_id = sections.stack.child_by_name("Audio").unwrap().id;
    bar.button(audio_id).unwrap().activate()?;
    assert_eq!(
        sections.stack.visible_child_name().as_deref(),
        Some("Audio")
    );
    assert!(!audio.source.widget().is_sensitive());
    audio.microphone.set_active(true)?;
    assert!(audio.source.widget().is_sensitive());
    audio.source.set_text("mic-test")?;
    sections.stack.set_visible_child_name("Basics")?;
    basics.cpus.entry().set_text("13")?;
    basics.apply(&mut machine)?;
    assert_eq!(machine.cpus, 13);
    assert_eq!(machine.description, "Development VM");
    audio.apply(&mut machine);
    assert!(machine.microphone_passthrough);
    assert_eq!(machine.microphone_source, "mic-test");
    machine.file_transfers = true;
    integration.tools.set_active(false)?;
    integration.apply(&mut machine);
    assert!(!machine.file_transfers && !machine.attach_guest_tools(true));
    assert_eq!(storage.apply(&mut machine)?, 123);
    machine.validate().unwrap();
    Ok(())
}

#[test]
fn settings_page_and_modals_construct() -> UiResult {
    let (app, _dir) = fixture()?;
    let machine = Machine::new("Test".into());
    app.update(|s| {
        s.replace(vec![crate::model::View {
            muted: None,
            machine: machine.clone(),
            state: "stopped".into(),
            details: String::new(),
            owned: true,
            user_owned: true,
        }]);
    });
    let page = widgets::column(0);
    crate::pages::fill(&app, &page, crate::state::Tab::Settings)?;
    assert!(OwnedWidget::new(page).children()?.len() > 16);
    app.open_editor(
        &machine,
        None,
        "Network",
        Rc::new(|_, _| panic!("cancel saved the draft")),
    )?;
    assert!(app.dismiss_modal());
    app.choose_packages(
        machine.id,
        vec![("tools".into(), "Tools".into())],
        vec!["tools".into()],
    )?;
    assert!(app.dismiss_modal());
    Ok(())
}

fn controls<T: WidgetObject + Clone>(root: &OwnedWidget) -> Vec<T> {
    let mut found = Vec::new();
    if let Some(child) = root.downcast_ref::<T>() {
        found.push(child.clone());
    } else {
        for child in root.children().unwrap() {
            found.extend(controls::<T>(&child));
        }
    }
    found
}

#[test]
fn settings_modal_cancel_warning_then_confirm_preserves_draft() -> UiResult {
    let (app, _dir) = fixture()?;
    let machine = Machine::new("Original".into());
    let saved = Rc::new(std::cell::RefCell::new(Vec::new()));
    let result = saved.clone();
    app.open_editor(
        &machine,
        None,
        "Acceleration",
        Rc::new(move |machine, _| result.borrow_mut().push(machine)),
    )?;
    let root = OwnedWidget::new(app.overlay().clone());
    let stack = controls::<Stack>(&root)
        .into_iter()
        .find(|s| s.child_by_name("Acceleration").is_some())
        .unwrap();
    let page = stack.child_by_name("Acceleration").unwrap().object;
    let virtio = controls::<Switch>(&page)[0].clone();
    virtio.set_active(true)?;
    let editor = app.top_layer(|l| l.serial());
    app.accept_modal();
    assert_ne!(app.top_layer(|l| l.serial()), editor);
    assert!(app.dismiss_modal());
    assert!(saved.borrow().is_empty());
    assert_eq!(app.top_layer(|l| l.serial()), editor);
    assert!(virtio.is_active());
    app.accept_modal();
    app.accept_modal();
    assert!(app.top_layer(|l| l.serial()).is_none());
    let results = saved.borrow();
    assert_eq!(results.len(), 1);
    let mut expected = machine;
    expected.paravirtualized = true;
    assert_eq!(results[0], expected);
    Ok(())
}

#[test]
fn settings_theme_and_localized_tabs_load() -> UiResult {
    let provider = hextk::css::CssProvider::new();
    provider.load_from_data(&crate::look::Look::default().css(), 600)?;
    let sections = Sections::new()?;
    for title in ["Basics", "Storage", "Acceleration", "Audio", "Network"] {
        sections.page(title)?;
    }
    OwnedWidget::new(sections.column.clone()).show_all()?;
    let width = sections.column.widget().get_preferred_width()?;
    assert!(width.minimum <= crate::modal::WIDE, "{width:?}");
    Ok(())
}

#[test]
fn inline_audio_controls_and_expansion_survive_refresh() -> UiResult {
    use hextk::{Button, scale::Scale};
    let (app, _dir) = fixture()?;
    let mut m = Machine::new("Audio".into());
    m.audio.volume = 65;
    app.update(|s| {
        s.replace(vec![crate::model::View {
            muted: None,
            machine: m.clone(), state: "stopped".into(), details: String::new(), owned: true, user_owned: true,
        }]);
    });
    let build = || -> UiResult<OwnedWidget> {
        let stopped = app.current().unwrap().state == "stopped";
        let root = OwnedWidget::new(crate::pages::audio::panel(&app, &m, stopped)?);
        root.show_all()?;
        Ok(root)
    };
    let toggle = |root: &OwnedWidget, i: usize| -> UiResult {
        let buttons: Vec<_> = controls::<Button>(root).into_iter()
            .filter(|b| b.widget().get_style_context().unwrap().has_class("ql-disclosure"))
            .collect();
        buttons[i].clicked()?;
        Ok(())
    };
    let closed = build()?;
    assert!(controls::<Scale>(&closed).is_empty());
    toggle(&closed, 0)?;
    let content = build()?;
    assert_eq!(controls::<ComboBoxText>(&content).len(), 2);
    toggle(&content, 1)?;
    let switches = controls::<Switch>(&content);
    let scale = controls::<Scale>(&content)[0].clone();
    let inputs = controls::<ComboBoxText>(&content);
    assert_eq!(scale.value(),65.);
    assert_eq!(switches.len(), 1, "only microphone access belongs here");
    assert!(!switches[0].is_active());
    assert!(!inputs[1].widget().is_sensitive());
    assert!(inputs[0].widget().is_sensitive());
    assert!(scale.widget().is_sensitive());
    switches[0].set_active(true)?;
    assert!(inputs[1].widget().is_sensitive());
    switches[0].set_active(false)?;
    assert!(!inputs[1].widget().is_sensitive());
    scale.set_value(72.)?;
    assert!(app.top_layer(|_| ()).is_none());
    let refreshed = build()?;
    assert_eq!(controls::<ComboBoxText>(&refreshed).len(), 8);
    app.update(|s| s.views[0].state = "running".into());
    let live = build()?;
    assert!(controls::<Scale>(&live).iter().all(|x| !x.widget().is_sensitive()));
    assert!(controls::<Switch>(&live).iter().all(|x| !x.widget().is_sensitive()));
    assert!(controls::<ComboBoxText>(&live).iter().all(|x| !x.widget().is_sensitive()));
    Ok(())
}
