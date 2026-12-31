use std::collections::BTreeMap;

use paneflow_api::methods::workspace::{ViewPane, WorkspaceView};
use paneflow_layout::{NewNode, Op, Place};

const INDEPENDENT_WINDOW_ENV: &str = "PANEFLOW_INDEPENDENT_WINDOW";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Awaited {
    Workspace(u64),
    Tab { workspace: Option<u64>, tab: u64 },
    Slot(u64),
    Pane(u64),
    Surface(u64),
}

impl Awaited {
    pub(super) fn selected_by(op: &Op) -> Option<Self> {
        match op {
            Op::SelectWorkspace { workspace, .. } => Some(Self::Workspace(workspace.0)),
            Op::SelectTab { tab } => Some(Self::Tab {
                workspace: None,
                tab: tab.0,
            }),
            Op::ShowPane { pane, .. } => Some(Self::Slot(pane.0)),
            _ => None,
        }
    }

    pub(super) fn opened_by(op: &Op) -> Option<Self> {
        match op {
            Op::OpenTab {
                workspace,
                tab,
                focus: true,
                ..
            } => Some(match tab.root.as_ref().and_then(first_surface) {
                Some(surface) => Self::Surface(surface),
                None => Self::Tab {
                    workspace: Some(workspace.0),
                    tab: tab.id.0,
                },
            }),
            Op::CreateWorkspace {
                workspace,
                select: true,
            } => Some(Self::Workspace(workspace.id.0)),
            Op::MoveTab {
                tab,
                workspace,
                focus: true,
                ..
            }
            | Op::MovePaneToNewTab { tab, workspace, .. }
            | Op::PlaceSurface {
                place: Place::NewTab { workspace, tab, .. },
                focus: true,
                ..
            } => Some(Self::Tab {
                workspace: Some(workspace.0),
                tab: tab.0,
            }),
            Op::PlaceSurface {
                surface,
                focus: true,
                ..
            } => Some(Self::Surface(surface.0)),
            Op::LaunchTemplate { root, .. } => first_surface(root).map(Self::Surface),
            Op::UndoClose { tab: Some(tab) } => Some(Self::Tab {
                workspace: None,
                tab: tab.0,
            }),
            _ => None,
        }
    }

    pub(super) fn named_by_the_server(self, ids: &BTreeMap<u64, u64>) -> Self {
        let named = |id: u64| ids.get(&id).copied().unwrap_or(id);
        match self {
            Self::Workspace(workspace) => Self::Workspace(named(workspace)),
            Self::Tab { workspace, tab } => Self::Tab {
                workspace,
                tab: named(tab),
            },
            Self::Slot(slot) => Self::Slot(named(slot)),
            Self::Pane(pane) => Self::Pane(named(pane)),
            Self::Surface(surface) => Self::Surface(named(surface)),
        }
    }

    fn place_in(self, views: &BTreeMap<u64, WorkspaceView>) -> Option<(u64, Option<u64>)> {
        match self {
            Self::Workspace(workspace) => {
                views.contains_key(&workspace).then_some((workspace, None))
            }
            Self::Tab { workspace, tab } => views
                .iter()
                .filter(|(held, _)| workspace.is_none_or(|named| named == **held))
                .find(|(_, view)| view.tabs.iter().any(|held| held.tab_id == tab))
                .map(|(workspace, _)| (*workspace, Some(tab))),
            Self::Slot(slot) => tab_holding(views, |pane| pane.slot_id == slot),
            Self::Pane(id) => tab_holding(views, |pane| pane.pane_id == id),
            Self::Surface(surface) => tab_holding(views, |pane| pane.surface.surface_id == surface),
        }
    }
}

fn tab_holding(
    views: &BTreeMap<u64, WorkspaceView>,
    held: impl Fn(&ViewPane) -> bool,
) -> Option<(u64, Option<u64>)> {
    views.iter().find_map(|(workspace, view)| {
        let tab = view.tabs.iter().find(|tab| tab.panes.iter().any(&held))?;
        Some((*workspace, Some(tab.tab_id)))
    })
}

fn first_surface(node: &NewNode) -> Option<u64> {
    match node {
        NewNode::Pane(pane) => pane.surfaces.first().map(|surface| surface.id.0),
        NewNode::Split { children, .. } => children.iter().find_map(first_surface),
    }
}

#[derive(Debug, Default)]
pub(super) struct WindowSelection {
    pub(super) workspace: Option<u64>,
    pub(super) tabs: BTreeMap<u64, u64>,
    pub(super) awaited: Option<Awaited>,
}

impl WindowSelection {
    pub(super) fn from_env() -> Option<Self> {
        Self::asked_by(std::env::var(INDEPENDENT_WINDOW_ENV).ok().as_deref())
    }

    pub(super) fn take_up_the_awaited(&mut self, views: &BTreeMap<u64, WorkspaceView>) -> bool {
        let Some((workspace, tab)) = self.awaited.and_then(|awaited| awaited.place_in(views))
        else {
            return false;
        };
        self.awaited = None;
        self.workspace = Some(workspace);
        if let Some(tab) = tab {
            self.tabs.insert(workspace, tab);
        }
        true
    }

    fn asked_by(value: Option<&str>) -> Option<Self> {
        (value == Some("1")).then(Self::default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_value_1_gives_the_window_its_own_selection() {
        assert!(WindowSelection::asked_by(Some("1")).is_some());
        for value in [None, Some(""), Some("0"), Some("true")] {
            assert!(WindowSelection::asked_by(value).is_none(), "{value:?}");
        }
    }
}
