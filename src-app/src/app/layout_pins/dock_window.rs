use std::time::{Duration, Instant};

use gpui::{AppContext as _, EntityInputHandler as _, TestAppContext, VisualTestContext};
use paneflow_config::schema::TerminalSurfaceProfile;

use super::Rig;
use crate::app::diff_dock::DiffDockTab;
use crate::app::diff_dock::code::view::CodeView;
use crate::app::workspace_ops::SurfaceLaunch;
use crate::{NextTab, PreviousTab};

fn open_second_tab(rig: &mut Rig<'_>) {
    rig.act(|app, window, cx| {
        app.open_tab_with_surface(
            0,
            TerminalSurfaceProfile::Normal,
            SurfaceLaunch::default(),
            window,
            cx,
        )
    });
}

fn show_next_tab(rig: &mut Rig<'_>) {
    rig.act(|app, window, cx| {
        app.handle_next_tab(&NextTab, window, cx);
        app.sync_diff_dock_session(cx);
    });
}

fn show_previous_tab(rig: &mut Rig<'_>) {
    rig.act(|app, window, cx| {
        app.handle_previous_tab(&PreviousTab, window, cx);
        app.sync_diff_dock_session(cx);
    });
}

fn open_dock_with_a_file_tab(rig: &mut Rig<'_>) {
    rig.act(|app, _, cx| {
        app.sync_diff_dock_session(cx);
        app.diff_dock.diff_tabs.push(DiffDockTab::PendingFile);
        app.diff_dock.picked = true;
        app.toggle_diff_dock(cx);
    });
}

#[gpui::test]
fn a_detached_dock_leaves_the_main_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_detached_dock_leaves_the_main_window) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);
    rig.act(|app, _, cx| {
        app.mark_diff_dock_detached(cx);
        assert!(app.diff_dock_visible());
        assert!(!app.diff_dock_in_main());
        assert!(!app.diff_dock_beside_grid());

        app.mark_diff_dock_attached(cx);
        assert!(app.diff_dock_visible());
        assert!(app.diff_dock_in_main());
        assert!(app.diff_dock_beside_grid());
    });
}

#[gpui::test]
fn a_detached_dock_follows_the_shown_tab(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_detached_dock_follows_the_shown_tab) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_second_tab(&mut rig);
    show_previous_tab(&mut rig);
    open_dock_with_a_file_tab(&mut rig);
    let first = rig.act(|app, _, cx| {
        app.mark_diff_dock_detached(cx);
        app.diff_dock.owner
    });

    show_next_tab(&mut rig);
    rig.act(|app, _, _| {
        assert_ne!(app.diff_dock.owner, first);
        assert_eq!(app.diff_dock.owner, app.active_session_id());
        assert!(app.diff_dock_visible(), "the window stays in use");
        assert!(
            app.diff_dock_picker_shown(),
            "a new dock offers its surfaces"
        );
    });

    show_previous_tab(&mut rig);
    rig.act(|app, _, _| {
        assert_eq!(app.diff_dock.owner, first);
        assert!(matches!(
            app.diff_dock.diff_tabs.as_slice(),
            [DiffDockTab::PendingFile]
        ));
        assert!(!app.diff_dock_picker_shown());
    });
}

#[gpui::test]
fn a_tab_only_visited_while_detached_does_not_keep_the_dock_open(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_tab_only_visited_while_detached_does_not_keep_the_dock_open) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_second_tab(&mut rig);
    show_previous_tab(&mut rig);
    open_dock_with_a_file_tab(&mut rig);
    rig.act(|app, _, cx| app.mark_diff_dock_detached(cx));
    show_next_tab(&mut rig);
    show_previous_tab(&mut rig);
    rig.act(|app, _, cx| {
        app.mark_diff_dock_attached(cx);
        assert!(app.diff_dock_in_main());
    });
    show_next_tab(&mut rig);
    rig.act(|app, _, _| assert!(!app.diff_dock.open));
    show_previous_tab(&mut rig);
    rig.act(|app, _, _| assert!(app.diff_dock.open));
}

