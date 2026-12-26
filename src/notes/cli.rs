//! `elyterminal note`: a project's notes from a tab's shell, for agents and the user alike.

use std::{
    ffi::OsString,
    io::{self, Read as _, Write as _},
    path::Path,
};

use anyhow::{Context as _, bail, ensure};

use super::{Database, Draft, Edited, Filter, Id, Note, Reach, Scope, Store, scope};
use crate::usage::time::{self, Age};

mod options;

use options::Options;

/// The command's word after the program.
pub const WORD: &str = "note";

pub const HELP: &str = "\
Notes of this project, kept by git branch.

note list [--branch B | --project | --all] [--tag T]... [--search S] [--deleted] [--json]
    This branch's notes and the whole project's, newest first.
    --branch B: branch B's alone. --project: the whole project's alone. --all: every branch's.
note show ID [--json]
note add --title T [--tag T]... [--branch B | --project] [--body TEXT | --body-file FILE | -]
    Written to this branch unless --branch or --project says otherwise; - reads the body from stdin.
note edit ID [--title T] [--body TEXT | --body-file FILE | -] [--append TEXT]
             [--tag T]... [--untag T]... [--branch B | --project] [--rev N]
    --rev N: only while the note is at revision N, as note show names it, else nothing is written.
    A new body needs --rev, so it replaces no text unseen; the other changes do not.
note rm ID
note restore ID
    A deleted note can come back for 30 days; note list --deleted names them.
note help

add takes --author NAME; without it the author is the agent whose shell this is, else user.
show, edit, rm and restore take a note of another project only with --all.
Bodies are Markdown.
";

/// Runs `note` when `args` name it, before any window; its exit code, none for another command.
pub fn run(args: &[OsString]) -> Option<i32> {
    if args.get(1).is_none_or(|word| word != WORD) {
        return None;
    }
    // stdout is the answer's alone.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let answered = super::identified().and_then(|_| answer(&args[2..]));
    Some(match answered.and_then(|text| print(&text)) {
        Ok(()) => 0,
        Err(error) => {
            // Nowhere is left to tell of a stderr that fails.
            let _ = writeln!(io::stderr(), "{error:#}");
            1
        }
    })
}

/// Writes `text` out; a reader that left early is no failure.
fn print(text: &str) -> anyhow::Result<()> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        done => done.context("note: the answer cannot be written"),
    }
}

/// The folder's scope in `database` as `note` sees it, its tab's home counted.
fn here(database: &Database) -> anyhow::Result<Scope> {
    let folder = std::env::current_dir().context("note: this folder cannot be read")?;
    let home = std::env::var_os(super::HOME).filter(|home| !home.is_empty());
    scope::of(&folder, home.as_deref().map(Path::new))?.within(database)
}

/// Who writes: the agent whose shell this is, by the variable each sets in its own, else the user.
fn author() -> &'static str {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    match (set("CLAUDECODE"), set("CODEX_THREAD_ID")) {
        (true, _) => "claude",
        (_, true) => "codex",
        _ => "user",
    }
}

fn answer(args: &[OsString]) -> anyhow::Result<String> {
    let mut words = Vec::new();
    for arg in args {
        let word = arg.to_str().map(str::to_string);
        words.push(word.with_context(|| format!("note: {arg:?} is not UTF-8"))?);
    }
    let Some((command, rest)) = words.split_first() else {
        bail!("note: no command; run note help");
    };
    type Run = fn(Options) -> anyhow::Result<String>;
    let (shape, run): (_, Run) = match command.as_str() {
        "help" | "-h" | "--help" => return Ok(HELP.into()),
        "list" => (options::LIST, list),
        "show" => (options::SHOW, show),
        "add" => (options::ADD, add),
        "edit" => (options::EDIT, edit),
        "rm" => (options::MARK, |options| {
            mark(options, "deleted", Store::remove)
        }),
        "restore" => (options::MARK, |options| {
            mark(options, "restored", Store::restore)
        }),
        other => bail!("note: {other:?} is no command; run note help"),
    };
    match Options::read(rest, &shape)? {
        Some(options) => run(options),
        None => Ok(HELP.into()),
    }
}

