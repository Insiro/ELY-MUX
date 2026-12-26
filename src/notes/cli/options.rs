//! `note`'s options, read strictly: one a command does not take is refused.

use anyhow::{Context as _, bail, ensure};

use crate::notes::Id;

/// What a command takes besides its options with a value and its flags.
pub struct Shape {
    options: &'static [&'static str],
    id: bool,
    dash: bool,
}

pub const LIST: Shape = Shape {
    options: &[
        "--branch",
        "--project",
        "--all",
        "--tag",
        "--search",
        "--deleted",
        "--json",
    ],
    id: false,
    dash: false,
};
pub const SHOW: Shape = Shape {
    options: &["--json", "--all"],
    id: true,
    dash: false,
};
pub const ADD: Shape = Shape {
    options: &[
        "--title",
        "--tag",
        "--branch",
        "--project",
        "--body",
        "--body-file",
        "--author",
    ],
    id: false,
    dash: true,
};
pub const EDIT: Shape = Shape {
    options: &[
        "--title",
        "--tag",
        "--untag",
        "--branch",
        "--project",
        "--body",
        "--body-file",
        "--append",
        "--rev",
        "--all",
    ],
    id: true,
    dash: true,
};
pub const MARK: Shape = Shape {
    options: &["--all"],
    id: true,
    dash: false,
};

#[derive(Debug, Default)]
pub struct Options {
    pub id: Option<Id>,
    pub branch: Option<String>,
    pub project: bool,
    pub all: bool,
    pub tags: Vec<String>,
    pub untags: Vec<String>,
    pub search: Option<String>,
    pub deleted: bool,
    pub json: bool,
    pub title: Option<String>,
    pub body: Option<String>,
    pub body_file: Option<String>,
    /// A `-` alone: the body is on stdin.
    pub dash: bool,
    pub append: Option<String>,
    pub revision: Option<i64>,
    pub author: Option<String>,
}

impl Options {
    /// What `words` ask of a command of `shape`; none when an option's place asks for help.
    pub fn read(words: &[String], shape: &Shape) -> anyhow::Result<Option<Self>> {
        let mut read = Self::default();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            if matches!(word.as_str(), "-h" | "--help") {
                return Ok(None);
            }
            if word == "-" && shape.dash {
                read.dash = true;
                continue;
            }
            if !word.starts_with('-') {
                ensure!(
                    shape.id && read.id.is_none(),
                    "note: {word:?} is one word too many; run note help"
                );
                read.id = Some(word.parse()?);
                continue;
            }
            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            ensure!(
                shape.options.contains(&name),
                "note: {name} is no option here; run note help"
            );
            let flag = match name {
                "--project" => Some(&mut read.project),
                "--all" => Some(&mut read.all),
                "--deleted" => Some(&mut read.deleted),
                "--json" => Some(&mut read.json),
                _ => None,
            };
            if let Some(flag) = flag {
                ensure!(joined.is_none(), "note: {name} takes no value");
                *flag = true;
                continue;
            }
            let value = joined
                .or_else(|| words.next().cloned())
                .with_context(|| format!("note: {name} has no value"))?;
            read.take(name, value)?;
        }
        ensure!(
            read.id.is_some() || !shape.id,
            "note: no note's id given; run note help"
        );
        Ok(Some(read))
    }

    fn take(&mut self, name: &str, value: String) -> anyhow::Result<()> {
        let once = match name {
            "--tag" => {
                self.tags.push(value);
                return Ok(());
            }
            "--untag" => {
                self.untags.push(value);
                return Ok(());
            }
            "--rev" => {
                let revision = value.parse();
                let revision =
                    revision.with_context(|| format!("note: --rev {value:?} is no number"))?;
                self.revision = Some(revision);
                return Ok(());
            }
            "--branch" => &mut self.branch,
            "--search" => &mut self.search,
            "--title" => &mut self.title,
            "--body" => &mut self.body,
            "--body-file" => &mut self.body_file,
            "--append" => &mut self.append,
            "--author" => &mut self.author,
            _ => bail!("note: {name} is no option"),
        };
        ensure!(once.is_none(), "note: {name} stands twice");
        *once = Some(value);
        Ok(())
    }
}
