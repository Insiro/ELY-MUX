//! A note as its writers and readers see it, whatever keeps it.

use std::{fmt, str::FromStr};

use anyhow::Context as _;

/// The most bytes a body holds.
pub const BODY: usize = 1 << 20;

/// A note's name in its database, which callers only pass on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct Id(pub(super) i64);

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Id {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<Self> {
        let id = text.parse().ok().filter(|id| *id > 0);
        id.map(Self)
            .with_context(|| format!("notes: {text:?} is no note's id"))
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Note {
    pub id: Id,
    pub project: String,
    /// None for the whole project.
    pub branch: Option<String>,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub author: String,
    /// Unix seconds, as `updated` and `deleted`.
    pub created: i64,
    pub updated: i64,
    pub revision: i64,
    pub deleted: Option<i64>,
}

/// What a writer gives.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub branch: Option<String>,
}

impl From<&Note> for Draft {
    fn from(note: &Note) -> Self {
        Self {
            title: note.title.clone(),
            body: note.body.clone(),
            tags: note.tags.clone(),
            branch: note.branch.clone(),
        }
    }
}

/// Which of a project's notes are asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// A branch's and the whole project's.
    With(Option<String>),
    Branch(String),
    Project,
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub reach: Reach,
    /// Each of them must be there.
    pub tags: Vec<String>,
    /// Text the title, the body or a tag holds, whatever its case.
    pub search: String,
    pub deleted: bool,
}

/// What became of an edit.
#[derive(Debug, PartialEq)]
pub enum Edited {
    Saved(Note),
    /// Another writer came first: the note as it stands, nothing written.
    Conflict(Note),
}

/// `tags` trimmed, without the # before them, each once whatever its case.
pub fn tidy(tags: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().trim_start_matches('#').trim();
        let same = |kept: &String| kept.to_lowercase() == tag.to_lowercase();
        if !tag.is_empty() && !kept.iter().any(same) {
            kept.push(tag.to_string());
        }
    }
    kept
}

impl Filter {
    pub fn takes(&self, note: &Note) -> bool {
        let tagged = |wanted: &String| {
            let wanted = wanted.to_lowercase();
            note.tags.iter().any(|tag| tag.to_lowercase() == wanted)
        };
        let search = self.search.trim().to_lowercase();
        let found = |text: &String| text.to_lowercase().contains(&search);
        tidy(&self.tags).iter().all(tagged)
            && (search.is_empty()
                || found(&note.title)
                || found(&note.body)
                || note.tags.iter().any(found))
    }
}
