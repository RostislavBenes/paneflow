use gpui::{ClipboardItem, TestAppContext, point, px};

use super::Rig;
use crate::app::diff_dock::DiffDockTab;
use crate::app::sidebar::context_menu::TerminalMenuAction;
use crate::terminal::{MenuCopy, TerminalEvent, TerminalMenuRequest};

fn open_menu(rig: &mut Rig<'_>, has_selection: bool, output: MenuCopy) {
    let name = rig.names()[0].1.clone();
    let terminal = rig.terminal(&name);
    let request = menu_request(has_selection, output);
    rig.act(|app, _, cx| app.handle_terminal_event(terminal, &request, cx));
}

fn menu_request(has_selection: bool, output: MenuCopy) -> TerminalEvent {
    TerminalEvent::OpenContextMenu(TerminalMenuRequest {
        position: point(px(300.), px(200.)),
        has_selection,
        selected_line: None,
        command: MenuCopy::None,
        output: output.clone(),
        command_and_output: output,
        output_mark: has_selection.then_some(1),
    })
}

fn rows(rig: &mut Rig<'_>) -> Vec<(String, bool)> {
    rig.act(|app, _, _| {
        let menu = app.terminal_menu_open.clone().expect("the menu is open");
        let menu = app.terminal_menu(&menu);
        menu.labels_for_test()
            .into_iter()
            .enumerate()
            .map(|(index, label)| (label, menu.enabled_at_for_test(index)))
            .collect()
    })
}

fn row(label: &str, enabled: bool) -> (String, bool) {
    (label.to_owned(), enabled)
}

#[gpui::test]
fn pin_the_terminal_menu_offers_only_what_can_be_copied(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(pin_the_terminal_menu_offers_only_what_can_be_copied) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_menu(&mut rig, false, MenuCopy::None);
    assert_eq!(
        rows(&mut rig),
        [
            row("Copy Command", false),
            row("Copy Output", false),
            row("Copy Command and Output", false),
            row("Paste", true),
            row("Find\u{2026}", true)
        ]
    );

    open_menu(&mut rig, true, MenuCopy::TooLarge { limit: 400_000 });
    assert_eq!(
        rows(&mut rig),
        [
            row("Copy", true),
            row("Copy Command", false),
            row("Copy Output", true),
            row("Copy Command and Output", true),
            row("Paste", true),
            row("Find in Output\u{2026}", true)
        ]
    );
}

#[gpui::test]
fn pin_a_terminal_menu_choice_closes_it_and_gives_the_terminal_focus(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(pin_a_terminal_menu_choice_closes_it_and_gives_the_terminal_focus)
    {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    let name = rig.names()[0].1.clone();
    let terminal = rig.terminal(&name);
    open_menu(&mut rig, false, MenuCopy::TooLarge { limit: 400_000 });
    rig.act(|app, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("kept".to_owned()));
        let menu = app.terminal_menu_open.clone().expect("the menu is open");
        let action = TerminalMenuAction::CopyCommand(menu.request.output.clone());
        app.run_terminal_menu_action(&menu.terminal, &action, window, cx);
        assert!(app.terminal_menu_open.is_none());
        assert!(gpui::Focusable::focus_handle(terminal.read(cx), cx).is_focused(window));
    });
    assert_eq!(
        rig.toasts(),
        ["Selection not copied: it is larger than the 400 KB copy limit."]
    );
}

#[gpui::test]
fn pin_a_dock_terminal_opens_the_menu_and_reports_a_copy(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(pin_a_dock_terminal_opens_the_menu_and_reports_a_copy) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    rig.act(|app, window, cx| app.open_diff_terminal_tab(window, cx));
    let terminal = rig.act(|app, _, _| {
        app.diff_dock
            .diff_tabs
            .iter()
            .find_map(|tab| match tab {
                DiffDockTab::Terminal(terminal) => Some(terminal.clone()),
                _ => None,
            })
            .expect("the dock holds a terminal")
    });
    rig.act(|_, _, cx| {
        terminal.update(cx, |_, cx| {
            cx.emit(menu_request(false, MenuCopy::None));
            cx.emit(TerminalEvent::SelectionCopied);
        });
    });
    assert_eq!(
        rows(&mut rig),
        [
            row("Copy Command", false),
            row("Copy Output", false),
            row("Copy Command and Output", false),
            row("Paste", true),
            row("Find\u{2026}", true)
        ]
    );
    assert_eq!(rig.toasts(), ["Copied"]);
}
