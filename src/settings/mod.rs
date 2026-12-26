mod extensions;
mod picture;
mod profiles;
mod program;
mod start;
mod store;
pub mod window;

use std::{
    collections::BTreeMap,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::themes;

pub use extensions::ExtChoice;
pub use picture::{PictureAxis, PictureLength, PicturePosition, PictureRepeat, PictureSize};
pub use profiles::{Profile, command_line, words};
pub use program::{alias, gone, program_path, program_path_in};
pub use start::{OpenWith, StartIn};
pub use store::{SettingsStore, load, save};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
    Hollow,
}

/// Which Option keys type Alt on macOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionAsAlt {
    #[default]
    Off,
    Left,
    Right,
    Both,
}

/// What blurs behind a see-through window on Windows 11.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Acrylic,
    Mica,
    MicaAlt,
}

/// How glyphs antialias: grayscale, as Windows Terminal draws, or by subpixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Antialias {
    #[default]
    Grayscale,
    Subpixel,
}

/// The interface's language, by the tag Ely's `I18n` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en-US")]
    English,
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
}

impl Language {
    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en-US",
            Self::SimplifiedChinese => "zh-CN",
        }
    }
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
}

/// A Git panel section folded to its heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitSection {
    Conflicted,
    Staged,
    Changes,
    Untracked,
}

/// Where the background picture paints: the terminal's column or the window below the title bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundScope {
    #[default]
    Terminal,
    Window,
}

/// Everything the settings window edits. A field the file leaves out takes its default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub language: Language,
    /// The interface's family; empty for the system's.
    pub interface_font: String,
    /// The interface's base text, in pixels.
    pub interface_size: u8,
    /// The right column's scale, in percent of the interface's; 100 draws it as the rest.
    pub panel_scale: u8,
    /// A program path; empty runs the login shell.
    pub shell: String,
    pub start_in: StartIn,
    /// Start in's Folder; empty until one is chosen.
    pub start_folder: String,
    pub open_with: OpenWith,
    /// What the new-session menu offers before the detected shells.
    pub profiles: Vec<Profile>,
    /// A command a Claude tab's shell runs just before Claude; empty for none.
    pub claude_prelude: String,
    pub theme: String,
    /// The theme while the system is dark; none keeps `theme`.
    pub dark_theme: Option<String>,
    /// Themes the user made, each from Ely Dark.
    pub custom_themes: Vec<themes::CustomTheme>,
    /// A picture under the terminal; empty for none.
    pub background_image: String,
    /// Where the picture paints: the terminal's column or the window below the title bar.
    pub background_scope: BackgroundScope,
    /// How the picture fills its box, as CSS's `background-size`.
    pub background_size: PictureSize,
    /// Where the picture sits in its box, as CSS's `background-position`.
    pub background_position: PicturePosition,
    /// Whether the picture tiles to fill its box.
    pub background_repeat: PictureRepeat,
    pub font_family: String,
    /// Families tried in order for a character Font family lacks.
    pub font_fallbacks: Vec<String>,
    /// Draws CJK characters; empty leaves them to the family.
    pub cjk_font: String,
    pub font_size: f32,
    /// Normal text's weight; bold sits 300 above it.
    pub font_weight: f32,
    pub line_height: f32,
    /// Subpixel draws only on an opaque window, and never on macOS.
    pub text_antialias: Antialias,
    pub ligatures: bool,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    /// The cursor glides to its new cell.
    pub cursor_smooth: bool,
    pub background_opacity: f32,
    pub background_blur: bool,
    /// Windows 11's backdrop while blurred.
    pub backdrop: Backdrop,
    pub padding_x: f32,
    pub padding_y: f32,
    /// Extends edge cells' grounds across the leftover room past whole columns and rows; written only when off, so an older build reads the file.
    #[serde(skip_serializing_if = "on")]
    pub extend_padding_background: bool,
    pub scrollback: u32,
    pub option_as_alt: OptionAsAlt,
    /// Option and Command edit text by word and line, as macOS's text does.
    pub natural_text_editing: bool,
    pub copy_on_select: bool,
    /// A right press copies a selection, else pastes, as Windows Terminal does.
    pub right_click_paste: bool,
    /// A paste a shell would run at once asks first; written only when off, so an older build reads the file.
    #[serde(skip_serializing_if = "on")]
    pub paste_protection: bool,
    /// Ely peeks over the main window's top edge.
    pub ely: bool,
    /// How far in from the pane's left edge she stands, in points, as a drag left her.
    pub ely_left: f32,
    /// A check for a newer release at start and once a day.
    pub check_updates: bool,
    /// Codex's limits read from its session files.
    pub codex_usage: bool,
    /// Claude's limits fetched from its OAuth usage API.
    pub claude_api_usage: bool,
    /// Codex's limits asked of `codex app-server`, else ChatGPT's page.
    pub codex_live_usage: bool,
    /// Claude's and Codex's SessionStart hook, which names the session each tab runs.
    pub agent_hooks: bool,
    /// A WebSocket server Claude Code connects to as its IDE.
    pub ide_server: bool,
    /// A plain tab's screen is kept in `workspace.json` and shown again, dimmed, as it wakes.
    pub restore_screen: bool,
    /// The projects column ends with a line of usage.
    pub usage_summary: bool,
    pub show_sessions: bool,
    /// A drag moves a session's row in the list.
    pub drag_sessions: bool,
    /// A right press on a session's row opens its menu.
    pub session_menu: bool,
    /// A right press on a Files name opens its menu.
    pub files_menu: bool,
    /// The Git panel groups changes by folder.
    pub git_tree: bool,
    /// The Git panel's changes area's share of the height it shares with the commits.
    pub git_split: f32,
    /// The Git panel's sections folded to their headings.
    pub git_folded: Vec<GitSection>,
    pub show_panel: bool,
    pub panel: PanelTab,
    /// The sessions and right columns' widths, in pixels, as their borders were dragged.
    pub sessions_width: f32,
    pub panel_width: f32,
    /// The main window's size, unmaximized, in pixels.
    pub window_width: f32,
    pub window_height: f32,
    /// Where the main window was left.
    pub window_place: Option<Place>,
    /// Each extension's choices by id; passwords live in the system's secret store.
    pub extensions: BTreeMap<String, ExtChoice>,
    /// The main window was left maximized; written only when so, so a file left unmaximized reads in an older build.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub window_maximized: bool,
    /// The notes' database, empty for the data folder's own; written only when named, as `window_maximized` is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes_db: String,
}

