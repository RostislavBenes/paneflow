use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub use paneflow_terminal_ghostty::{MarkKind, Osc133Scanner, RawMark};

#[derive(Debug, Clone, Copy)]
pub struct CommandMark {
    pub kind: MarkKind,
    pub abs_line: i64,
}

pub const MAX_MARKS: usize = 1_000;
pub type SharedMarkRing = Arc<Mutex<MarkRing>>;

#[derive(Default)]
pub struct MarkRing {
    marks: VecDeque<CommandMark>,
    prompt_starts: u64,
}

impl MarkRing {
    pub fn push(&mut self, mark: CommandMark) {
        if mark.kind == MarkKind::Prompt {
            self.prompt_starts = self.prompt_starts.wrapping_add(1);
        }
        if self.marks.len() == MAX_MARKS {
            self.marks.pop_front();
        }
        self.marks.push_back(mark);
    }

    pub fn prompt_start_seq(&self) -> u64 {
        self.prompt_starts
    }

    pub fn clear(&mut self) {
        self.marks.clear();
    }

    pub fn retain_at_or_below(&mut self, max_abs_line: i64) {
        self.marks.retain(|mark| mark.abs_line <= max_abs_line);
    }

    pub fn prompt_before(&self, abs_line: i64) -> Option<i64> {
        self.marks
            .iter()
            .rev()
            .filter(|mark| mark.kind == MarkKind::Prompt)
            .map(|mark| mark.abs_line)
            .find(|line| *line < abs_line)
    }

    pub fn prompt_after(&self, abs_line: i64) -> Option<i64> {
        self.marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Prompt)
            .map(|mark| mark.abs_line)
            .find(|line| *line > abs_line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_is_bounded_and_navigable() {
        let mut ring = MarkRing::default();
        for line in 0..MAX_MARKS + 10 {
            ring.push(CommandMark {
                kind: MarkKind::Prompt,
                abs_line: line as i64,
            });
        }
        assert_eq!(ring.prompt_before(10), None);
        assert_eq!(ring.prompt_before(20), Some(19));
        assert_eq!(ring.prompt_after(20), Some(21));
    }
}
