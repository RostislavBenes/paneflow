use gpui::{Context, Focusable, Window};
use paneflow_layout::Step;

use crate::pane_group::PaneEvent;
use crate::{ClosePaneTab, NewPaneTab, NextPaneTab, PaneFlowApp, PreviousPaneTab};

impl PaneFlowApp {
    pub(crate) fn handle_new_pane_tab(
        &mut self,
        _: &NewPaneTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.pane_in_use(window, cx) {
            pane.update(cx, |_, cx| cx.emit(PaneEvent::NewTab));
        }
    }

    pub(crate) fn handle_close_pane_tab(
        &mut self,
        _: &ClosePaneTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.pane_in_use(window, cx) {
            pane.update(cx, |pane, cx| {
                pane.close_surface(pane.active_surface_idx(), cx)
            });
        }
    }

    pub(crate) fn handle_next_pane_tab(
        &mut self,
        _: &NextPaneTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_pane_tabs(Step::Next, window, cx);
    }

    pub(crate) fn handle_previous_pane_tab(
        &mut self,
        _: &PreviousPaneTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_pane_tabs(Step::Previous, window, cx);
    }

    fn cycle_pane_tabs(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane_in_use(window, cx) else {
            return;
        };
        let count = pane.read(cx).surfaces().count();
        if count < 2 {
            return;
        }
        let by = match step {
            Step::Next => 1,
            Step::Previous => count - 1,
        };
        pane.update(cx, |pane, cx| {
            pane.activate_surface((pane.active_surface_idx() + by) % count, cx);
        });
        pane.read(cx).focus_handle(cx).focus(window, cx);
        self.user_moved_focus |= crate::keybindings::a_user_acts();
    }
}