fn list(options: Options) -> anyhow::Result<String> {
    let database = super::configured()?;
    let scope = here(&database)?;
    let reach = match (&options.branch, options.project, options.all) {
        (Some(branch), false, false) => Reach::Branch(branch.clone()),
        (None, true, false) => Reach::Project,
        (None, false, true) => Reach::All,
        (None, false, false) => Reach::With(scope.branch.clone()),
        _ => bail!("note: --branch, --project and --all exclude each other"),
    };
    let filter = Filter {
        reach,
        tags: options.tags,
        search: options.search.unwrap_or_default(),
        deleted: options.deleted,
    };
    let notes = match Store::read(&database)? {
        Some(mut store) => {
            store.adopt(&scope, time::now())?;
            store.list(&scope.project, &filter)?
        }
        None => Vec::new(),
    };
    if options.json {
        let mut listed = serde_json::to_value(&notes)?;
        for note in listed.as_array_mut().into_iter().flatten() {
            note.as_object_mut().map(|note| note.remove("body"));
        }
        return Ok(format!("{}\n", serde_json::to_string_pretty(&listed)?));
    }
    if notes.is_empty() {
        return Ok("no notes\n".into());
    }
    let now = time::now();
    Ok(notes.iter().map(|note| line(note, now)).collect())
}

