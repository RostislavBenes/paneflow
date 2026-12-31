use gpui::{Focusable as _, TestAppContext};
use paneflow_config::schema::TerminalSurfaceProfile;
use serde_json::json;

use super::{Bench, PATIENCE, Rig, Window};
use crate::app::workspace_ops::SurfaceLaunch;
use crate::test_server::call;

type Place = (u64, u64);

impl Bench<'_> {
    fn two_windows(&mut self, independent: bool) -> Vec<Window> {
        let windows = vec![self.first_window(), self.another_window()];
        if independent {
            for window in &windows {
                self.act(window, |app, _| app.layout.sync.become_independent());
            }
        }
        call(
            &self.server().endpoint,
            "workspace.create",
            json!({"name": "beta", "cwd": self.folder.path()}),
            PATIENCE,
        );
        self.until(&windows, "both windows list both workspaces", |bench| {
            windows.iter().all(|window| {
                let listed = |app: &crate::PaneFlowApp| app.workspaces.len() == 2;
                bench.settled(window) && bench.rig.cx.read(|cx| listed(window.read(cx)))
            })
        });
        for window in &windows {
            self.act(window, |app, cx| app.select_workspace_through_model(0, cx));
        }
        self.everyone_catches_up(&windows, "start");
        windows
    }

    fn settled(&mut self, window: &Window) -> bool {
        self.rig
            .cx
            .read(|cx| window.read(cx).layout.sync.is_settled())
    }

    fn place_in(&mut self, window: &Window) -> Place {
        self.rig.cx.read(|cx| {
            let app = window.read(cx);
            let workspace = app.active_workspace().expect("a workspace");
            let tab = workspace.active_tab().id;
            (
                app.layout_workspace_id(workspace.id).expect("its id").0,
                app.layout_tab_id(tab).expect("its id").0,
            )
        })
    }

    fn place_at(&self, workspace: usize, tab: usize) -> Place {
        let state = self.layout_of_the_server().state;
        let workspace = &state.workspaces[workspace];
        (workspace.id.0, workspace.tabs[tab].id.0)
    }

    fn place_of_the_server(&self) -> Place {
        let state = self.layout_of_the_server().state;
        let workspace = &state.workspaces[state.active_workspace];
        (workspace.id.0, workspace.tabs[workspace.active_tab].id.0)
    }

    fn tabs_of(&self, workspace: usize) -> usize {
        self.layout_of_the_server().state.workspaces[workspace]
            .tabs
            .len()
    }

    fn everyone_catches_up(&mut self, windows: &[Window], name: &str) {
        for window in windows {
            let window = [window.clone()];
            self.until(&window, "the changes of the window are answered", |bench| {
                bench.settled(&window[0])
            });
        }
        let (_, tab) = self.place_at(0, 0);
        let op = json!({"op": "rename_tab", "tab": tab, "name": name});
        let endpoint = self.server().endpoint.clone();
        call(&endpoint, "layout.apply", json!({"ops": [op]}), PATIENCE);
        self.until(windows, "every window shows the new name", |bench| {
            windows.iter().all(|window| {
                bench.settled(window)
                    && bench
                        .rig
                        .cx
                        .read(|cx| window.read(cx).workspaces[0].tabs()[0].name() == Some(name))
            })
        });
    }

    fn open_a_tab_in(&mut self, window: &Window) {
        self.rig.cx.update(|gpui_window, cx| {
            window.update(cx, |app, cx| {
                let at = app.shown_workspace_idx().expect("a workspace");
                assert!(app.open_tab_with_surface(
                    at,
                    TerminalSurfaceProfile::Normal,
                    SurfaceLaunch::default(),
                    gpui_window,
                    cx,
                ));
            });
        });
        self.rig.cx.run_until_parked();
    }

    fn shows_a_pane(&mut self, window: &Window) -> bool {
        self.rig.cx.read(|cx| {
            let workspace = window.read(cx).active_workspace();
            workspace.is_some_and(|workspace| workspace.active_tab().has_panes())
        })
    }
}

#[gpui::test]
fn windows_without_their_own_selection_show_the_same_place(cx: &mut TestAppContext) {
    if super::super::ran_in_its_own_home(windows_without_their_own_selection_show_the_same_place) {
        return;
    }
    let mut bench = Bench::open(cx);
    let windows = bench.two_windows(false);
    bench.act(&windows[0], |app, cx| {
        app.select_workspace_through_model(1, cx)
    });
    let beta = bench.place_at(1, 0);
    bench.until(&windows, "both windows show the other workspace", |bench| {
        windows.iter().all(|window| bench.place_in(window) == beta)
    });
    bench.close(windows);
}

