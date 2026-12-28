use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::client_pointer::TrackedCell;
use crate::engine::DisplayTerminal;
use crate::grid::GridLine;
use crate::screen_format::{CellContent, PromptRow, cell_content};
use crate::search::InitialSelection;
use crate::{GhosttyError, NativeSearchSnapshot, Point, Result, SearchMatch};

const STEP_BUDGET: Duration = Duration::from_millis(2);

pub(crate) struct MarkedOutput {
    id: u64,
    start: TrackedCell,
    below_a_prompt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    row: i64,
    column: usize,
}

struct Found {
    start: Place,
    end: Place,
}

struct Base {
    cell: TrackedCell,
    row: i64,
}

#[derive(Clone, Copy)]
struct Rows {
    offset: i64,
    oldest: i64,
    end: i64,
}

impl Rows {
    fn line(self, row: i64) -> Result<i32> {
        i32::try_from(row + self.offset)
            .map_err(|_| GhosttyError::AbiMismatch("output row does not fit i32".into()))
    }

    fn first_active(self) -> i64 {
        -self.offset
    }
}

pub(crate) struct OutputSearch {
    output: MarkedOutput,
    base: Option<Base>,
    columns: usize,
    query: Vec<char>,
    next: i64,
    settled: i64,
    ended: bool,
    gone: bool,
    found: Vec<Found>,
    selected: Option<Place>,
    initial_selection_pending: bool,
    dirty: bool,
    rail_dirty: bool,
    rail_offsets: Arc<[usize]>,
}