/// `text` on one line, its control characters shown as spaces, so none acts on the terminal.
fn plain(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn place(note: &Note) -> String {
    note.branch.as_deref().map_or("project".into(), plain)
}

fn line(note: &Note, now: i64) -> String {
    let ago = match time::age(now, note.updated) {
        Age::Now => "now".into(),
        Age::Minutes(n) => format!("{n}m ago"),
        Age::Hours(n) => format!("{n}h ago"),
        Age::Days(n) => format!("{n}d ago"),
    };
    let tags: String = note
        .tags
        .iter()
        .map(|tag| format!(" #{}", plain(tag)))
        .collect();
    let (title, author) = (plain(&note.title), plain(&note.author));
    let place = place(note);
    format!("{}  [{place}]  {title}{tags}  ({author}, {ago})\n", note.id)
}

/// The store, which must be there, and the note `options` name in it, refused when another project's unless `--all` stands.
fn named(options: &Options) -> anyhow::Result<(Store, Note)> {
    let id = options.id.context("note: no note's id given")?;
    let missing = || format!("note: this project has no note {id}");
    let database = super::configured()?;
    let mut store = Store::read(&database)?.with_context(missing)?;
    if options.all {
        let note = store.get(id)?.with_context(missing)?;
        return Ok((store, note));
    }
    let scope = here(&database)?;
    store.adopt(&scope, time::now())?;
    let note = store.get(id)?.with_context(missing)?;
    ensure!(
        note.project == scope.project,
        "note: note {id} belongs to another project; --all takes it anyway"
    );
    Ok((store, note))
}

fn show(options: Options) -> anyhow::Result<String> {
    let (_, note) = named(&options)?;
    if options.json {
        return Ok(format!("{}\n", serde_json::to_string_pretty(&note)?));
    }
    let text = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
    let body = note.body.replace("\r\n", "\n").replace(text, " ");
    let gone = if note.deleted.is_some() {
        ", deleted"
    } else {
        ""
    };
    Ok(format!(
        "{}revision {}{gone}\n\n{}\n",
        line(&note, time::now()),
        note.revision,
        body.trim_end_matches('\n')
    ))
}

fn stdin() -> anyhow::Result<String> {
    let mut text = String::new();
    let limit = super::BODY as u64 + 1;
    io::stdin()
        .lock()
        .take(limit)
        .read_to_string(&mut text)
        .context("note: the body on stdin is not UTF-8 text")?;
    Ok(text)
}

/// The body `options` give, none when they give none.
fn body(options: &Options) -> anyhow::Result<Option<String>> {
    let text = match (&options.body, &options.body_file, options.dash) {
        (None, None, false) => return Ok(None),
        (Some(text), None, false) if text != "-" => text.clone(),
        (None, Some(file), false) if file != "-" => std::fs::read_to_string(file)
            .with_context(|| format!("note: the body cannot be read from {file}"))?,
        (None, None, true) | (Some(_), None, false) | (None, Some(_), false) => stdin()?,
        _ => bail!("note: --body, --body-file and - exclude each other"),
    };
    Ok(Some(text))
}

/// Where `options` put a note, none when they do not say.
fn target(options: &Options) -> anyhow::Result<Option<Option<String>>> {
    match (&options.branch, options.project) {
        (Some(_), true) => bail!("note: --branch and --project exclude each other"),
        (Some(branch), false) if branch.trim().is_empty() => bail!("note: --branch names none"),
        (Some(branch), false) => Ok(Some(Some(branch.clone()))),
        (None, true) => Ok(Some(None)),
        (None, false) => Ok(None),
    }
}

fn titled(title: &str) -> anyhow::Result<()> {
    ensure!(!title.trim().is_empty(), "note: the title is empty");
    Ok(())
}

fn add(options: Options) -> anyhow::Result<String> {
    let title = options.title.clone().context("note: add needs --title")?;
    titled(&title)?;
    let place = target(&options)?;
    let body = body(&options)?.unwrap_or_default();
    let author = options.author.as_deref().unwrap_or(author()).trim();
    ensure!(!author.is_empty(), "note: --author names none");
    let database = super::configured()?;
    let scope = here(&database)?;
    let mut store = Store::write(&database)?;
    let now = time::now();
    store.adopt(&scope, now)?;
    let draft = Draft {
        title,
        body,
        tags: options.tags,
        branch: place.unwrap_or(scope.branch),
    };
    let note = store.add(&scope.project, &draft, author, now)?;
    Ok(done(&note, "added"))
}

fn done(note: &Note, word: &str) -> String {
    let (id, place, revision) = (note.id, place(note), note.revision);
    format!("note {id} {word} [{place}], revision {revision}\n")
}

fn edit(options: Options) -> anyhow::Result<String> {
    if let Some(title) = &options.title {
        titled(title)?;
    }
    let place = target(&options)?;
    let body = body(&options)?;
    ensure!(
        body.is_none() || options.append.is_none(),
        "note: --append and a new body exclude each other"
    );
    ensure!(
        body.is_none() || options.revision.is_some(),
        "note: a new body needs --rev N, the revision note show names; --append needs none"
    );
    let tagged = !options.tags.is_empty() || !options.untags.is_empty();
    let asked = options.title.is_some() || options.append.is_some() || tagged;
    ensure!(
        asked || place.is_some() || body.is_some(),
        "note: edit was given nothing to change"
    );
    let (mut store, Note { id, .. }) = named(&options)?;
    let untags: Vec<String> = super::tidy(&options.untags)
        .iter()
        .map(|tag| tag.to_lowercase())
        .collect();
    let edited = store.edit(id, options.revision, time::now(), |draft| {
        if let Some(title) = options.title {
            draft.title = title;
        }
        if let Some(body) = body {
            draft.body = body;
        }
        if let Some(more) = options.append {
            if !draft.body.is_empty() && !draft.body.ends_with('\n') {
                draft.body.push('\n');
            }
            draft.body.push_str(&more);
        }
        if let Some(place) = place {
            draft.branch = place;
        }
        draft
            .tags
            .retain(|tag| !untags.contains(&tag.to_lowercase()));
        draft.tags.extend(options.tags);
    })?;
    match edited {
        Edited::Saved(note) => Ok(done(&note, "saved")),
        Edited::Conflict(note) => bail!(
            "note: note {id} is at revision {}, not {}; nothing was written, read it again",
            note.revision,
            options.revision.unwrap_or_default()
        ),
    }
}

fn mark(
    options: Options,
    word: &str,
    change: fn(&mut Store, Id, i64) -> anyhow::Result<Note>,
) -> anyhow::Result<String> {
    let (mut store, Note { id, .. }) = named(&options)?;
    let note = change(&mut store, id, time::now())?;
    Ok(done(&note, word))
}
