//! Where a PC that breaks on mouse removal goes without a mouse. Tests never ask this PC's own
//! driver list, except the one that proves it can be read.

use super::*;
use crate::input::Injector;
use butterpollo_config::config::Config;
use butterpollo_input_policy::input_policy::MouseMode;
use std::{cell::Cell, sync::Arc};

thread_local! {
    pub(in crate::input) static BREAKS: Cell<bool> = const { Cell::new(false) };
}

fn injector(config: &str) -> (Injector, Arc<Warnings>) {
    let warnings = Arc::new(Warnings::default());
    let config = Config::parse(config).unwrap();
    let injector =
        Injector::new_options_reported(r"\\.\DISPLAY99", "vhf", &config, warnings.clone()).unwrap();
    (injector, warnings)
}

pub(in crate::input) fn codes(warnings: &Warnings) -> Vec<String> {
    let all = warnings.snapshot();
    all.into_iter().map(|warning| warning.code).collect()
}

#[test]
fn a_stream_there_plugs_in_no_mouse_and_says_so() {
    let (usual, warnings) = injector("");
    assert_eq!(usual.input.policy.mouse_mode, MouseMode::Auto);
    assert!(usual.input.policy.native_touchpad);
    assert!(warnings.snapshot().is_empty());

    BREAKS.set(true);
    let (kept, warnings) = injector("");
    assert_eq!(kept.input.policy.mouse_mode, MouseMode::Injection);
    assert!(!kept.input.policy.native_touchpad);
    assert_eq!(codes(&warnings), ["mouse_removal_crashes"]);

    let (chosen, warnings) = injector("mouse_mode = virtual_mouse\n");
    assert_eq!(chosen.input.policy.mouse_mode, MouseMode::VirtualMouse);
    assert_eq!(codes(&warnings), ["mouse_removal_crashes"]);

    let (_, warnings) = injector("mouse_mode = injection\nnative_touchpad = false\n");
    assert!(warnings.snapshot().is_empty());
}

#[test]
fn the_firmwares_name_for_this_pc_can_be_read() {
    assert!(product().is_some());
}

/// Every Windows has its own class driver in the list, so an empty one means a wrong place.
#[test]
fn windows_list_of_mouse_filters_can_be_read() {
    let filters = mouse_filters();
    assert!(
        filters
            .iter()
            .any(|name| name.eq_ignore_ascii_case("mouclass")),
        "{filters:?}"
    );
}