/// A display's gpui uuid, and the window's top-left from its origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub display: String,
    pub x: f32,
    pub y: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::English,
            interface_font: String::new(),
            interface_size: 13,
            panel_scale: 90,
            shell: String::new(),
            start_in: StartIn::Home,
            start_folder: String::new(),
            open_with: OpenWith::LastTab,
            profiles: Vec::new(),
            claude_prelude: String::new(),
            theme: themes::default_id().into(),
            dark_theme: None,
            custom_themes: Vec::new(),
            background_image: String::new(),
            background_scope: BackgroundScope::Terminal,
            background_size: PictureSize::Cover,
            background_position: PicturePosition::default(),
            background_repeat: PictureRepeat::NoRepeat,
            font_family: "JetBrains Mono".into(),
            font_fallbacks: Vec::new(),
            cjk_font: String::new(),
            font_size: 13.0,
            font_weight: 400.0,
            line_height: 1.2,
            text_antialias: Antialias::Grayscale,
            ligatures: true,
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            cursor_smooth: true,
            background_opacity: 0.88,
            background_blur: true,
            backdrop: Backdrop::Acrylic,
            padding_x: 10.0,
            padding_y: 8.0,
            extend_padding_background: true,
            scrollback: 10_000,
            option_as_alt: OptionAsAlt::Off,
            natural_text_editing: cfg!(target_os = "macos"),
            copy_on_select: false,
            right_click_paste: cfg!(windows),
            paste_protection: true,
            ely: true,
            ely_left: 140.0,
            check_updates: true,
            codex_usage: true,
            claude_api_usage: true,
            codex_live_usage: true,
            agent_hooks: false,
            ide_server: false,
            restore_screen: true,
            usage_summary: true,
            show_sessions: true,
            drag_sessions: true,
            session_menu: true,
            files_menu: false,
            git_tree: false,
            git_split: 0.5,
            git_folded: Vec::new(),
            show_panel: true,
            panel: PanelTab::Git,
            sessions_width: 240.0,
            panel_width: 240.0,
            window_width: 1200.0,
            window_height: 760.0,
            window_place: None,
            extensions: BTreeMap::new(),
            window_maximized: false,
            notes_db: String::new(),
        }
    }
}

pub const INTERFACE_SIZE: RangeInclusive<u8> = 12..=16;
pub const PANEL_SCALE: RangeInclusive<u8> = 70..=100;
pub const FONT_SIZE: RangeInclusive<f32> = 6.0..=72.0;
pub const FONT_WEIGHT: RangeInclusive<f32> = 100.0..=900.0;
pub const LINE_HEIGHT: RangeInclusive<f32> = 1.0..=2.0;
pub const OPACITY: RangeInclusive<f32> = 0.0..=1.0;
pub const PADDING: RangeInclusive<f32> = 0.0..=64.0;
pub const SCROLLBACK: RangeInclusive<u32> = 0..=100_000;
pub const COLUMN: RangeInclusive<f32> = 160.0..=960.0;
pub const GIT_SPLIT: RangeInclusive<f32> = 0.15..=0.85;
pub const WINDOW: RangeInclusive<f32> = 100.0..=16384.0;
pub const ELY_LEFT: RangeInclusive<f32> = 0.0..=16384.0;
pub const PLACE: RangeInclusive<f32> = -32768.0..=32768.0;