#[gpui::test]
fn reattaching_keeps_an_unsaved_file(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(reattaching_keeps_an_unsaved_file) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    rig.act(|app, window, cx| {
        app.sync_diff_dock_session(cx);
        let view =
            cx.new(|cx| CodeView::ready_for_test("/repo/dirty.rs".into(), "fn main() {}\n", cx));
        view.update(cx, |view, cx| {
            view.replace_text_in_range(None, "edited ", window, cx);
        });
        app.diff_dock.diff_tabs.push(DiffDockTab::File(view));
        app.diff_dock.picked = true;
        app.toggle_diff_dock(cx);
        app.mark_diff_dock_detached(cx);
        app.mark_diff_dock_attached(cx);
        assert_eq!(app.all_unsaved_views(cx).len(), 1);
        assert!(app.unsaved_dialog.is_none());
    });
}

#[gpui::test]
fn a_detached_dock_ignores_dismissing_and_maximizing(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_detached_dock_ignores_dismissing_and_maximizing) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);
    rig.act(|app, window, cx| {
        app.mark_diff_dock_detached(cx);
        app.dismiss_diff_dock_panel(cx);
        app.toggle_diff_dock_maximize(window, cx);
        assert!(app.diff_dock_visible());
        assert!(!app.diff_dock_fills_panel());
    });
}

fn detach(rig: &mut Rig<'_>) -> VisualTestContext {
    rig.act(|app, _, cx| app.detach_diff_dock(cx));
    let window = rig
        .act(|app, _, _| app.diff_dock.window)
        .expect("the dock has its own window");
    VisualTestContext::from_window(window.into(), rig.cx)
}

fn window_count(rig: &mut Rig<'_>) -> usize {
    rig.cx.update(|_, cx| cx.windows().len())
}

#[gpui::test]
fn detaching_opens_one_window_and_draws_the_dock_there(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(detaching_opens_one_window_and_draws_the_dock_there) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);
    let mut dock = detach(&mut rig);
    assert_eq!(window_count(&mut rig), 2);
    assert!(dock.debug_bounds("diff-dock-panel").is_some());
    assert!(rig.cx.debug_bounds("diff-dock-panel").is_none());

    rig.act(|app, _, cx| app.detach_diff_dock(cx));
    assert_eq!(window_count(&mut rig), 2, "the dock has one window at most");
}

#[gpui::test]
fn closing_the_dock_window_brings_the_dock_back(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(closing_the_dock_window_brings_the_dock_back) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);

    detach(&mut rig);
    rig.act(|app, _, cx| app.reattach_diff_dock(cx));
    assert_eq!(window_count(&mut rig), 1);
    rig.act(|app, _, _| assert!(app.diff_dock_in_main()));

    let mut dock = detach(&mut rig);
    assert!(dock.simulate_close(), "the window lets itself be closed");
    dock.update(|window, _| window.remove_window());
    rig.cx.run_until_parked();
    assert_eq!(window_count(&mut rig), 1);
    rig.act(|app, _, _| {
        assert!(app.diff_dock_in_main());
        assert!(app.diff_dock.window.is_none());
    });
    assert!(rig.cx.debug_bounds("diff-dock-panel").is_some());
}

#[gpui::test]
fn toggling_a_detached_dock_raises_its_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(toggling_a_detached_dock_raises_its_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    assert!(!dock.update(|window, _| window.is_window_active()));
    rig.act(|app, _, cx| app.toggle_diff_dock(cx));
    assert!(dock.update(|window, _| window.is_window_active()));
    rig.act(|app, _, _| assert!(app.diff_dock.detached));
}