#[gpui::test]
fn independent_windows_each_keep_the_workspace_and_the_tab_they_show(cx: &mut TestAppContext) {
    if super::super::ran_in_its_own_home(
        independent_windows_each_keep_the_workspace_and_the_tab_they_show,
    ) {
        return;
    }
    let mut bench = Bench::open(cx);
    let windows = bench.two_windows(true);
    let (first, second) = (windows[0].clone(), windows[1].clone());
    let (alpha, beta) = (bench.place_at(0, 0), bench.place_at(1, 0));
    assert_eq!(bench.place_in(&first), alpha);

    bench.act(&first, |app, cx| app.select_workspace_through_model(1, cx));
    bench.everyone_catches_up(&windows, "first went to beta");
    assert_eq!(bench.place_in(&first), beta);
    assert_eq!(bench.place_in(&second), alpha);
    assert_eq!(bench.place_of_the_server(), beta);

    bench.act(&second, |app, cx| app.select_workspace_through_model(1, cx));
    bench.everyone_catches_up(&windows, "second followed to beta");
    assert_eq!(bench.place_in(&second), beta);

    for window in &windows {
        bench.act(window, |app, cx| app.select_workspace_through_model(0, cx));
    }
    bench.everyone_catches_up(&windows, "both are back in alpha");
    bench.open_a_tab_in(&second);
    bench.until(&windows, "the server has the new tab", |bench| {
        bench.tabs_of(0) == 2
    });
    bench.everyone_catches_up(&windows, "second opened a tab");
    let opened = bench.place_at(0, 1);
    assert_eq!(bench.place_in(&second), opened);
    assert!(bench.shows_a_pane(&second));
    assert_eq!(bench.place_in(&first), alpha);

    bench.act(&first, |app, cx| app.select_tab_through_model(0, 1, cx));
    bench.act(&second, |app, cx| app.select_tab_through_model(0, 0, cx));
    bench.everyone_catches_up(&windows, "the windows swapped their tabs");
    assert_eq!(bench.place_in(&first), opened);
    assert_eq!(bench.place_in(&second), alpha);

    call(
        &bench.server().endpoint.clone(),
        "layout.apply",
        json!({"ops": [{"op": "close_tab", "tab": opened.1}]}),
        PATIENCE,
    );
    bench.everyone_catches_up(&windows, "the tab of first is closed");
    assert_eq!(bench.place_in(&first), alpha);
    bench.close(windows);
}

#[gpui::test]
fn a_workspace_an_independent_window_creates_shows_only_there(cx: &mut TestAppContext) {
    if super::super::ran_in_its_own_home(a_workspace_an_independent_window_creates_shows_only_there)
    {
        return;
    }
    let mut bench = Bench::open(cx);
    let windows = bench.two_windows(true);
    let alpha = bench.place_at(0, 0);
    let folder = tempfile::tempdir().expect("a folder");
    let opened = folder.path().to_path_buf();
    bench.act(&windows[1], |app, cx| {
        app.open_workspace_folders(&[opened], cx)
    });
    bench.until(&windows, "the server has the new workspace", |bench| {
        bench.layout_of_the_server().state.workspaces.len() == 3
    });
    bench.everyone_catches_up(&windows, "second created a workspace");
    let created = bench.place_at(2, 0);
    assert_eq!(bench.place_in(&windows[1]), created);
    assert_eq!(bench.place_in(&windows[0]), alpha);
    bench.close(windows);
}

#[gpui::test]
fn a_template_an_independent_window_launches_replaces_its_own_tab(cx: &mut TestAppContext) {
    if super::super::ran_in_its_own_home(
        a_template_an_independent_window_launches_replaces_its_own_tab,
    ) {
        return;
    }
    let mut bench = Bench::open(cx);
    let windows = bench.two_windows(true);
    let (first, second) = (windows[0].clone(), windows[1].clone());
    let alpha = bench.place_at(0, 0);
    bench.open_a_tab_in(&second);
    bench.until(&windows, "the server has the new tab", |bench| {
        bench.tabs_of(0) == 2
    });
    bench.everyone_catches_up(&windows, "second opened a tab");
    let opened = bench.place_at(0, 1);
    assert_eq!(bench.place_of_the_server(), opened);
    assert_eq!(bench.place_in(&first), alpha);

    bench.act(&first, |app, cx| {
        let workspace = app.workspaces[0].id;
        let terminal = gpui::AppContext::new(cx, |cx| {
            crate::terminal::TerminalView::with_cwd(workspace, None, None, cx)
        });
        let pane = app.create_pane(terminal, workspace, cx);
        let tree = crate::layout::LayoutTree::Leaf(pane.clone());
        app.launch_template_through_model(0, &tree, Some(&pane), None, cx)
            .expect("the template starts");
    });
    let old = alpha.1;
    bench.until(&windows, "the template replaced a tab", |bench| {
        let state = bench.layout_of_the_server().state;
        let tabs = &state.workspaces[0].tabs;
        tabs.len() == 2 && tabs.iter().any(|tab| ![old, opened.1].contains(&tab.id.0))
    });
    bench.everyone_catches_up(&windows, "first launched a template");
    let replacement = bench.place_at(0, 0);
    assert_ne!(replacement, alpha);
    assert_eq!(bench.place_at(0, 1), opened);
    assert_eq!(bench.place_in(&first), replacement);
    assert_eq!(bench.place_in(&second), opened);
    bench.close(windows);
}

