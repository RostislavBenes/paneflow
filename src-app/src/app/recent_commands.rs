use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseMoveEvent, ParentElement, Pixels, Point, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled, UniformListScrollHandle, WeakEntity,
    Window, deferred, div, prelude::FluentBuilder, px, svg, uniform_list,
};
use paneflow_api::methods::recent_commands::{
    CommandOutcome, RecentCommand, RecentCommandsParams, RecentCommandsResult,
};

use crate::PaneFlowApp;
use crate::app::agent_send::{AgentTarget, NO_AGENT, joined_ends, shortened, terminal_prompt};
use crate::terminal::{FoundOutput, TerminalEvent, TerminalView};
use crate::theme::ColorPalette;
use crate::ui_primitives::AccessibleControlExt as _;
use crate::ui_primitives::compact_pick::{
    self, FIELD_MARGIN, GLYPH_SIZE, LIST_PADDING, PAGE, ROW_HEIGHT, ROW_INSET, ROW_RADIUS,
};
use crate::ui_primitives::filter_field;
use crate::ui_primitives::interface_style::with_rounded_shape;
use crate::ui_primitives::quick_pick;
use crate::widgets::text_input::TextInputCopy;

const PANEL_WIDTH: f32 = 680.;
const TOP_MARGIN: f32 = 96.;
const MARGIN: f32 = 12.;
const MAX_ROWS: usize = 14;
const DETAIL_SIZE: f32 = 12.;
const FOLDER_WIDTH: f32 = 180.;
const DURATION_WIDTH: f32 = 44.;
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
const REFRESH_EVERY: Duration = Duration::from_secs(1);
const LINE_BREAK: &str = " \u{21b5} ";
const METHOD: &str = "session.recent_commands";
const LOADING: &str = "Loading commands\u{2026}";
const NO_COMMANDS: &str = "The shell in this terminal has not reported a command yet.";
const NO_MATCHES: &str = "No matching commands.";
const NO_ERRORS: &str = "No failed commands.";
const UNREAD: &str = "The commands could not be read.";
const GONE: &str = "This command is no longer in the terminal.";
const NO_OUTPUT: &str = "This command has no output.";
const BUSY: &str = "A command is still running in this terminal.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandAct {
    Jump,
    CopyOutput,
    CopyCommand,
    Insert,
    Send(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    index: usize,
    label: String,
    highlights: Vec<Range<usize>>,
}

enum Listing {
    Loading,
    Ready(Rc<RecentCommandsResult>),
    Failed,
}

pub(crate) struct RecentCommandsState {
    terminal: WeakEntity<TerminalView>,
    listing: Listing,
    rows: Rc<Vec<Row>>,
    query: String,
    only_errors: bool,
    selected: usize,
    sending: Option<(RecentCommand, Vec<AgentTarget>)>,
    generation: u64,
    return_focus: crate::FocusReturn,
    scroll: UniformListScrollHandle,
    pointer: Point<Pixels>,
}

impl RecentCommandsState {
    fn list(&self) -> Option<&Rc<RecentCommandsResult>> {
        match &self.listing {
            Listing::Ready(list) => Some(list),
            Listing::Loading | Listing::Failed => None,
        }
    }

    fn command(&self, row: usize) -> Option<&RecentCommand> {
        self.list()?.commands.get(self.rows.get(row)?.index)
    }

    fn is_busy(&self) -> bool {
        self.list()
            .and_then(|list| list.commands.first())
            .is_some_and(|command| command.outcome == CommandOutcome::Running)
    }

    fn choices(&self) -> usize {
        match &self.sending {
            Some((_, agents)) => agents.len(),
            None => self.rows.len(),
        }
    }

    fn arrange(&mut self, kept: Option<u64>) {
        let Some(list) = self.list() else {
            return;
        };
        let rows = matching_rows(&list.commands, &self.query, self.only_errors);
        let selected = kept.and_then(|kept| {
            rows.iter()
                .position(|row| list.commands[row.index].id == kept)
        });
        self.selected = selected.unwrap_or(self.selected.min(rows.len().saturating_sub(1)));
        self.rows = Rc::new(rows);
    }