#[gpui::test]
fn a_dock_window_without_a_workspace_stays_empty(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_dock_window_without_a_workspace_stays_empty) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    assert!(dock.debug_bounds("dock-window-empty").is_none());
    rig.act(|app, window, cx| {
        app.session_exit_pending = true;
        app.close_workspace_at(0, window, cx);
    });
    assert!(dock.debug_bounds("dock-window-empty").is_some());
    assert!(dock.debug_bounds("diff-dock-panel").is_none());
}

#[gpui::test]
fn quitting_the_main_window_closes_the_dock_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(quitting_the_main_window_closes_the_dock_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    detach(&mut rig);
    rig.act(|app, _, cx| {
        app.cached_config.on_quit = Some(paneflow_config::schema::OnQuit::Keep);
        app.request_quit(cx);
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while window_count(&mut rig) > 1 {
        assert!(
            Instant::now() < deadline,
            "the dock window outlives the app"
        );
        std::thread::sleep(Duration::from_millis(5));
        rig.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_dock_menu_moves_the_dock_out_and_back(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(the_dock_menu_moves_the_dock_out_and_back) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    rig.act(|app, window, cx| app.handle_detach_diff_dock(&crate::DetachDiffDock, window, cx));
    rig.act(|app, _, _| assert!(app.diff_dock.detached));
    assert_eq!(window_count(&mut rig), 2);
    rig.act(|app, window, cx| app.handle_detach_diff_dock(&crate::DetachDiffDock, window, cx));
    rig.act(|app, _, _| assert!(app.diff_dock_in_main()));
    assert_eq!(window_count(&mut rig), 1);
}

fn wait_for_the_files_of(rig: &mut Rig<'_>, dock: &mut VisualTestContext, file: &std::path::Path) {
    let file: &'static str = format!("files-row-{}", file.display()).leak();
    let deadline = Instant::now() + Duration::from_secs(30);
    while dock.debug_bounds(file).is_none() {
        assert!(Instant::now() < deadline, "the tree never shows {file}");
        std::thread::sleep(Duration::from_millis(5));
        rig.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_files_of_a_workspace_without_a_folder_follow_its_terminal(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(the_files_of_a_workspace_without_a_folder_follow_its_terminal) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    let ws = rig.workspace("alpha");
    let first = tempfile::tempdir().expect("a folder");
    let second = tempfile::tempdir().expect("another folder");
    std::fs::create_dir(first.path().join("one")).expect("a subfolder");
    std::fs::create_dir(second.path().join("two")).expect("a subfolder");
    let terminal = rig.terminal("a");
    let enter = |rig: &mut Rig<'_>, folder: &std::path::Path| {
        let folder = folder.display().to_string();
        rig.act(|_, _, cx| {
            terminal.update(cx, |view, cx| {
                view.terminal.reported_cwd = Some(folder);
                cx.notify();
            });
            cx.notify();
        });
    };
    rig.act(|app, _, _| app.workspaces[ws].cwd.clear());
    enter(&mut rig, first.path());
    let mut dock = detach(&mut rig);
    dock.update(|window, cx| {
        rig.app
            .update(cx, |app, cx| app.open_diff_file_picker(window, cx));
    });
    wait_for_the_files_of(&mut rig, &mut dock, &first.path().join("one"));
    enter(&mut rig, second.path());
    wait_for_the_files_of(&mut rig, &mut dock, &second.path().join("two"));
}

fn press(cx: &mut VisualTestContext, selector: &'static str, button: gpui::MouseButton) {
    let position = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_mouse_down(position, button, gpui::Modifiers::default());
    cx.simulate_mouse_up(position, button, gpui::Modifiers::default());
    cx.run_until_parked();
}

fn open_a_tab_menu(dock: &mut VisualTestContext) {
    press(dock, "diff-dock-tab-0", gpui::MouseButton::Right);
}

fn detach_an_unsaved_file(rig: &mut Rig<'_>) -> VisualTestContext {
    rig.act(|app, window, cx| {
        app.sync_diff_dock_session(cx);
        let view =
            cx.new(|cx| CodeView::ready_for_test("/repo/dirty.rs".into(), "fn main() {}\n", cx));
        view.update(cx, |view, cx| {
            view.replace_text_in_range(None, "edited ", window, cx);
        });
        app.diff_dock.diff_tabs.push(DiffDockTab::File(view));
        app.diff_dock.picked = true;
        app.toggle_diff_dock(cx);
    });
    detach(rig)
}

fn ask_about_the_file_from_the_dock(rig: &mut Rig<'_>, dock: &mut VisualTestContext) {
    press(dock, "diff-dock-tab-0", gpui::MouseButton::Left);
    rig.act(|app, _, cx| {
        app.request_close(
            crate::app::close_policy::CloseTarget::Workspace(0),
            None,
            cx,
        );
        assert!(app.unsaved_dialog.is_some());
    });
}

#[gpui::test]
fn a_dock_menu_opens_in_the_dock_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_dock_menu_opens_in_the_dock_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);
    let mut dock = detach(&mut rig);
    open_a_tab_menu(&mut dock);
    rig.act(|app, _, _| assert!(app.diff_dock.tab_menu.is_some()));
    assert!(dock.debug_bounds("diff-dock-tab-menu").is_some());
    assert!(rig.cx.debug_bounds("diff-dock-tab-menu").is_none());
}

#[gpui::test]
fn touching_the_other_window_closes_an_open_menu(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(touching_the_other_window_closes_an_open_menu) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_dock_with_a_file_tab(&mut rig);
    let mut dock = detach(&mut rig);
    open_a_tab_menu(&mut dock);
    rig.act(|app, _, _| assert!(app.diff_dock.tab_menu.is_some()));
    rig.cx.simulate_mouse_down(
        gpui::point(gpui::px(300.), gpui::px(300.)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    rig.cx.run_until_parked();
    rig.act(|app, _, _| assert!(app.diff_dock.tab_menu.is_none()));
}

#[gpui::test]
fn unsaved_files_are_asked_about_in_the_window_in_use(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(unsaved_files_are_asked_about_in_the_window_in_use) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach_an_unsaved_file(&mut rig);
    ask_about_the_file_from_the_dock(&mut rig, &mut dock);
    assert!(dock.debug_bounds("unsaved-dialog").is_some());
    assert!(rig.cx.debug_bounds("unsaved-dialog").is_none());

    rig.act(|app, _, cx| app.reattach_diff_dock(cx));
    assert!(rig.cx.debug_bounds("unsaved-dialog").is_some());
    rig.act(|app, window, _| assert!(app.unsaved_dialog_focus.is_focused(window)));
}

#[gpui::test]
fn quitting_brings_the_unsaved_question_to_the_main_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(quitting_brings_the_unsaved_question_to_the_main_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach_an_unsaved_file(&mut rig);
    ask_about_the_file_from_the_dock(&mut rig, &mut dock);
    rig.act(|app, _, cx| app.request_quit(cx));
    assert!(rig.cx.debug_bounds("unsaved-dialog").is_some());
    assert!(dock.debug_bounds("unsaved-dialog").is_none());
    rig.act(|app, window, _| assert!(app.unsaved_dialog_focus.is_focused(window)));
}

#[gpui::test]
fn dock_shortcuts_work_in_the_dock_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(dock_shortcuts_work_in_the_dock_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_second_tab(&mut rig);
    show_previous_tab(&mut rig);
    let mut dock = detach(&mut rig);
    dock.dispatch_action(crate::DiffNewFileTab);
    let first = rig.act(|app, _, _| {
        assert!(matches!(
            app.diff_dock.diff_tabs.as_slice(),
            [DiffDockTab::PendingFile]
        ));
        app.diff_dock.owner
    });

    dock.dispatch_action(NextTab);
    rig.act(|app, _, _| {
        assert_eq!(app.workspaces[0].active_tab_idx(), 1);
        assert_ne!(app.diff_dock.owner, first);
        assert_eq!(app.diff_dock.owner, app.active_session_id());
    });
    dock.dispatch_action(PreviousTab);
    rig.act(|app, _, _| assert_eq!(app.diff_dock.owner, first));

    dock.dispatch_action(crate::DiffNewFileTab);
    dock.dispatch_action(crate::DetachDiffDock);
    assert_eq!(window_count(&mut rig), 1, "focus stayed in the dock window");
}

#[gpui::test]
fn closing_a_pane_from_the_dock_window_is_ignored(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(closing_a_pane_from_the_dock_window_is_ignored) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    dock.dispatch_action(crate::ClosePane);
    dock.dispatch_action(crate::SplitVertically);
    rig.act(|app, _, _| assert_eq!(app.workspaces[0].collect_panes().len(), 1));
}

#[gpui::test]
fn the_font_size_keys_change_the_terminal_in_the_dock_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(the_font_size_keys_change_the_terminal_in_the_dock_window) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let beside = rig.terminal("a");
    let mut dock = detach(&mut rig);
    dock.dispatch_action(crate::DiffNewTerminalTab);
    dock.dispatch_action(crate::FontSizeIncrease);
    rig.act(|app, _, cx| {
        let [DiffDockTab::Terminal(terminal)] = app.diff_dock.diff_tabs.as_slice() else {
            panic!("the dock has one terminal");
        };
        assert!(terminal.read(cx).terminal.font_size_override.is_some());
        assert!(
            beside.read(cx).terminal.font_size_override.is_none(),
            "the pane in the main window keeps its size"
        );
    });
}

#[gpui::test]
fn an_active_dock_window_counts_as_paneflow_in_front(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(an_active_dock_window_counts_as_paneflow_in_front) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    crate::agents::notifications::forget_active_windows();
    rig.act(|app, _, cx| assert!(app.surfaces_of_viewed_tab(cx).is_empty()));
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    dock.update(|window, _| window.activate_window());
    dock.run_until_parked();
    let main = rig
        .cx
        .update(|window, _| window.window_handle().window_id());
    crate::agents::notifications::set_window_active(main, false);
    rig.act(|app, _, cx| assert!(!app.surfaces_of_viewed_tab(cx).is_empty()));
}

#[gpui::test]
fn keys_pressed_in_the_dock_window_run_there(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(keys_pressed_in_the_dock_window_run_there) {
        return;
    }
    let home = paneflow_home::paneflow_home().expect("a home");
    let (app, cx) = super::lua::mount(cx);
    let worker = crate::test_server::TestServer::start(&home);
    cx.update(|_, cx| app.update(cx, |app, _| app.start_lua_config_stream()));
    super::lua::pump_until(&app, cx, "the keymap", |app, _| {
        app.lua_config_reachable() && app.shortcut_for_action("open_file_finder").is_some()
    });
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.workspaces[0].cwd = home.display().to_string();
            app.detach_diff_dock(cx);
        });
    });
    cx.run_until_parked();
    let window = cx
        .update(|_, cx| app.read(cx).diff_dock.window)
        .expect("the dock has its own window");
    let mut dock = VisualTestContext::from_window(window.into(), cx);
    dock.simulate_keystrokes("secondary-shift-e");
    dock.simulate_keystrokes("secondary-p");
    super::lua::pump_until(&app, cx, "the file finder in the dock window", |app, _| {
        app.file_finder_shown_in(crate::OverlayHost::Dock)
    });
    cx.update(|_, cx| {
        let app = app.read(cx);
        assert_eq!(app.workspaces[0].collect_panes().len(), 1);
        assert!(
            app.toast_messages().is_empty(),
            "a key without effect in this window says nothing: {:?}",
            app.toast_messages()
        );
    });
    worker.stop();
}