#[gpui::test]
fn a_shortcut_the_server_runs_moves_only_the_independent_window_it_was_typed_in(
    cx: &mut TestAppContext,
) {
    if super::super::ran_in_its_own_home(
        a_shortcut_the_server_runs_moves_only_the_independent_window_it_was_typed_in,
    ) {
        return;
    }
    let mut bench = Bench::open_in(Rig::mount_rendered(cx));
    let windows = bench.two_windows(true);
    let (drawn, other) = (windows[0].clone(), windows[1].clone());
    bench.attached(&windows);
    let alpha = bench.place_at(0, 0);
    bench.rig.act(|app, _, _| app.start_lua_config_stream());
    bench.until(&windows, "the window knows the shortcuts", |bench| {
        bench.rig.act(|app, _, cx| {
            app.process_lua_config_frames(cx);
            app.lua_config_reachable()
        })
    });
    let view = bench.view_in(&drawn).expect("the terminal");
    bench.rig.cx.update(|window, cx| {
        window.activate_window();
        view.read(cx).focus_handle(cx).focus(window, cx);
    });
    bench.rig.act(|_, window, _| window.refresh());

    let mac = cfg!(target_os = "macos");
    let (new_tab, next_tab) = if mac {
        ("cmd-alt-t", "cmd-]")
    } else {
        ("ctrl-alt-t", "ctrl-]")
    };
    bench.rig.cx.simulate_keystrokes(new_tab);
    bench.until(&windows, "the window shows the tab it opened", |bench| {
        bench
            .rig
            .act(|app, _, cx| app.process_lua_config_frames(cx));
        bench.tabs_of(0) == 2 && bench.place_in(&drawn) == bench.place_at(0, 1)
    });
    bench.everyone_catches_up(&windows, "the window opened a tab");
    let opened = bench.place_at(0, 1);
    assert_eq!(bench.place_in(&drawn), opened);
    assert!(bench.shows_a_pane(&drawn));
    assert_eq!(bench.place_in(&other), alpha);

    bench.until(&windows, "the new terminal has the focus", |bench| {
        bench.rig.act(|app, window, cx| {
            app.process_lua_config_frames(cx);
            window.refresh();
            let tab = app.active_workspace().expect("a workspace").active_tab();
            tab.focused_pane(window, cx).is_some()
        })
    });
    bench.rig.cx.simulate_keystrokes(next_tab);
    bench.until(&windows, "the window is back in its first tab", |bench| {
        bench
            .rig
            .act(|app, _, cx| app.process_lua_config_frames(cx));
        bench.place_in(&drawn) == alpha
    });
    bench.close(windows);
}

#[gpui::test]
fn a_window_that_becomes_independent_stays_where_it_is(cx: &mut TestAppContext) {
    if super::super::ran_in_its_own_home(a_window_that_becomes_independent_stays_where_it_is) {
        return;
    }
    let mut bench = Bench::open(cx);
    let windows = bench.two_windows(false);
    let (first, second) = (windows[0].clone(), windows[1].clone());
    let (alpha, beta) = (bench.place_at(0, 0), bench.place_at(1, 0));
    bench.act(&first, |app, cx| app.select_workspace_through_model(1, cx));
    bench.everyone_catches_up(&windows, "both windows are in beta");
    assert_eq!(bench.place_in(&first), beta);

    bench.act(&first, |app, _| app.layout.sync.become_independent());
    bench.act(&second, |app, cx| app.select_workspace_through_model(0, cx));
    bench.everyone_catches_up(&windows, "second went to alpha");
    assert_eq!(bench.place_in(&first), beta);
    assert_eq!(bench.place_in(&second), alpha);
    bench.close(windows);
}