impl Settings {
    /// Every value inside its range, every theme built in; the error names the field.
    pub fn validate(&self) -> anyhow::Result<()> {
        within("interface_size", self.interface_size, &INTERFACE_SIZE)?;
        within("panel_scale", self.panel_scale, &PANEL_SCALE)?;
        within("font_size", self.font_size, &FONT_SIZE)?;
        within("font_weight", self.font_weight, &FONT_WEIGHT)?;
        within("line_height", self.line_height, &LINE_HEIGHT)?;
        within("background_opacity", self.background_opacity, &OPACITY)?;
        within("padding_x", self.padding_x, &PADDING)?;
        within("padding_y", self.padding_y, &PADDING)?;
        within("scrollback", self.scrollback, &SCROLLBACK)?;
        within("sessions_width", self.sessions_width, &COLUMN)?;
        within("panel_width", self.panel_width, &COLUMN)?;
        within("git_split", self.git_split, &GIT_SPLIT)?;
        within("window_width", self.window_width, &WINDOW)?;
        within("window_height", self.window_height, &WINDOW)?;
        within("ely_left", self.ely_left, &ELY_LEFT)?;
        if let Some(place) = &self.window_place {
            anyhow::ensure!(!place.display.is_empty(), "window_place names no display");
            within("window_place", place.x, &PLACE)?;
            within("window_place", place.y, &PLACE)?;
        }
        for (field, id) in [
            ("theme", Some(&self.theme)),
            ("dark_theme", self.dark_theme.as_ref()),
        ] {
            if let Some(id) = id {
                let custom = self.custom_themes.iter().any(|theme| theme.id == *id);
                anyhow::ensure!(
                    themes::known(id) || custom,
                    "{field} is {id:?}, no built-in or custom theme"
                );
            }
        }
        for (at, theme) in self.custom_themes.iter().enumerate() {
            theme.theme()?;
            anyhow::ensure!(
                !self.custom_themes[..at]
                    .iter()
                    .any(|other| other.id == theme.id),
                "custom_themes holds {} twice",
                theme.id
            );
        }
        if !self.background_image.is_empty() {
            full("background_image", &self.background_image)?;
        }
        anyhow::ensure!(!self.font_family.is_empty(), "font_family is empty");
        anyhow::ensure!(
            !self.font_fallbacks.iter().any(String::is_empty),
            "font_fallbacks holds an empty family"
        );
        if !self.shell.is_empty() {
            program::form(&self.shell)?;
        }
        if !self.start_folder.is_empty() {
            full("start_folder", &self.start_folder)?;
        }
        if !self.notes_db.is_empty() {
            full("notes_db", &self.notes_db)?;
        }
        for (at, profile) in self.profiles.iter().enumerate() {
            profile.check()?;
            anyhow::ensure!(
                !self.profiles[..at]
                    .iter()
                    .any(|other| other.name == profile.name),
                "profiles holds {} twice",
                profile.name
            );
        }
        anyhow::ensure!(
            !self.claude_prelude.chars().any(char::is_control),
            "claude_prelude holds a newline or another control character"
        );
        anyhow::ensure!(
            self.start_in != StartIn::Folder || !self.start_folder.is_empty(),
            "start_in is folder, but start_folder names none"
        );
        extensions::check(&self.extensions)
    }

    /// Each value naming a program, folder or picture outside the file, where it differs from `was`, names one that is there; the error names the field.
    pub fn found(&self, was: &Settings) -> anyhow::Result<()> {
        if !self.shell.is_empty() && self.shell != was.shell {
            program_path(&self.shell)?;
        }
        if !self.start_folder.is_empty() && self.start_folder != was.start_folder {
            start_folder(&self.start_folder)?;
        }
        if !self.background_image.is_empty() && self.background_image != was.background_image {
            background_image(&self.background_image)?;
        }
        if self.notes_db != was.notes_db {
            crate::notes::folder(&self.notes_db)?;
        }
        for profile in &self.profiles {
            if !was.profiles.contains(profile) {
                profile.found()?;
            }
        }
        Ok(())
    }
}

/// Whether a switch is on, its default, which goes unwritten.
fn on(value: &bool) -> bool {
    *value
}

/// `value` of `field` is a full path.
fn full(field: &str, value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        Path::new(value).is_absolute(),
        "{field} is {value:?}, not a full path"
    );
    Ok(())
}

/// The background picture: a full path to a file.
pub fn background_image(image: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(image);
    anyhow::ensure!(
        path.is_absolute(),
        "background_image is {image:?}, not a full path"
    );
    anyhow::ensure!(
        path.is_file(),
        "background_image is {image:?}, which names no file"
    );
    Ok(path.to_path_buf())
}

/// `folder` to start sessions in: a full path that exists.
pub fn start_folder(folder: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(folder);
    anyhow::ensure!(
        path.is_absolute(),
        "start_folder is {folder:?}, not a full path"
    );
    anyhow::ensure!(
        path.is_dir(),
        "start_folder is {folder:?}, which names no folder"
    );
    Ok(path.to_path_buf())
}

fn within<T: PartialOrd + std::fmt::Display>(
    field: &str,
    value: T,
    range: &RangeInclusive<T>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        range.contains(&value),
        "{field} is {value}, outside {} to {}",
        range.start(),
        range.end()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
