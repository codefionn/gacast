//! A pointer press reaches every control a user can see.
//!
//! The simulator and the a11y path click a widget by id, so they cannot see a
//! widget that covers another one. This test hit-tests the centre of every
//! visible button and text input the way the windowed host does, and fails
//! when something else (for example a full-size label in a `Stack`) would take
//! the press. Controls behind an open dialog or menu are covered on purpose.

mod common;

use common::serial;
use gacast_ui::scenario::{Scenario, build_with};
use gacast_ui::{Language, LayoutId};
use schnellui::App;
use schnellui::a11y::Role;
use schnellui::scene::{Point, WidgetId, WidgetKind};
use strum::IntoEnumIterator;

/// The node and its ancestors, nearest first.
fn chain(app: &App, id: WidgetId) -> Vec<WidgetId> {
    let mut out = vec![id];
    let mut at = id;
    while let Some(parent) = app.scene().node(at).and_then(|n| n.parent) {
        out.push(parent);
        at = parent;
    }
    out
}

fn is_dialog(app: &App, id: WidgetId) -> bool {
    matches!(
        app.scene().node(id).map(|n| n.kind),
        Some(WidgetKind::Dialog | WidgetKind::DialogLayer)
    )
}

/// Where the user sees `point` of the control `id`: moved by the offset of
/// every scroll view that holds it. `None` when a scroll view clips it, so a
/// press cannot reach it until the user scrolls there.
fn on_screen(app: &App, id: WidgetId, point: Point) -> Option<Point> {
    let mut at = point;
    for node in chain(app, id).into_iter().skip(1) {
        let is_scroll = matches!(
            app.scene().node(node).map(|n| n.kind),
            Some(WidgetKind::Scroll)
        );
        if !is_scroll {
            continue;
        }
        let offset = app.scene().scroll_offset(node);
        at = Point {
            x: at.x - offset.x,
            y: at.y - offset.y,
        };
        let r = app.scene().layout(node)?.rect;
        if at.x < r.x || at.x > r.x + r.width || at.y < r.y || at.y > r.y + r.height {
            return None;
        }
    }
    Some(at)
}

/// The scenario builders grew deep view trees, and the test thread's 2 MiB stack is thin for
/// them in a debug build. The check runs on a thread that has the room.
const STACK: usize = 64 * 1024 * 1024;

#[test]
fn a_press_at_the_centre_of_every_control_reaches_it() {
    let _guard = serial();
    std::thread::Builder::new()
        .name("pointer".to_owned())
        .stack_size(STACK)
        .spawn(every_control_is_reachable)
        .expect("the thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

fn every_control_is_reachable() {
    let mut misses = Vec::new();
    // German runs longer, so a control may be pushed under another one there. Every layout
    // moves the controls: Compact packs them, Large grows them.
    for (language, layout, scenario) in [Language::En, Language::De]
        .into_iter()
        .flat_map(|language| LayoutId::iter().map(move |layout| (language, layout)))
        .flat_map(|(language, layout)| {
            Scenario::iter().map(move |scenario| (language, layout, scenario))
        })
    {
        let built = build_with(scenario, language, Some(layout)).expect("scenario builds");
        let app = built.app;
        let ids: Vec<WidgetId> = app.scene().preorder().collect();
        for id in ids {
            let Some(a11y) = app.scene().a11y(id) else {
                continue;
            };
            let role = Role::from_u16(a11y.role);
            if !matches!(
                role,
                Role::Button | Role::TextInput | Role::PasswordInput | Role::Tab | Role::Radio
            ) {
                continue;
            }
            if !app.scene().is_effectively_visible(id) {
                continue;
            }
            let Some(rect) = app.scene().layout(id).map(|l| l.rect) else {
                continue;
            };
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            let centre = Point {
                x: rect.x + rect.width / 2.0,
                y: rect.y + rect.height / 2.0,
            };
            let Some(centre) = on_screen(&app, id, centre) else {
                continue;
            };
            let Some(hit) = app.hit_test(centre) else {
                misses.push(format!(
                    "{} ({language:?}, {}): {:?} {:?} gets no hit",
                    scenario.name(),
                    layout.code(),
                    role,
                    a11y.name
                ));
                continue;
            };
            let hit_chain = chain(&app, hit);
            if hit_chain.contains(&id) {
                continue;
            }
            // An open dialog covers what lies behind it.
            let control_chain = chain(&app, id);
            let behind_dialog = hit_chain
                .iter()
                .any(|&node| is_dialog(&app, node) && !control_chain.contains(&node));
            if behind_dialog {
                continue;
            }
            // An open menu lies over what is under it, as a dialog does.
            let in_menu = hit_chain.iter().any(|&node| {
                app.scene()
                    .a11y(node)
                    .is_some_and(|a| matches!(Role::from_u16(a.role), Role::MenuItem | Role::Menu))
            });
            if in_menu {
                continue;
            }
            // A popover the user opened, such as the mention suggestions over the timeline's
            // end, lies over what is under it as a menu does.
            let in_popover = hit_chain.iter().any(|&node| {
                app.scene().overlay_level(node) >= gacast_ui::theme::POPOVER_LEVEL
                    && !control_chain.contains(&node)
            });
            if in_popover {
                continue;
            }
            let kind = app.scene().node(hit).map(|n| n.kind);
            misses.push(format!(
                "{} ({language:?}, {}): {:?} {:?} is covered by a {:?}",
                scenario.name(),
                layout.code(),
                role,
                a11y.name,
                kind
            ));
        }
    }
    assert!(
        misses.is_empty(),
        "pointer cannot reach:\n{}",
        misses.join("\n")
    );
}
