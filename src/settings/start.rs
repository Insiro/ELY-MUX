//! Where a new session starts, and what a workspace opens with.

use serde::{Deserialize, Serialize};

/// Where new sessions start: home, the shown folder, `start_folder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartIn {
    #[default]
    Home,
    Session,
    Folder,
}

/// What a workspace opens with the first time in a run: the tab it showed last, or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenWith {
    #[default]
    LastTab,
    None,
}
