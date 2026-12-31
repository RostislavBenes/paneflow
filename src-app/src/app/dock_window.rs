use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Styled, Window, WindowBounds, WindowHandle, WindowOptions,
    div, prelude::FluentBuilder, px, size,
};

use crate::window_chrome::csd;
use crate::{OverlayHost, PaneFlowApp};

pub(crate) const DOCK_WINDOW_TITLE: &str = "Paneflow – Changes";
const EMPTY_DOCK: &str = "Open a workspace to see its changes.";
const DOCK_WINDOW_WIDTH: f32 = 900.;
const DOCK_WINDOW_HEIGHT: f32 = 800.;
const DOCK_WINDOW_MIN_WIDTH: f32 = 480.;
const DOCK_WINDOW_MIN_HEIGHT: f32 = 320.;

pub(crate) struct DockWindow {
    app: Entity<PaneFlowApp>,
    moving: bool,
    #[cfg(target_os = "macos")]
    appearance: crate::window_chrome::system_blur::AppliedAppearance,
}

impl DockWindow {
    fn new(app: Entity<PaneFlowApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();
        cx.observe_window_bounds(window, |_, _, cx| cx.notify())
            .detach();
        let closing = app.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = closing.update(cx, |app, cx| {
                app.diff_dock.window = None;
                app.mark_diff_dock_attached(cx);
            });
            true
        });
        Self {
            app,
            moving: false,
            #[cfg(target_os = "macos")]
            appearance: Default::default(),
        }
    }

    fn touch(&self, cx: &mut Context<Self>) {
        self.app
            .update(cx, |app, cx| app.touch_window(OverlayHost::Dock, cx));
    }

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ui = crate::theme::active_palette();
        let height = crate::app::constants::title_bar_height(window.rem_size());
        let supported = window.window_controls();
        let app = self.app.downgrade();
        let controls = crate::window_chrome::title_bar::TitleBar::renders_window_controls(window)
            .then(|| {
                csd::render_button_group(
                    "dock-window",
                    window.is_maximized(),
                    height,
                    gpui::Corners::default(),
                    &supported,
                    move |_, cx| {
                        let _ = app.update(cx, |app, cx| app.reattach_diff_dock(cx));
                    },
                )
            })
            .flatten();
        div()
            .id("dock-window-title-bar")
            .flex_none()
            .w_full()
            .h(height)
            .flex()
            .flex_row()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                    this.moving = event.click_count == 1;
                    if event.click_count == 2 {
                        window.zoom_window();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.moving = false),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.moving = false))
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if std::mem::take(&mut this.moving) {
                    window.start_window_move();
                }
            }))
            .when(supported.window_menu, |bar| {
                bar.on_mouse_down(MouseButton::Right, |event, window, _| {
                    window.show_window_menu(event.position);
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(
                        crate::window_chrome::title_bar::traffic_lights_extent(window)
                            .unwrap_or(px(12.)),
                    )
                    .text_size(px(12.))
                    .text_color(ui.text_muted_color)
                    .truncate()
                    .child("Changes"),
            )
            .children(controls)
            .into_any_element()
    }
}

impl Render for DockWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title_bar = self.render_title_bar(window, cx);
        let ui = crate::theme::active_palette();
        let (dock, overlays, backdrop) = self.app.update(cx, |app, cx| {
            (
                app.render_detached_diff_dock(window, cx),
                app.render_shared_overlays(OverlayHost::Dock, ui, window, cx),
                crate::window_chrome::frame_backdrop(&app.cached_config, window),
            )
        });
        #[cfg(target_os = "macos")]
        self.appearance.sync(window, backdrop);
        let shell_color = if window.is_window_active() {
            ui.title_bar_color
        } else {
            ui.title_bar_inactive_color
        };
        let content = div()
            .font_family("Geist")
            .size_full()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.touch(cx)))
            .capture_key_down(cx.listener(|this, _, _, cx| this.touch(cx)))
            .capture_any_mouse_up(|_, _, cx| {
                if cx.has_active_drag() {
                    cx.defer(|cx| cx.refresh_windows());
                }
            })
            .child(title_bar)
            .child(div().flex_1().min_h_0().w_full().child(dock))
            .children(overlays);
        csd::client_side_window_shell(
            content,
            window,
            crate::app::constants::cockpit_shell_background(shell_color, backdrop),
            ui.divider_color,
        )
    }
}

