use gpui::{ClipboardItem, TestAppContext, point, px};

use super::Rig;
use crate::app::diff_dock::DiffDockTab;
use crate::app::sidebar::context_menu::TerminalMenuAction;
use crate::terminal::{MenuCopy, TerminalEvent, TerminalMenuRequest};
use crate::ui_primitives::action_menu::MenuEntry;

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
        output_prompt: has_selection.then(|| "$ make\n```\nboom\n```\n".into()),
        selection_prompt: has_selection.then(|| "```\nboom\n```\n".into()),
    })
}

fn rows(rig: &mut Rig<'_>) -> Vec<(String, bool)> {
    rig.act(|app, _, cx| {
        let menu = app.terminal_menu_open.clone().expect("the menu is open");
        let menu = app.terminal_menu(&menu, cx);
        menu.entries()
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| match entry {
                MenuEntry::Item(item) => Some((
                    item.label_for_test().to_owned(),
                    menu.enabled_at_for_test(index),
                )),
                _ => None,
            })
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
            row("Find\u{2026}", true),
            row("No Agent in This Workspace", false)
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
            row("Find in Output\u{2026}", true),
            row("No Agent in This Workspace", false)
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
            row("Find\u{2026}", true),
            row("No Agent in This Workspace", false)
        ]
    );
    assert_eq!(rig.toasts(), ["Copied"]);
}

fn agent_in(rig: &mut Rig<'_>, key: u32, surface: u64) {
    rig.act(|app, _, _| {
        let mut agent = crate::ai_types::AgentSession::new(
            crate::agent_launcher::TerminalAgent::ClaudeCode,
            crate::ai_types::AgentState::Finished,
        );
        agent.surface_id = Some(surface);
        app.workspaces[0].agent_sessions.insert(key, agent);
    });
}

#[gpui::test]
fn pin_the_terminal_menu_sends_to_the_agents_of_the_other_panes(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(pin_the_terminal_menu_sends_to_the_agents_of_the_other_panes) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    rig.act(|app, window, cx| {
        app.open_tab_with_surface(
            0,
            paneflow_config::schema::TerminalSurfaceProfile::Normal,
            crate::app::workspace_ops::SurfaceLaunch::default(),
            window,
            cx,
        )
    });
    let own = rig.surface_id("a");
    agent_in(&mut rig, 1, own);
    open_menu(&mut rig, true, MenuCopy::TooLarge { limit: 400_000 });
    let last = |rig: &mut Rig<'_>, count: usize| {
        let rows = rows(rig);
        rows[rows.len() - count..].to_vec()
    };
    assert_eq!(
        last(&mut rig, 1),
        [row("No Agent in This Workspace", false)],
        "a pane does not send to its own agent"
    );

    let other = rig.surface_id("b");
    agent_in(&mut rig, 2, other);
    assert_eq!(
        last(&mut rig, 2),
        [
            row("Send Output to Agent", true),
            row("Send Selection to Agent", true)
        ]
    );

    let agent = rig.terminal("b");
    rig.act(|_, _, cx| {
        agent.update(cx, |view, _| view.terminal.write_output(b"\x1b[?2004h"));
    });
    let text: std::sync::Arc<str> = "$ make\n```\nboom\n```\n".into();
    rig.act(|app, window, cx| {
        let menu = app.terminal_menu_open.clone().expect("the menu is open");
        let action = TerminalMenuAction::SendToAgent {
            surface_id: other,
            text,
        };
        app.run_terminal_menu_action(&menu.terminal, &action, window, cx);
    });
    let pastes = rig.act(|_, _, cx| agent.read(cx).terminal.queued_pastes());
    assert_eq!(pastes, [("$ make\n```\nboom\n```".to_owned(), false)]);
    assert_eq!(rig.focused().as_deref(), Some("b"));

    open_menu(&mut rig, false, MenuCopy::None);
    assert_eq!(last(&mut rig, 1), [row("Send Output to Agent", false)]);
}
