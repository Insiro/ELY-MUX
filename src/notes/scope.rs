//! Which project and branch a folder's notes belong to, the same for the panel and `note`.

use std::{io::ErrorKind, path::Path};

use anyhow::Context as _;

use super::Database;
use crate::{git, identity};

/// A folder's project key and branch.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    /// `host/owner/repo` of origin, else `path:` and the main checkout or the folder.
    pub project: String,
    /// The path key an origin's project had before it gained that origin.
    pub former: Option<String>,
    /// None when HEAD is detached, or outside git.
    pub branch: Option<String>,
}

/// What a project's key begins with when a folder names it.
const PATH: &str = "path:";

fn path_key(path: &Path) -> String {
    format!("{PATH}{}", path.display())
}

impl Scope {
    /// The scope as `database` keys it: other machines write in one the settings name, so a folder's key there is this machine's.
    pub fn within(self, database: &Database) -> anyhow::Result<Self> {
        match database.named {
            true => self.apart(|| machine(&identity::data_dir()?)),
            false => Ok(self),
        }
    }

    /// The scope keyed for `machine`, with no former key, so no notes of another machine move.
    pub fn apart(
        mut self,
        machine: impl FnOnce() -> anyhow::Result<String>,
    ) -> anyhow::Result<Self> {
        self.former = None;
        if let Some(path) = self.project.strip_prefix(PATH) {
            self.project = format!("{PATH}{}:{path}", machine()?);
        }
        Ok(self)
    }
}

/// This machine's id, kept in `folder` and made at its first use.
pub fn machine(folder: &Path) -> anyhow::Result<String> {
    let file = folder.join("machine-id");
    if !file.exists() {
        let id = crate::projects::claude::new_id();
        let mine = folder.join(format!("machine-id-{id}"));
        crate::atomic::write_private(&mine, &id, "notes")?;
        // A link never replaces, so of two that start at once the first one's id stands.
        let linked = std::fs::hard_link(&mine, &file);
        if let Err(error) = std::fs::remove_file(&mine) {
            log::warn!("notes: cannot remove {}: {error}", mine.display());
        }
        match linked {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                log::debug!("notes: {} takes no link: {error}", folder.display());
                crate::atomic::write_private(&file, &id, "notes")?;
            }
            _ => {}
        }
    }
    let id = std::fs::read_to_string(&file)
        .with_context(|| format!("notes: cannot read {}", file.display()))?;
    anyhow::ensure!(!id.is_empty(), "notes: {} is empty", file.display());
    Ok(id)
}

/// The scope of `folder`; outside git, `home`, its tab's home folder, stands for each folder under it.
pub fn of(folder: &Path, home: Option<&Path>) -> anyhow::Result<Scope> {
    if let Some(place) = git::place(folder)? {
        let path = path_key(&place.main);
        return Ok(match place.origin.as_deref().and_then(origin_key) {
            Some(project) => Scope {
                project,
                former: Some(path),
                branch: place.branch,
            },
            None => Scope {
                project: path,
                former: None,
                branch: place.branch,
            },
        });
    }
    let folder = git::resolved(folder)?;
    // A home that is gone holds no folder.
    let home = home
        .and_then(|home| git::resolved(home).ok())
        .filter(|home| folder.starts_with(home));
    Ok(Scope {
        project: path_key(home.as_deref().unwrap_or(&folder)),
        former: None,
        branch: None,
    })
}

/// `host/owner/repo` of a remote's URL, whatever its form, its user, password, port and query dropped; none for a local path.
pub fn origin_key(url: &str) -> Option<String> {
    let url = url.trim();
    let (rest, scp) = match url.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("file") => return None,
        Some((_, rest)) => (rest, false),
        None => (url, true),
    };
    // All before the last @ goes, so an unescaped password never stays.
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = if scp {
        let (host, path) = rest.split_once(':')?;
        // A path's colon, or a Windows drive's.
        if host.contains(['/', '\\']) || (host.len() == 1 && rest.len() == url.len()) {
            return None;
        }
        (host, path)
    } else {
        let (authority, path) = rest.split_once('/')?;
        let host = match authority.strip_prefix('[') {
            Some(inside) => inside.split_once(']')?.0,
            None => authority.split(':').next()?,
        };
        (host, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if host.is_empty() || parts.is_empty() {
        return None;
    }
    Some(format!("{}/{}", host.to_ascii_lowercase(), parts.join("/")))
}