    fn status(&self) -> Option<&'static str> {
        match &self.listing {
            _ if self.sending.is_some() => None,
            Listing::Loading => Some(LOADING),
            Listing::Failed => Some(UNREAD),
            Listing::Ready(list) if list.commands.is_empty() => Some(NO_COMMANDS),
            Listing::Ready(_) if !self.rows.is_empty() => None,
            Listing::Ready(_) if self.query.trim().is_empty() => Some(NO_ERRORS),
            Listing::Ready(_) => Some(NO_MATCHES),
        }
    }
}

fn one_line(command: &RecentCommand) -> String {
    let mut label = command
        .command
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(LINE_BREAK);
    if command.cut {
        label.push('\u{2026}');
    }
    label
}

fn matching_rows(commands: &[RecentCommand], query: &str, only_errors: bool) -> Vec<Row> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    commands
        .iter()
        .enumerate()
        .filter(|(_, command)| !only_errors || command.outcome == CommandOutcome::Failed)
        .filter_map(|(index, command)| {
            let label = one_line(command);
            let searched = label.to_ascii_lowercase();
            let mut found = words
                .iter()
                .map(|word| {
                    searched
                        .find(word.as_str())
                        .map(|start| start..start + word.len())
                })
                .collect::<Option<Vec<_>>>()?;
            found.sort_by_key(|range| range.start);
            let mut highlights: Vec<Range<usize>> = Vec::new();
            for range in found {
                match highlights.last_mut() {
                    Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                    _ => highlights.push(range),
                }
            }
            Some(Row {
                index,
                label,
                highlights,
            })
        })
        .collect()
}

fn lasted(command: &RecentCommand) -> String {
    let duration = Duration::from_millis(command.duration_ms);
    if duration < Duration::from_secs(1) {
        "<1s".to_owned()
    } else {
        paneflow_host::duration_text(duration)
    }
}

fn ended_as(command: &RecentCommand) -> Option<String> {
    match command.outcome {
        CommandOutcome::Running => Some("running".to_owned()),
        CommandOutcome::Interrupted => Some("interrupted".to_owned()),
        CommandOutcome::Failed => command.exit_code.map(|code| format!("exit {code}")),
        CommandOutcome::Succeeded | CommandOutcome::Unknown => None,
    }
}

fn started_at(command: &RecentCommand, zone: &jiff::tz::TimeZone, now: jiff::Timestamp) -> String {
    let Some(at) = i64::try_from(command.started_at_ms)
        .ok()
        .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
    else {
        return String::new();
    };
    let local = zone.to_datetime(at);
    let format = if local.date() == zone.to_datetime(now).date() {
        "%H:%M"
    } else {
        "%b %-d, %H:%M"
    };
    local.strftime(format).to_string()
}

fn other_folder(command: &RecentCommand, current: Option<&str>) -> Option<String> {
    let folder = command.cwd.as_deref()?;
    (Some(folder) != current).then(|| {
        crate::settings::tabs::space_accounts::home_relative(
            std::path::Path::new(folder),
            dirs::home_dir().as_deref(),
        )
    })
}

fn outcome_glyph(outcome: CommandOutcome, ui: &ColorPalette) -> (&'static str, gpui::Hsla) {
    match outcome {
        CommandOutcome::Running => ("icons/player-play.svg", ui.accent_color),
        CommandOutcome::Succeeded => ("icons/check.svg", ui.added_color),
        CommandOutcome::Failed => ("icons/close.svg", ui.danger_color),
        CommandOutcome::Interrupted => ("icons/player-stop.svg", ui.text_muted_color),
        CommandOutcome::Unknown => ("icons/circle-minus.svg", ui.text_muted_color),
    }
}

fn read_commands(session: &str, id: Option<u64>) -> Option<RecentCommandsResult> {
    let endpoint = crate::control_link::current_endpoint()?;
    let params = serde_json::to_value(RecentCommandsParams {
        session: session.to_owned(),
        id,
    })
    .ok()?;
    match crate::control_link::request(&endpoint, METHOD, params, REQUEST_DEADLINE) {
        Ok(reply) => serde_json::from_value(reply).ok(),
        Err(error) => {
            log::warn!("paneflow: the recent commands could not be read: {error}");
            None
        }
    }
}