fn open_dock_window(
    app: Entity<PaneFlowApp>,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<DockWindow>> {
    let config = app.read(cx).cached_config.clone();
    let bounds = Bounds::centered(
        None,
        size(px(DOCK_WINDOW_WIDTH), px(DOCK_WINDOW_HEIGHT)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(DOCK_WINDOW_MIN_WIDTH), px(DOCK_WINDOW_MIN_HEIGHT))),
        window_decorations: Some(crate::launch::window_decorations(&config)),
        titlebar: Some(crate::launch::window_titlebar(DOCK_WINDOW_TITLE)),
        window_background: crate::app::constants::initial_window_background(&config),
        app_id: Some("paneflow".into()),
        icon: crate::app_icon::window_icon(config.resolved_app_icon()),
        ..crate::frame_policy::paced_window_options()
    };
    cx.open_window(options, |window, cx| {
        crate::launch::dress_window(window, &config, cx);
        cx.new(|cx| DockWindow::new(app, window, cx))
    })
}

impl PaneFlowApp {
    pub(crate) fn detach_diff_dock(&mut self, cx: &mut Context<Self>) {
        if self.diff_dock.detached {
            self.raise_dock_window(cx);
            return;
        }
        if self.remote_hosts.active() {
            self.remote_hosts.notice(true);
            cx.notify();
            return;
        }
        if self.active_workspace().is_none() {
            return;
        }
        self.mark_diff_dock_detached(cx);
        let app = cx.entity();
        cx.defer(move |cx| {
            let state = &app.read(cx).diff_dock;
            if !state.detached || state.window.is_some() {
                return;
            }
            let opened = open_dock_window(app.clone(), cx);
            app.update(cx, |this, cx| match opened {
                Ok(window) => {
                    this.diff_dock.window = Some(window);
                    let app = cx.entity();
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| {
                            app.update(cx, |app, cx| {
                                app.focus_diff_tab(app.diff_dock.diff_active_tab, window, cx);
                            });
                        });
                    });
                }
                Err(error) => {
                    this.mark_diff_dock_attached(cx);
                    this.show_toast(format!("Could not open the Changes window: {error}"), cx);
                }
            });
        });
    }

    pub(crate) fn move_diff_dock(&mut self, cx: &mut Context<Self>) {
        if self.diff_dock.detached {
            self.reattach_diff_dock(cx);
        } else {
            self.detach_diff_dock(cx);
        }
    }

    pub(crate) fn handle_detach_diff_dock(
        &mut self,
        _: &crate::DetachDiffDock,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_diff_dock(cx);
    }

    pub(crate) fn reattach_diff_dock(&mut self, cx: &mut Context<Self>) {
        self.mark_diff_dock_attached(cx);
        self.close_dock_window(cx);
    }

    pub(crate) fn close_dock_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.diff_dock.window.take() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    pub(crate) fn raise_dock_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.diff_dock.window {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    fn render_detached_diff_dock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_files_sidebar_session(cx);
        let ui = crate::theme::active_palette();
        if !self.diff_dock.detached
            || !self.diff_dock_visible()
            || self.active_workspace().is_none()
        {
            return div()
                .debug_selector(|| "dock-window-empty".into())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(ui.text_muted_color)
                .child(EMPTY_DOCK)
                .into_any_element();
        }
        self.settle_diff_dock_picker_focus(window, cx);
        let files_progress = self.rendered_files_sidebar_progress(window, cx);
        self.diff_dock.title_bar_zone_left = None;
        self.diff_dock.header_trailing_inset = 0.;
        self.diff_dock.toolbar_clearance = 0.;
        let frame = csd::client_content_frame(csd::decorations(window));
        let width = f32::from(window.viewport_size().width - frame.left - frame.right);
        let panel = self.render_diff_dock_panel(
            width,
            width,
            files_progress,
            crate::layout::CardFrame::Flush(gpui::Edges::all(true)),
            ui,
            window,
            cx,
        );
        Self::dock_pointer_events(div().size_full().flex().flex_row(), cx)
            .child(panel)
            .into_any_element()
    }
}
