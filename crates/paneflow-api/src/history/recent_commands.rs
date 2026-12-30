use super::{Revision, dropped_flags};

pub(super) const REVISION: u32 = dropped_flags::REVISION + 1;

pub(super) fn revision() -> Revision {
    Revision {
        added_methods: &["session.recent_commands"],
        ..Revision::new(REVISION)
    }
}
