//! Module: lightning.manager.tests.state
//! Purpose: Check selection, search and the power states.
//! Created: 2026-12-25
//! Architecture: Uses plain machines without a backend.
use crate::{
    model::{Machine, View},
    state::{snapshot_names, Power, State, Tab},
};

fn view(name: &str, state: &str) -> View {
    View {
        muted: None,
        machine: Machine::new(name.into()),
        state: state.into(),
        details: String::new(),
        owned: true,
        user_owned: true,
    }
}

#[test]
fn second_instance_starts_powered_off_until_explicitly_attached_and_skips_other_users() {
    let mut state = State::default();
    let mut other_user = view("Other User VM", "running");
    other_user.owned = false;
    other_user.user_owned = false;

    let mut second_window_vm = view("My Running VM", "running");
    second_window_vm.owned = false;
    second_window_vm.user_owned = true;
    let my_id = second_window_vm.machine.id;

    // Auto-select skips VMs owned by another user and selects the current user's VM.
    state.replace(vec![other_user.clone(), second_window_vm.clone()]);
    assert_eq!(state.selected, Some(my_id));

    // Because this second instance did not start `My Running VM`, it starts powered off.
    assert_eq!(state.power_of(state.current().unwrap()), Power::Off);
    assert!(!state.is_attached(state.current().unwrap()));

    // Explicitly clicking Start in the second instance attaches to the existing running VM.
    state.attach(my_id);
    assert_eq!(state.power_of(state.current().unwrap()), Power::Running);
    assert!(state.is_attached(state.current().unwrap()));

    // Other users' VMs never become attached even if attach() were called, and are never auto-selected.
    state.attach(other_user.machine.id);
    assert_eq!(state.power_of(&other_user), Power::Off);
    let mut only_foreign = State::default();
    only_foreign.replace(vec![other_user]);
    assert_eq!(only_foreign.selected, None);

    // Once the underlying VM stops, attachment resets back to powered off.
    second_window_vm.state = "stopped".into();
    state.replace(vec![second_window_vm]);
    assert!(state.attached.is_empty());
    assert_eq!(state.power_of(state.current().unwrap()), Power::Off);
}

#[test]
fn non_owned_running_vms_do_not_block_window_close() {
    let mut state = State::default();
    let mut foreign = view("Windows 11", "running");
    foreign.owned = false;
    state.replace(vec![foreign]);
    assert!(!state.any_active());

    let local = view("Ubuntu", "running");
    state.replace(vec![local]);
    assert!(state.any_active());
}

#[test]
fn first_machine_is_selected_and_kept() {
    let mut state = State::default();
    let views = vec![view("Windows 11", "running"), view("Ubuntu", "stopped")];
    let second = views[1].machine.id;
    assert!(state.replace(views.clone()));
    assert_eq!(state.current().unwrap().machine.name, "Windows 11");
    state.select(second);
    assert!(!state.replace(views));
    assert_eq!(state.selected, Some(second));
}

#[test]
fn removing_the_selected_machine_selects_another() {
    let mut state = State::default();
    let views = vec![view("One", "stopped"), view("Two", "stopped")];
    state.replace(views.clone());
    state.snapshots = Some(vec!["old".into()]);
    assert!(state.replace(views[1..].to_vec()));
    assert_eq!(state.current().unwrap().machine.name, "Two");
    assert_eq!(state.snapshots, None);
    assert!(state.replace(Vec::new()));
    assert!(state.current().is_none());
}

#[test]
fn selecting_a_machine_returns_to_its_display() {
    let mut state = State::default();
    let views = vec![view("One", "stopped"), view("Two", "stopped")];
    let second = views[1].machine.id;
    state.replace(views);
    state.tab = Tab::Settings;
    state.select(second);
    assert_eq!(state.tab, Tab::Display);
}

#[test]
fn search_ignores_case_and_outer_spaces() {
    let mut state = State::default();
    state.replace(vec![
        view("Windows 11", "stopped"),
        view("Ubuntu", "stopped"),
    ]);
    state.query = " WIN ".into();
    assert_eq!(state.listed().len(), 1);
    state.query.clear();
    assert_eq!(state.listed().len(), 2);
}

#[test]
fn unknown_states_count_as_busy() {
    let cases = [
        ("stopped", Power::Off, false),
        ("shutdown", Power::Stopping, false),
        ("stopping", Power::Stopping, false),
        ("running", Power::Running, true),
        ("prelaunch", Power::Running, true),
        ("paused", Power::Paused, true),
        ("internal-error", Power::Busy, false),
    ];

    for (name, power, on) in cases {
        assert_eq!(Power::of(&view("", name)), power);
        assert_eq!(power.on(), on);
    }
}

#[test]
fn tabs_stop_at_both_ends() {
    assert_eq!(Tab::Display.moved(-1), Tab::Display);
    assert_eq!(Tab::Display.moved(1), Tab::Usb);
    assert_eq!(Tab::Settings.moved(1), Tab::Settings);
}

#[test]
fn the_empty_snapshot_sentence_is_not_a_name() {
    assert_eq!(snapshot_names("first\nsecond\n"), ["first", "second"]);
    assert!(snapshot_names("No snapshots exist yet.").is_empty());
}

#[test]
fn normal_shutdown_does_not_request_forced_power_off() {
    for status in ["stopping", "shutdown", "stopped"] {
        let mut state = State::default();
        state.replace(vec![view("Guest", status)]);
        assert!(!state.any_active());
        assert_ne!(Power::of(state.current().unwrap()).title(), "Powering off…");
    }
}