fn open_file(rig: &mut Rig<'_>, name: &str) -> gpui::Entity<CodeView> {
    let path = std::path::PathBuf::from(name);
    rig.act(|app, _, cx| {
        let view = cx.new(|cx| CodeView::ready_for_test(path, "fn main() {}\n", cx));
        app.diff_dock
            .diff_tabs
            .push(DiffDockTab::File(view.clone()));
        let index = app.diff_dock.diff_tabs.len() - 1;
        app.select_diff_tab(index, cx);
        view
    })
}

fn has_focus(cx: &mut VisualTestContext, view: &gpui::Entity<CodeView>) -> bool {
    cx.update(|window, cx| {
        gpui::Focusable::focus_handle(view.read(cx), cx).contains_focused(window, cx)
    })
}

#[gpui::test]
fn a_file_opened_from_the_main_window_brings_the_dock_window_forward(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_file_opened_from_the_main_window_brings_the_dock_window_forward)
    {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    let view = open_file(&mut rig, "/repo/a.rs");
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    rig.act(|app, window, cx| app.open_diff_file_tab("/repo/a.rs".into(), window, cx));
    assert!(dock.update(|window, _| window.is_window_active()));
    assert!(has_focus(&mut dock, &view));
}

#[gpui::test]
fn an_agent_chosen_in_the_dock_window_is_focused_in_the_main_window(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(an_agent_chosen_in_the_dock_window_is_focused_in_the_main_window)
    {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let terminal = rig.terminal("a");
    let mut dock = detach(&mut rig);
    dock.update(|window, _| window.activate_window());
    rig.cx.update(|window, cx| window.blur(cx));
    dock.update(|window, cx| {
        let surface = terminal.read(cx).surface_id();
        rig.app
            .update(cx, |app, cx| app.focus_agent_surface(surface, window, cx));
    });
    dock.run_until_parked();
    rig.cx.update(|window, cx| {
        assert!(window.is_window_active());
        assert!(gpui::Focusable::focus_handle(terminal.read(cx), cx).contains_focused(window, cx));
    });
}

#[gpui::test]
fn the_dock_window_keeps_the_keyboard_when_the_tab_changes(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(the_dock_window_keeps_the_keyboard_when_the_tab_changes) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    open_second_tab(&mut rig);
    let mut dock = detach(&mut rig);
    let second = open_file(&mut rig, "/repo/second.rs");
    show_previous_tab(&mut rig);
    let first = open_file(&mut rig, "/repo/first.rs");
    dock.update(|window, cx| {
        rig.app
            .update(cx, |app, cx| app.focus_diff_tab(0, window, cx));
    });
    dock.run_until_parked();
    assert!(has_focus(&mut dock, &first));
    show_next_tab(&mut rig);
    dock.run_until_parked();
    assert!(has_focus(&mut dock, &second));
}

#[gpui::test]
fn a_new_dock_window_takes_keys_for_its_choices(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_new_dock_window_takes_keys_for_its_choices) {
        return;
    }
    let mut rig = Rig::mount_rendered(cx);
    rig.workspace("alpha");
    let mut dock = detach(&mut rig);
    dock.simulate_keystrokes("f");
    rig.act(|app, _, _| {
        assert!(matches!(
            app.diff_dock.diff_tabs.as_slice(),
            [DiffDockTab::PendingFile]
        ));
    });
}

#[gpui::test]
fn a_tab_only_visited_while_detached_is_not_saved_as_open(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(a_tab_only_visited_while_detached_is_not_saved_as_open) {
        return;
    }
    let mut rig = Rig::mount(cx);
    rig.workspace("alpha");
    open_second_tab(&mut rig);
    show_previous_tab(&mut rig);
    open_dock_with_a_file_tab(&mut rig);
    rig.act(|app, _, cx| app.mark_diff_dock_detached(cx));
    let saved_open = |rig: &mut Rig<'_>| {
        rig.act(|app, _, cx| {
            let owner = app.diff_dock.owner.expect("a shown tab");
            app.dock_session_for_tab(owner, "/repo", false, cx)
                .is_some_and(|session| session.open)
        })
    };
    assert!(saved_open(&mut rig));
    show_next_tab(&mut rig);
    assert!(!saved_open(&mut rig));
}
