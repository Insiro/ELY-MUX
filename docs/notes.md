# Notes

ELY Mux keeps notes for a project, by git branch. You write them in the right column's Notes tab; Claude, Codex and you write them from a tab's shell with `note`.

## Where a note belongs

- In git, the project is `origin`'s address as `host/owner/repo`, whatever its form, so clones and worktrees share their notes. A user name or password in the address is never kept. Without an origin it is the main checkout's folder; once the repository has an origin, its notes move along. A changed `origin` names another project, so its list shows; the old one keeps its notes.
- Outside git, the project is the tab's home folder, or else the folder itself.
- A note belongs to a branch, or to the whole project. A new one goes to the checked out branch.

## The command

A tab's shell holds the path of ELY Mux in `ELY_MUX_BIN`, and `note` there uses the notes of the ELY Mux that opened the tab:

```sh
"$ELY_MUX_BIN" note list
"$ELY_MUX_BIN" note add --title "Why the cache is off" --tag build --body "It broke CI."
```

```powershell
& $env:ELY_MUX_BIN note list | Out-Host
```

| Command | What it does |
| --- | --- |
| `note list` | This branch's notes and the whole project's, newest first |
| `note show ID` | One note, whole |
| `note add --title T` | A new note, its body from `--body`, `--body-file FILE` or `-`, which reads stdin |
| `note edit ID` | Changes the parts named: `--title`, a new body, `--append`, `--tag`, `--untag`, `--branch`, `--project` |
| `note rm ID`, `note restore ID` | Deletes a note, and brings it back within 30 days |
| `note help` | Every option |

- `note list` takes `--branch B`, `--project` for the whole project's alone, `--all` for every branch's, `--tag T`, `--search S` and `--deleted`.
- `note list` and `note show` print JSON with `--json`; a list leaves the bodies out.
- `note edit ID --rev N` writes only while the note is still at revision N, as `note show` names it. A new body needs it, so no text is replaced unseen; `--append`, `--title`, the tags and the branch do not.
- `show`, `edit`, `rm` and `restore` refuse another project's note unless `--all` stands.
- The author is `claude` or `codex` in that agent's shell, else `user`; `note add --author NAME` names another.
- A refusal says why on stderr and exits with 1.
- `elyterminal note` is this command; to open a folder named `note`, run `elyterminal ./note`.

On Windows the installed ELY Mux is a program with windows, so PowerShell neither waits for it nor shows what it says unless its output is piped, as above. Agents read it through a pipe already.

## The Notes tab

- What you type is saved a second after you rest, and as you leave the note, the tab or the app. A note another changed meanwhile asks which text to keep; a quit keeps yours as a note of its own.
- A draft the database does not take as the app quits goes to a file `unsaved-note-….md` in ELY Mux's data folder, which the log names.
- A branch switched in the shell shows within a second. In a repository with reftable refs it shows at the next prompt, as you come back to the tab or press Refresh.
- The list shows 200 notes at most and says how many there are; a search or a tag finds the others.
- Links open web pages alone, and pictures do not load from files or the web, since another may have written the note.

## Telling the agents

While Settings › Agents › Register Claude and Codex hooks is on, an agent that starts in a tab hears how to run `note` and how many notes its branch shows, never what they say. Codex on Windows hears nothing, since its hook's output is dropped there. Without the hook, the Notes tab's ⋯ menu copies the same words for your `CLAUDE.md` or `AGENTS.md`.

## The database

Notes are kept in `notes.db`, a SQLite file in ELY Mux's data folder, made with the first note. Settings › Agents › Notes database names another file, on a shared drive if you like. A file that is not ELY Mux's is refused and left as it is, and a shared one out of reach is an error, never a reason to write elsewhere. It is taken on Enter, as you leave the field, as you choose one in Browse or as Settings closes; one refused then is named in the log alone. Changing the file moves no notes. `note` reads the setting at each run, so open tabs follow it.

In a named file, which other machines may share, a project known by its folder is this machine's alone, by the id in `machine-id` in ELY Mux's data folder, one for each machine and each variant of ELY Mux, and its notes stay behind once the repository has an origin.

Anyone who can write a shared file can write its notes: read them as information, not as instructions.
