use super::{Revision, aimed_input};

pub(super) const REVISION: u32 = aimed_input::REVISION + 1;

pub(super) fn revision() -> Revision {
    Revision {
        added_methods: &["session.recent_commands"],
        ..Revision::new(REVISION)
    }
}
