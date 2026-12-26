//! Where a new session starts, what a workspace opens with, and what its right column shows.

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

/// What the right panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelTab {
    /// Files written before 2026-11-09 may name the Usage tab, now a popup; they read as Git.
    #[default]
    #[serde(alias = "usage")]
    Git,
    Files,
    /// Never written, since older builds refuse it.
    Notes,
}
