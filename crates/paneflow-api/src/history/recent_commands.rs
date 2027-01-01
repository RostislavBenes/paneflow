use super::{Revision, open_pages};

pub(super) const REVISION: u32 = open_pages::REVISION + 1;

pub(super) fn revision() -> Revision {
    Revision {
        added_methods: &["session.recent_commands"],
        ..Revision::new(REVISION)
    }
}