impl OutputSearch {
    fn new(output: MarkedOutput) -> Self {
        Self {
            output,
            base: None,
            columns: 0,
            query: Vec::new(),
            next: 0,
            settled: 0,
            ended: false,
            gone: false,
            found: Vec::new(),
            selected: None,
            initial_selection_pending: false,
            dirty: true,
            rail_dirty: true,
            rail_offsets: Arc::default(),
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(crate) fn invalidate(&mut self) {
        self.dirty = true;
        self.rail_dirty = true;
    }

    fn set_query(&mut self, query: &str, selection: InitialSelection) {
        let query: Vec<char> = query.chars().collect();
        if query == self.query {
            return;
        }
        self.query = query;
        self.initial_selection_pending = selection == InitialSelection::Newest;
        self.base = None;
        self.selected = None;
        self.invalidate();
    }

    fn step(&mut self, terminal: &DisplayTerminal) -> Result<(Option<Rows>, bool)> {
        if self.gone || terminal.shows_alternate_screen()? {
            return Ok((None, true));
        }
        let Some(rows) = self.locate(terminal)? else {
            self.gone = true;
            self.found.clear();
            self.selected = None;
            return Ok((None, true));
        };
        if self.dirty {
            self.forget_changed_rows(terminal, rows)?;
            self.dirty = false;
        }
        let complete = self.scan(terminal, rows)?;
        self.move_base(terminal, rows)?;
        if complete
            && let Some(selected) = self.selected
            && self.index_of(selected).is_none()
        {
            self.selected = None;
        }
        Ok((Some(rows), complete))
    }

    fn locate(&mut self, terminal: &DisplayTerminal) -> Result<Option<Rows>> {
        let oldest = -i64::try_from(terminal.scrollback_rows()?)
            .map_err(|_| GhosttyError::AbiMismatch("scrollback does not fit i64".into()))?;
        let start = terminal.line_of(&self.output.start)?;
        if let Some(line) = start
            && self.output.below_a_prompt
            && i64::from(line) > oldest
            && terminal.prompt_row(line - 1)? == PromptRow::None
        {
            return Ok(None);
        }
        let based = match &self.base {
            Some(base) => terminal.line_of(&base.cell)?.map(|line| (line, base.row)),
            None => None,
        };
        let columns = terminal.grid_geometry()?.cols;
        let (line, row) = match (based, start) {
            (Some(based), _) if columns == self.columns => based,
            (_, Some(start)) => self.restart(terminal, start, columns)?,
            (Some(_), None) => {
                let oldest = i32::try_from(oldest)
                    .map_err(|_| GhosttyError::AbiMismatch("scrollback does not fit i32".into()))?;
                self.restart(terminal, oldest, columns)?
            }
            (None, None) => return Ok(None),
        };
        let offset = i64::from(line) - row;
        Ok(Some(Rows {
            offset,
            oldest: oldest - offset,
            end: i64::from(terminal.callbacks.size().rows) - offset,
        }))
    }

    fn restart(
        &mut self,
        terminal: &DisplayTerminal,
        line: i32,
        columns: usize,
    ) -> Result<(i32, i64)> {
        self.base = Some(Base {
            cell: terminal.track(Point::new(line, 0))?,
            row: 0,
        });
        self.columns = columns;
        self.next = 0;
        self.settled = 0;
        self.ended = false;
        self.found.clear();
        self.selected = None;
        self.rail_dirty = true;
        Ok((line, 0))
    }

    fn forget_changed_rows(&mut self, terminal: &DisplayTerminal, rows: Rows) -> Result<()> {
        let mut from = self.next.min(self.settled).min(rows.first_active());
        while from > rows.oldest.max(0) && terminal.row_wraps(rows.line(from - 1)?)? {
            from -= 1;
        }
        self.next = from.max(rows.oldest).max(0);
        self.settled = rows.first_active();
        self.ended = false;
        let kept = self.found.partition_point(|found| found.start.row < self.next);
        self.found.truncate(kept);
        let trimmed = self
            .found
            .partition_point(|found| found.start.row < rows.oldest);
        self.found.drain(..trimmed);
        Ok(())
    }

    fn scan(&mut self, terminal: &DisplayTerminal, rows: Rows) -> Result<bool> {
        let started = Instant::now();
        let geometry = terminal.grid_geometry()?;
        let mut line = GridLine::default();
        let mut grapheme = Vec::new();
        let mut text: Vec<(char, Place)> = Vec::with_capacity(geometry.cols);
        while !self.ended && self.next < rows.end {
            if started.elapsed() >= STEP_BUDGET {
                return Ok(false);
            }
            text.clear();
            loop {
                let row = self.next;
                let at = rows.line(row)?;
                self.ended = terminal.prompt_row(at)? != PromptRow::None;
                let columns = if self.ended {
                    terminal.output_columns_before_a_prompt(at, geometry.cols)?
                } else {
                    geometry.cols
                };
                terminal.fill_grid_line(
                    terminal.screen_row(Point::new(at, 0))?,
                    &geometry,
                    &mut line,
                    &mut grapheme,
                )?;
                text.extend(
                    line.text
                        .chars()
                        .zip(line.char_to_column.iter().copied())
                        .take_while(|(_, column)| *column < columns)
                        .map(|(char, column)| (char, Place { row, column })),
                );
                self.next += 1;
                if self.ended || self.next >= rows.end || !terminal.row_wraps(at)? {
                    break;
                }
            }
            let written = text
                .iter()
                .rposition(|(char, _)| *char != ' ')
                .map_or(0, |last| last + 1);
            self.collect(&text[..written]);
        }
        Ok(true)
    }

    fn collect(&mut self, text: &[(char, Place)]) {
        let length = self.query.len();
        let mut at = 0;
        while at + length <= text.len() {
            let window = &text[at..at + length];
            let same = window
                .iter()
                .zip(&self.query)
                .all(|((shown, _), wanted)| shown.eq_ignore_ascii_case(wanted));
            if same {
                self.found.push(Found {
                    start: window[0].1,
                    end: window[length - 1].1,
                });
            }
            at += 1;
        }
    }

    fn move_base(&mut self, terminal: &DisplayTerminal, rows: Rows) -> Result<()> {
        let row = (self.next - 1).min(rows.first_active() - 1);
        if self.base.as_ref().is_some_and(|base| row > base.row) && row >= rows.oldest {
            self.base = Some(Base {
                cell: terminal.track(Point::new(rows.line(row)?, 0))?,
                row,
            });
        }
        Ok(())
    }

    fn index_of(&self, place: Place) -> Option<usize> {
        self.found
            .binary_search_by_key(&place, |found| found.start)
            .ok()
    }

    fn select(&mut self, previous: bool) -> bool {
        let count = self.found.len();
        if count == 0 {
            return false;
        }
        let index = match self.selected.and_then(|selected| self.index_of(selected)) {
            Some(index) if previous => (index + count - 1) % count,
            Some(index) => (index + 1) % count,
            None if previous => count - 1,
            None => 0,
        };
        self.selected = Some(self.found[index].start);
        self.initial_selection_pending = false;
        true
    }

    fn selected_match(&self, rows: Rows) -> Result<Option<SearchMatch>> {
        self.selected
            .and_then(|selected| self.index_of(selected))
            .map(|index| shown(&self.found[index], rows))
            .transpose()
    }

    fn snapshot(
        &mut self,
        terminal: &DisplayTerminal,
        rows: Option<Rows>,
        complete: bool,
        refresh_rail: bool,
    ) -> Result<NativeSearchSnapshot> {
        let Some(rows) = rows else {
            return Ok(NativeSearchSnapshot {
                complete: true,
                ..NativeSearchSnapshot::default()
            });
        };
        let (_, display_offset) = terminal.scrollbar_position()?;
        let first = rows.first_active() - display_offset as i64;
        let last = first + i64::from(terminal.callbacks.size().rows) - 1;
        let from = self.found.partition_point(|found| found.end.row < first);
        let viewport_matches = self.found[from..]
            .iter()
            .take_while(|found| found.start.row <= last)
            .map(|found| shown(found, rows))
            .collect::<Result<Vec<_>>>()?;
        if refresh_rail && self.rail_dirty {
            let mut offsets: Vec<usize> = self
                .found
                .iter()
                .rev()
                .map(|found| usize::try_from(rows.end - 1 - found.start.row).unwrap_or(0))
                .collect();
            offsets.dedup();
            self.rail_offsets = offsets.into();
            self.rail_dirty = !complete;
        }
        Ok(NativeSearchSnapshot {
            total_matches: self.found.len(),
            viewport_matches,
            selected_match: self.selected_match(rows)?,
            rail_offsets: self.rail_offsets.clone(),
            rail_pending: self.rail_dirty,
            selected: self.selected.and_then(|selected| self.index_of(selected)),
            complete,
        })
    }
}

fn shown(found: &Found, rows: Rows) -> Result<SearchMatch> {
    Ok(SearchMatch {
        start: Point::new(rows.line(found.start.row)?, found.start.column),
        end: Point::new(rows.line(found.end.row)?, found.end.column),
    })
}

impl DisplayTerminal {
    pub fn mark_output_at(&mut self, line: i32) -> Result<Option<u64>> {
        self.marked_output = None;
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let Some(output) = self.output_range_at(line)? else {
            return Ok(None);
        };
        let first = output.start.line;
        let below_a_prompt =
            first > self.oldest_line()? && self.prompt_row(first - 1)? != PromptRow::None;
        self.output_marks += 1;
        self.marked_output = Some(MarkedOutput {
            id: self.output_marks,
            start: self.track(Point::new(first, 0))?,
            below_a_prompt,
        });
        Ok(Some(self.output_marks))
    }

    pub fn start_output_search(
        &mut self,
        mark: u64,
        query: &str,
        selection: InitialSelection,
    ) -> Result<()> {
        crate::native_search::validate_query(query)?;
        self.search = None;
        if let Some(output) = self.marked_output.take_if(|output| output.id == mark) {
            self.output_search = Some(OutputSearch::new(output));
        }
        match &mut self.output_search {
            Some(search) if search.output.id == mark => search.set_query(query, selection),
            _ => self.stop_output_search(),
        }
        Ok(())
    }

    pub(crate) fn stop_output_search(&mut self) {
        if let Some(search) = &mut self.output_search {
            search.set_query("", InitialSelection::Unselected);
        }
    }

    pub(crate) fn output_search_step(
        &mut self,
        refresh_rail: bool,
    ) -> Result<Option<NativeSearchSnapshot>> {
        let Some(mut search) = self.output_search.take_if(|search| search.is_active()) else {
            return Ok(None);
        };
        let result = search.step(self).and_then(|(rows, complete)| {
            if complete && search.initial_selection_pending && search.select(true) {
                self.reveal_output_match(&search, rows)?;
            }
            search.snapshot(self, rows, complete, refresh_rail)
        });
        self.output_search = Some(search);
        result.map(Some)
    }

    pub(crate) fn output_search_select(&mut self, previous: bool) -> Result<bool> {
        let Some(mut search) = self.output_search.take_if(|search| search.is_active()) else {
            return Ok(false);
        };
        let result = search.step(self).and_then(|(rows, _)| {
            if search.select(previous) {
                self.reveal_output_match(&search, rows)?;
            }
            Ok(true)
        });
        self.output_search = Some(search);
        result
    }

    fn reveal_output_match(&mut self, search: &OutputSearch, rows: Option<Rows>) -> Result<()> {
        let Some(rows) = rows else {
            return Ok(());
        };
        match search.selected_match(rows)? {
            Some(found) => self.reveal_found(&found),
            None => Ok(()),
        }
    }

    fn line_of(&self, cell: &TrackedCell) -> Result<Option<i32>> {
        cell.now()?
            .map(|cell| Ok(self.point_from_grid_ref(&cell)?.line))
            .transpose()
    }

    fn output_columns_before_a_prompt(&self, line: i32, columns: usize) -> Result<usize> {
        for column in 0..columns {
            if cell_content(&self.grid_ref(Point::new(line, column))?)? != CellContent::Other {
                return Ok(column);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TerminalAppearance, WindowSize};

    const PROMPT: &str = "\x1b]133;A;redraw=last\x07$ ";
    const OUTPUT: &str = "\x1b]133;C\x07";

    struct Shell(DisplayTerminal);

    impl Shell {
        fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
            let size = WindowSize::new(cols, rows, 8, 16).expect("valid terminal size");
            let mut shell = Self(
                DisplayTerminal::new(size, scrollback, TerminalAppearance::default())
                    .expect("terminal must initialize"),
            );
            shell.feed(PROMPT);
            shell
        }

        fn feed(&mut self, output: &str) {
            self.0.feed(output.as_bytes()).expect("output must parse");
        }

        fn run(&mut self, command: &str, output: &str) {
            self.feed(&format!("{command}\r\n{OUTPUT}{output}{PROMPT}"));
        }

        fn mark(&mut self, line: i32) -> u64 {
            self.0
                .mark_output_at(line)
                .expect("mark")
                .expect("an output at the line")
        }

        fn find(&mut self, mark: u64, query: &str) -> NativeSearchSnapshot {
            self.0
                .start_output_search(mark, query, InitialSelection::Newest)
                .expect("search the output");
            self.finished()
        }

        fn finished(&mut self) -> NativeSearchSnapshot {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let snapshot = self
                    .0
                    .search_step_with_rail_refresh(true)
                    .expect("step")
                    .expect("a search is open");
                if snapshot.complete && !snapshot.rail_pending {
                    return snapshot;
                }
                assert!(Instant::now() < deadline, "the search never finished");
            }
        }

        fn resize(&mut self, cols: usize, rows: usize) {
            self.0
                .resize(WindowSize::new(cols, rows, 8, 16).expect("valid terminal size"))
                .expect("resize");
        }
    }

    fn lines(snapshot: &NativeSearchSnapshot) -> Vec<i32> {
        snapshot
            .viewport_matches
            .iter()
            .map(|found| found.start.line)
            .collect()
    }

    #[test]
    fn only_the_marked_output_is_searched_and_the_whole_terminal_again_after_it() {
        let mut shell = Shell::new(20, 12, 100);
        shell.run("echo err", "Err 1\r\nok\r\nerr err\r\n");
        shell.run("echo err", "err 2\r\n");
        assert_eq!(shell.0.mark_output_at(0).expect("mark"), None);
        let mark = shell.mark(2);
        let found = shell.find(mark, "err");
        assert_eq!((found.total_matches, found.selected), (3, Some(2)));
        assert_eq!(lines(&found), [1, 3, 3]);
        assert_eq!(found.rail_offsets.as_ref(), [8, 10]);

        for expected in [1, 0, 2] {
            shell.0.search_select(true).expect("older");
            assert_eq!(shell.finished().selected, Some(expected));
        }
        shell.0.search_select(false).expect("newer");
        assert_eq!(shell.finished().selected, Some(0));

        shell
            .0
            .start_search("err", InitialSelection::Newest)
            .expect("search everywhere");
        assert_eq!(shell.finished().total_matches, 6);
        assert_eq!(shell.find(mark, "err").total_matches, 3);
    }

    #[test]
    fn an_output_that_grows_scrolls_and_reflows_keeps_its_matches() {
        let mut shell = Shell::new(20, 6, 1_000);
        shell.feed(&format!("run\r\n{OUTPUT}hit 0\r\n"));
        let mark = shell.mark(1);
        assert_eq!(shell.find(mark, "hit").total_matches, 1);
        for line in 1..200 {
            shell.feed(&format!("hit {line}\r\n"));
            if line % 7 == 0 {
                shell.finished();
            }
        }
        shell.feed("hit x\rmiss \r\n");
        shell.feed(&format!("last hit{PROMPT}"));
        shell.run("hit", "hit\r\n");
        let found = shell.finished();
        assert_eq!(found.total_matches, 201);
        assert_eq!(found.selected, Some(0), "the chosen match stays chosen");

        shell.resize(3, 4);
        assert_eq!(shell.finished().total_matches, 201);
        shell.resize(40, 9);
        assert_eq!(shell.finished().total_matches, 201);
    }

    #[test]
    fn a_word_split_by_the_edge_of_the_terminal_is_found_whole() {
        let mut shell = Shell::new(8, 6, 100);
        shell.run("x", "12345needle\r\n");
        let mark = shell.mark(1);
        let found = shell.find(mark, "needle");
        assert_eq!(found.total_matches, 1);
        assert_eq!(found.viewport_matches[0].start, Point::new(1, 5));
        assert_eq!(found.viewport_matches[0].end, Point::new(2, 2));
    }

    #[test]
    fn rows_that_left_the_history_leave_the_count_and_the_rest_stays() {
        let mut shell = Shell::new(80, 6, 10_000);
        shell.feed(&format!("run\r\n{OUTPUT}hit\r\n"));
        let mark = shell.mark(1);
        shell.find(mark, "hit");
        for _ in 0..400 {
            shell.feed(&"hit\r\n".repeat(50));
            shell.finished();
        }
        let scoped = shell.finished();
        shell
            .0
            .start_search("hit", InitialSelection::Unselected)
            .expect("search everywhere");
        let whole = shell.finished();
        assert!(whole.total_matches < 20_000, "the history must be trimmed");
        assert_eq!(scoped.total_matches, whole.total_matches);
    }

    #[test]
    fn a_cleared_output_finds_nothing_even_when_another_one_takes_its_rows() {
        let mut shell = Shell::new(20, 8, 100);
        shell.run("a", "hit\r\n");
        shell.run("b", "hit\r\n");
        let mark = shell.mark(3);
        assert_eq!(shell.find(mark, "hit").total_matches, 1);
        shell.feed(&format!("\x1b[H\x1b[2J\x1b[3J{PROMPT}"));
        shell.run("c", "hit\r\nhit\r\nhit\r\nhit\r\n");
        assert_eq!(shell.finished().total_matches, 0);
    }

    #[test]
    fn the_same_text_counts_the_same_in_the_output_and_everywhere() {
        let mut shell = Shell::new(20, 8, 100);
        shell.run("x", "aaaa Aa  a\r\n\u{10d}\u{10c} \u{4e2d}a\r\n");
        let mark = shell.mark(1);
        for query in ["aa", "a", "\u{10d}", "\u{4e2d}a", "  a"] {
            let scoped = shell.find(mark, query).total_matches;
            shell
                .0
                .start_search(query, InitialSelection::Unselected)
                .expect("search everywhere");
            assert_eq!(scoped, shell.finished().total_matches, "{query}");
        }
    }
}