impl PaneFlowApp {
    pub(crate) fn request_recent_commands(
        &mut self,
        terminal: &Entity<TerminalView>,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let host = cx.weak_entity();
        let terminal = terminal.clone();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = host.update(cx, |app, cx| {
                    app.open_recent_commands(&terminal, window, cx);
                });
            });
        });
    }

    pub(crate) fn open_recent_commands(
        &mut self,
        terminal: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_surfaces();
        self.recent_commands_generation += 1;
        let generation = self.recent_commands_generation;
        self.recent_commands = Some(RecentCommandsState {
            terminal: terminal.downgrade(),
            listing: Listing::Loading,
            rows: Rc::default(),
            query: String::new(),
            only_errors: false,
            selected: 0,
            sending: None,
            generation,
            return_focus: crate::FocusReturn::capture(window, cx),
            scroll: UniformListScrollHandle::new(),
            pointer: window.mouse_position(),
        });
        self.recent_commands_input.update(cx, |input, cx| {
            input.clear(cx);
            input.settle_caret_trail();
        });
        self.focus_recent_commands(window, cx);
        let session = terminal.read(cx).terminal.session_id.to_string();
        cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                loop {
                    let session = session.clone();
                    let list = cx
                        .background_executor()
                        .spawn(async move { read_commands(&session, None) })
                        .await;
                    let goes_on =
                        this.update(cx, |app, cx| app.recent_commands_read(generation, list, cx));
                    if !matches!(goes_on, Ok(true)) {
                        return;
                    }
                    cx.background_executor().timer(REFRESH_EVERY).await;
                }
            },
        )
        .detach();
        cx.notify();
    }

    pub(crate) fn recent_commands_read(
        &mut self,
        generation: u64,
        list: Option<RecentCommandsResult>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self
            .recent_commands
            .as_mut()
            .filter(|state| state.generation == generation)
        else {
            return false;
        };
        let goes_on = list.is_some();
        match list {
            Some(list) => {
                let kept = state.command(state.selected).map(|command| command.id);
                state.listing = Listing::Ready(Rc::new(list));
                state.arrange(kept);
            }
            None => {
                state.listing = Listing::Failed;
                state.rows = Rc::default();
            }
        }
        cx.notify();
        goes_on
    }

    fn focus_recent_commands(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.recent_commands_input.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    }

    pub(crate) fn recent_commands_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(state) = self
            .recent_commands
            .as_mut()
            .filter(|state| state.query != query)
        else {
            return;
        };
        state.query = query;
        state.sending = None;
        state.arrange(None);
        state.selected = 0;
        state.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn toggle_failed_commands(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.recent_commands.as_mut() {
            let kept = state.command(state.selected).map(|command| command.id);
            state.only_errors = !state.only_errors;
            state.arrange(kept);
            state
                .scroll
                .scroll_to_item(state.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub(crate) fn dismiss_recent_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.recent_commands.take() else {
            return;
        };
        self.recent_commands_input
            .update(cx, |input, cx| input.clear(cx));
        self.return_focus(&state.return_focus, window, cx);
        cx.notify();
    }

    fn select_recent_command(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(state) = self.recent_commands.as_mut() {
            state.selected = row;
            state.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn point_at_recent_command(
        &mut self,
        row: usize,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.recent_commands.as_mut() else {
            return;
        };
        let moved = std::mem::replace(&mut state.pointer, pointer) != pointer;
        if moved && state.selected != row {
            self.select_recent_command(row, cx);
        }
    }

    pub(crate) fn handle_recent_commands_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.recent_commands.as_ref() else {
            return;
        };
        let selected = state.selected;
        let last = state.choices().saturating_sub(1);
        let is_sending = state.sending.is_some();
        let secondary = event.keystroke.modifiers.secondary(cx);
        match event.keystroke.key.as_str() {
            "escape" if is_sending => self.stop_choosing_an_agent(cx),
            "escape" => self.dismiss_recent_commands(window, cx),
            "enter" if secondary && !is_sending => self.insert_recent_command(window, cx),
            "enter" => self.activate_recent_command(selected, window, cx),
            "s" if secondary && !is_sending => self.send_recent_command(window, cx),
            "tab" if !is_sending => self.toggle_failed_commands(cx),
            "up" => self.select_recent_command(selected.saturating_sub(1), cx),
            "down" => self.select_recent_command((selected + 1).min(last), cx),
            "pageup" => self.select_recent_command(selected.saturating_sub(PAGE), cx),
            "pagedown" => self.select_recent_command((selected + PAGE).min(last), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy_recent_command(
        &mut self,
        _: &TextInputCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recent_commands_input.read(cx).has_selection() {
            return;
        }
        cx.stop_propagation();
        let Some(command) = self.selected_recent_command() else {
            return;
        };
        let act = if command.shown {
            CommandAct::CopyOutput
        } else {
            CommandAct::CopyCommand
        };
        self.act_on_recent_command(&command, act, window, cx);
    }

    fn selected_recent_command(&self) -> Option<RecentCommand> {
        let state = self.recent_commands.as_ref()?;
        if state.sending.is_some() {
            return None;
        }
        state.command(state.selected).cloned()
    }

    fn stop_choosing_an_agent(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.recent_commands.as_mut() {
            let sent = state.sending.take().map(|(command, _)| command.id);
            state.selected = (0..state.rows.len())
                .find(|row| state.command(*row).map(|command| command.id) == sent)
                .unwrap_or(0);
            cx.notify();
        }
    }

    fn activate_recent_command(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.recent_commands.as_ref() else {
            return;
        };
        if let Some((command, agents)) = &state.sending {
            if let Some(agent) = agents.get(row) {
                let (command, act) = (command.clone(), CommandAct::Send(agent.surface_id));
                self.act_on_recent_command(&command, act, window, cx);
            }
            return;
        }
        let Some(command) = state.command(row).cloned() else {
            return;
        };
        if command.shown {
            self.act_on_recent_command(&command, CommandAct::Jump, window, cx);
        } else {
            self.show_toast(GONE, cx);
        }
    }

    fn insert_recent_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.selected_recent_command() else {
            return;
        };
        if self
            .recent_commands
            .as_ref()
            .is_some_and(RecentCommandsState::is_busy)
        {
            self.show_toast(BUSY, cx);
            return;
        }
        self.act_on_recent_command(&command, CommandAct::Insert, window, cx);
    }

    fn send_recent_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.selected_recent_command() else {
            return;
        };
        if !command.shown {
            self.show_toast(GONE, cx);
            return;
        }
        let own = self
            .recent_commands
            .as_ref()
            .and_then(|state| state.terminal.upgrade())
            .map(|terminal| terminal.read(cx).surface_id());
        let mut agents = self.agent_targets(cx);
        agents.retain(|agent| Some(agent.surface_id) != own);
        match agents.as_slice() {
            [] => self.show_toast(NO_AGENT, cx),
            [only] => {
                let act = CommandAct::Send(only.surface_id);
                self.act_on_recent_command(&command, act, window, cx);
            }
            _ => {
                if let Some(state) = self.recent_commands.as_mut() {
                    state.sending = Some((command, agents));
                    state.selected = 0;
                    cx.notify();
                }
            }
        }
    }

    fn act_on_recent_command(
        &mut self,
        command: &RecentCommand,
        act: CommandAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self
            .recent_commands
            .as_ref()
            .and_then(|state| state.terminal.upgrade())
        else {
            self.dismiss_recent_commands(window, cx);
            return;
        };
        self.dismiss_recent_commands(window, cx);
        let session = terminal.read(cx).terminal.session_id.to_string();
        let backend = terminal.read(cx).terminal.session_backend();
        let id = command.id;
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let command = read_commands(&session, Some(id))
                        .ok_or(UNREAD)?
                        .commands
                        .pop()
                        .ok_or(GONE)?;
                    if matches!(act, CommandAct::CopyCommand | CommandAct::Insert) {
                        return Ok((command, None));
                    }
                    let below = command
                        .prompts_below
                        .and_then(|below| usize::try_from(below).ok())
                        .ok_or(GONE)?;
                    let found = backend
                        .find_command(
                            below,
                            command.command.as_str().into(),
                            act == CommandAct::Jump,
                        )
                        .ok_or(GONE)?;
                    Ok((command, Some(found)))
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let outcome = done.and_then(|(command, found)| {
                    app.finish_command_act(&terminal, act, &command, found, window, cx)
                });
                if let Err(notice) = outcome {
                    app.show_toast(notice, cx);
                }
            });
        })
        .detach();
    }

    fn finish_command_act(
        &mut self,
        terminal: &Entity<TerminalView>,
        act: CommandAct,
        command: &RecentCommand,
        found: Option<crate::terminal::CommandOnScreen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let output = found.as_ref().map(|found| &found.output);
        match act {
            CommandAct::Jump => {
                let line = found.ok_or(GONE)?.line;
                terminal.update(cx, |view, cx| view.show_line(line, cx));
            }
            CommandAct::Insert => {
                self.prefill_terminal(terminal, &command.command, None, window, cx);
            }
            CommandAct::CopyCommand => copy_text(terminal, command.command.clone(), cx),
            CommandAct::CopyOutput => match output {
                Some(FoundOutput::Text(text)) => copy_text(terminal, text.clone(), cx),
                Some(FoundOutput::TooLarge { limit, .. }) => {
                    return Err(crate::terminal::selection_too_large_notice(*limit));
                }
                Some(FoundOutput::None) | None => return Err(NO_OUTPUT.into()),
            },
            CommandAct::Send(surface_id) => {
                let text = match output {
                    Some(FoundOutput::Text(text)) => shortened(text),
                    Some(FoundOutput::TooLarge { ends, .. }) => joined_ends(&ends.head, &ends.tail),
                    Some(FoundOutput::None) | None => return Err(NO_OUTPUT.into()),
                };
                let prompt = terminal_prompt(Some(&command.command), &text).ok_or(NO_OUTPUT)?;
                self.send_text_to_agent(surface_id, &prompt, window, cx);
            }
        }
        Ok(())
    }

    fn render_recent_command(
        &self,
        row: usize,
        entry: &Row,
        command: &RecentCommand,
        option: quick_pick::PickOption,
        ui: ColorPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = |text: String| {
            div()
                .relative()
                .flex_none()
                .text_size(px(DETAIL_SIZE))
                .text_color(ui.text_muted_color)
                .child(SharedString::from(text))
        };
        let current = self
            .recent_commands
            .as_ref()
            .and_then(RecentCommandsState::list)
            .and_then(|list| list.cwd.as_deref());
        let (icon, color) = outcome_glyph(command.outcome, &ui);
        let failed = command.outcome == CommandOutcome::Failed;
        compact_pick::row(
            SharedString::from(format!("recent-command-{}", command.id)),
            option,
            ui,
        )
        .when(!command.shown, |element| element.opacity(0.55))
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            this.point_at_recent_command(row, event.position, cx);
        }))
        .on_activate(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.activate_recent_command(row, window, cx);
            cx.stop_propagation();
        }))
        .child(
            svg()
                .relative()
                .flex_none()
                .size(px(GLYPH_SIZE))
                .path(icon)
                .text_color(color),
        )
        .child(compact_pick::label(
            entry.label.clone(),
            &entry.highlights,
            ui,
        ))
        .children(other_folder(command, current).map(|folder| {
            detail(folder)
                .max_w(px(FOLDER_WIDTH))
                .overflow_x_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
        }))
        .children((!command.shown).then(|| detail("output gone".to_owned())))
        .children(
            ended_as(command).map(|ended| {
                detail(ended).when(failed, |element| element.text_color(ui.danger_color))
            }),
        )
        .child(
            detail(lasted(command))
                .min_w(px(DURATION_WIDTH))
                .text_right(),
        )
        .child(detail(started_at(
            command,
            &jiff::tz::TimeZone::system(),
            jiff::Timestamp::now(),
        )))
        .into_any_element()
    }

    fn render_agent_choice(
        &self,
        row: usize,
        agent: &AgentTarget,
        option: quick_pick::PickOption,
        ui: ColorPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        compact_pick::row(
            SharedString::from(format!("recent-command-agent-{}", agent.surface_id)),
            option,
            ui,
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            this.point_at_recent_command(row, event.position, cx);
        }))
        .on_activate(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.activate_recent_command(row, window, cx);
            cx.stop_propagation();
        }))
        .child(compact_pick::label(agent.title.clone(), &[], ui))
        .child(
            div()
                .relative()
                .flex_none()
                .text_size(px(DETAIL_SIZE))
                .text_color(ui.text_muted_color)
                .child(agent.tool.display_name()),
        )
        .into_any_element()
    }

    fn render_failed_toggle(
        &self,
        on: bool,
        ui: ColorPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = crate::app::constants::sidebar_tab_hover_background();
        div()
            .id("recent-commands-errors")
            .role(gpui::Role::Button)
            .aria_label("Errors only")
            .aria_toggled(if on {
                gpui::accesskit::Toggled::True
            } else {
                gpui::accesskit::Toggled::False
            })
            .flex_none()
            .h(px(24.))
            .mr(px(FIELD_MARGIN + LIST_PADDING))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(ROW_RADIUS)
            .text_size(px(DETAIL_SIZE))
            .text_color(if on {
                ui.text_color
            } else {
                ui.text_muted_color
            })
            .when(on, |toggle| toggle.bg(hover))
            .hover(|style| style.bg(hover))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_activate(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_failed_commands(cx);
            }))
            .child(if on { "Errors" } else { "All" })
            .into_any_element()
    }

    pub(crate) fn render_recent_commands(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        with_rounded_shape(|| self.build_recent_commands(window, cx))
    }

    fn build_recent_commands(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let ui = crate::theme::active_palette();
        let Some(state) = self.recent_commands.as_ref() else {
            return div().into_any_element();
        };
        let focus = self.recent_commands_input.read(cx).focus_handle.clone();
        let field = filter_field(
            "recent-commands-field",
            "recent-commands-field-clear",
            "Search commands",
            ui,
            compact_pick::field_style(),
            focus.is_focused(window),
            !state.query.is_empty(),
            true,
            None,
            self.recent_commands_input.clone(),
            cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.recent_commands_input
                    .update(cx, |input, cx| input.clear(cx));
                this.focus_recent_commands(window, cx);
            }),
        )
        .flex_1()
        .m(px(FIELD_MARGIN))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
            cx.stop_propagation();
        });

        let status = state.status();
        let count = state.choices();
        let selected = state.selected.min(count.saturating_sub(1));
        let hints = (count > 0).then(|| self.recent_commands_hints(state));
        let room = f32::from(window.viewport_size().height)
            - TOP_MARGIN
            - MARGIN
            - if hints.is_some() { ROW_HEIGHT } else { 0. };
        let height = count.min(compact_pick::whole_rows(px(room), MAX_ROWS)) as f32 * ROW_HEIGHT;
        let rows = state.rows.clone();
        let commands = state.list().cloned();
        let agents = state.sending.as_ref().map(|(_, agents)| agents.clone());
        let label = if agents.is_some() {
            "Agents"
        } else {
            "Recent commands"
        };
        let list = (count > 0).then(|| {
            quick_pick::list_box("recent-commands-options", label).child(
                uniform_list(
                    "recent-commands-list",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|row| {
                                let option = |label: String| {
                                    quick_pick::PickOption::new(label, row, count)
                                        .selected(row == selected)
                                };
                                if let Some(agents) = &agents {
                                    let agent = agents.get(row)?;
                                    let option = option(agent.title.clone());
                                    return Some(with_rounded_shape(|| {
                                        this.render_agent_choice(row, agent, option, ui, cx)
                                    }));
                                }
                                let entry = rows.get(row)?;
                                let list = commands.as_ref()?;
                                let command = list.commands.get(entry.index)?;
                                let ended = ended_as(command);
                                let option = option(entry.label.clone()).description(ended);
                                Some(with_rounded_shape(|| {
                                    this.render_recent_command(row, entry, command, option, ui, cx)
                                }))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .h(px(height))
                .track_scroll(&state.scroll),
            )
        });

        let panel = compact_pick::panel(
            "recent-commands",
            compact_pick::width_within(PANEL_WIDTH, window.viewport_size(), MARGIN),
            ui,
        )
        .capture_action(cx.listener(Self::copy_recent_command))
        .on_key_down(cx.listener(Self::handle_recent_commands_key_down))
        .on_mouse_down_out(cx.listener(|this, _, window, cx| {
            this.dismiss_recent_commands(window, cx);
        }))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .child(field)
                .child(self.render_failed_toggle(state.only_errors, ui, cx)),
        )
        .child(
            div()
                .flex_none()
                .px(px(LIST_PADDING))
                .pb(px(LIST_PADDING))
                .flex()
                .flex_col()
                .children(list)
                .children(
                    status.map(|text| compact_pick::notice("recent-commands-status", text, ui)),
                )
                .children(hints.map(|hints| {
                    div()
                        .relative()
                        .h(px(ROW_HEIGHT))
                        .px(px(ROW_INSET))
                        .flex()
                        .items_center()
                        .overflow_x_hidden()
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(ui.text_muted_color)
                        .child(SharedString::from(hints))
                })),
        );

        deferred(
            div()
                .id("recent-commands-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(TOP_MARGIN))
                .child(panel),
        )
        .with_priority(7)
        .into_any_element()
    }

    fn recent_commands_hints(&self, state: &RecentCommandsState) -> String {
        if state.sending.is_some() {
            return "Enter send to this agent \u{b7} Esc back".to_owned();
        }
        let key = crate::keybindings::format_keystroke;
        let shown = state
            .command(state.selected)
            .is_some_and(|command| command.shown);
        let mut hints = Vec::new();
        if shown {
            hints.push("Enter jump".to_owned());
            hints.push(format!("{} copy output", key("secondary-c")));
        } else {
            hints.push(format!("{} copy command", key("secondary-c")));
        }
        if !state.is_busy() {
            hints.push(format!("{} put in the prompt", key("secondary-enter")));
        }
        if shown {
            hints.push(format!("{} send to agent", key("secondary-s")));
        }
        hints.push("Tab errors".to_owned());
        hints.join(" \u{b7} ")
    }

    #[cfg(test)]
    pub(crate) fn selected_recent_command_text(&self) -> Option<String> {
        self.selected_recent_command()
            .map(|command| command.command)
    }

    #[cfg(test)]
    pub(crate) fn recent_command_rows(&self) -> Vec<String> {
        self.recent_commands
            .as_ref()
            .map(|state| state.rows.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default()
    }
}

fn copy_text(terminal: &Entity<TerminalView>, text: String, cx: &mut Context<PaneFlowApp>) {
    crate::user_clipboard::copy(cx, ClipboardItem::new_string(text));
    terminal.update(cx, |_, cx| cx.emit(TerminalEvent::SelectionCopied));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: u64, text: &str, outcome: CommandOutcome) -> RecentCommand {
        RecentCommand {
            id,
            command: text.to_owned(),
            cut: false,
            outcome,
            exit_code: (outcome == CommandOutcome::Failed).then_some(101),
            started_at_ms: 1_798_124_645_000,
            duration_ms: 108_000,
            cwd: Some("/w/app".to_owned()),
            shown: true,
            prompts_below: None,
        }
    }

    #[test]
    fn every_typed_word_must_be_in_the_command_and_errors_can_be_kept_alone() {
        let commands = [
            command(3, "git status", CommandOutcome::Succeeded),
            command(2, "cargo test -p host", CommandOutcome::Failed),
            command(1, "cat <<X\n  cargo\nX", CommandOutcome::Succeeded),
        ];
        let found = |query, only_errors| {
            matching_rows(&commands, query, only_errors)
                .into_iter()
                .map(|row| (row.index, row.highlights))
                .collect::<Vec<_>>()
        };
        assert_eq!(found("", false).len(), 3);
        assert_eq!(found("HOST cargo", false), [(1, vec![0..5, 14..18])]);
        assert_eq!(found("cargo", false).len(), 2);
        assert_eq!(found("cargo", true).len(), 1);
        assert_eq!(found("git", true), []);
        assert_eq!(one_line(&commands[2]), "cat <<X \u{21b5} cargo \u{21b5} X");
    }

    #[test]
    fn a_row_says_how_long_the_command_ran_when_and_where() {
        let mut failed = command(1, "make", CommandOutcome::Failed);
        assert_eq!(lasted(&failed), "1m 48s");
        assert_eq!(ended_as(&failed).as_deref(), Some("exit 101"));
        failed.duration_ms = 999;
        assert_eq!(lasted(&failed), "<1s");

        let utc = jiff::tz::TimeZone::UTC;
        let at = jiff::Timestamp::from_millisecond(1_798_124_645_000).expect("a time");
        let today = started_at(&failed, &utc, at);
        assert_eq!(today.len(), 5, "{today}");
        let tomorrow = at + jiff::SignedDuration::from_hours(24);
        assert!(started_at(&failed, &utc, tomorrow).ends_with(&format!(", {today}")));

        assert_eq!(other_folder(&failed, Some("/w/app")), None);
        assert_eq!(other_folder(&failed, Some("/w")).as_deref(), Some("/w/app"));
    }
}
