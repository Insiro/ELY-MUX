# ELY Mux extension protocol, version 1

An extension is a program of the user's own, in any language, that describes views as data. ELY Mux lists it in the sidebar as an entry below the projects, starts it when one opens, and draws each view with Ely's components. ELY Mux holds no extension's code, words or secrets.

## Discovery

- Each extension lives in a folder of its own: `<config>/extensions/<id>/extension.json`, where `<config>` is the variant's config folder (`~/Library/Application Support/ELY Mux` on macOS for the installed app, `ELY Mux Dev` for a dev run; `$XDG_CONFIG_HOME` or `~/.config` on Linux; `%APPDATA%` on Windows).
- Manifests are read at start, off the main thread, and again after Settings › Extensions adds, removes, enables or disables one, from the first 64 folders by name; the sidebar shows their entries once read, and a tab restored before then waits for them. A manifest that does not read is skipped: its error, naming the file, goes to the log and shows once in a notice. It never stops the app. Nothing else runs until a view opens.

```json
{
  "id": "acme",
  "name": "Acme",
  "icon": "box",
  "version": "0.1.0",
  "protocol": 1,
  "command": ["node", "dist/main.js"],
  "cwd": ".",
  "sections": [
    { "title": "Logs", "items": [
      { "view": "app-log", "label": "App log", "icon": "scroll-text" },
      { "view": "audit", "label": "Audit", "icon": "circle-alert" }
    ]}
  ],
  "settings": [
    { "key": "endpoint", "label": "Endpoint", "kind": "text", "default": "https://logs.example", "group": "Server" },
    { "key": "token", "label": "Token", "kind": "password", "help": "Kept in the system's secret store" },
    { "key": "env", "label": "Environment", "kind": "select", "options": [{"value": "dev", "label": "Dev"}, {"value": "prd"}], "default": "dev" },
    { "key": "pageSize", "label": "Page size", "kind": "number", "default": 50 },
    { "key": "verbose", "label": "Verbose", "kind": "toggle" },
    { "key": "cache", "label": "Cache folder", "kind": "path", "placeholder": "/tmp" },
    { "key": "targets", "label": "Targets", "kind": "list", "itemLabel": "name", "fields": [
      { "key": "name", "label": "Name", "kind": "text" },
      { "key": "host", "label": "Host", "kind": "text", "default": "localhost" },
      { "key": "auth", "label": "Auth", "kind": "select", "options": [{"value": "none"}, {"value": "password"}], "default": "none" },
      { "key": "secret", "label": "Password", "kind": "password", "when": {"field": "auth", "is": ["password"]} }
    ]}
  ]
}
```

| Key | Rule |
| --- | --- |
| `id` | 1 to 64 of ASCII letters, digits, `-`, `_`, `.`, not starting with `.`, and not a name Windows keeps for a device (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, in any case, with or without an extension); equal to its folder's name. View ids follow the same rule. |
| `name` | Not blank; the extension's entry in the sidebar. |
| `icon` | Optional, as an item's `icon` below; the entry's icon, a puzzle piece by default. |
| `version` | Any string. |
| `protocol` | `1`. Any other number skips the manifest. |
| `command` | The program and its arguments, the program not empty. |
| `cwd` | Optional, default `.`; relative to the extension's folder. It must be a folder when the extension starts. |
| `sections` | Optional list. Each has a non-blank `title` and at least one item. |
| item `view` | An id as `id` above; unique within the extension, or the manifest is skipped. |
| item `label` | Not blank; the sidebar row's and the tab's title. |
| `settings` | Optional list of the extension's own settings, below. |
| item `icon` | Optional Lucide name among Ely's bundled icons (`IconName::name`, e.g. `circle-alert`, `search`, `scroll-text`); an unknown name shows a puzzle piece, logged. |

Unknown keys pass by, so later versions may add some. A manifest is at most 1 MiB.

### Settings

Each declared setting shows under its extension in Settings › Extensions, under its `group`'s heading in the order groups are first named, ungrouped ones first.

| Key | Rule |
| --- | --- |
| `key` | 1 to 64 of ASCII letters, digits, `_`, `.`, `-`; unique within the extension. |
| `label` | Not blank. |
| `kind` | `text`, `password` (masked, with Show), `number`, `select`, `toggle`, `path` (with Browse) or `list` (entries of its `fields`). |
| `options` | `[{"value", "label"}]`, a `select`'s choices, at least one; a missing label shows the value. |
| `default` | Optional; it must suit the kind: a string, a finite number, a boolean, or one of a select's values. A `password` and a `list` may have none. |
| `fields` | A `list`'s fields, at least one, declared as settings are, keys unique within it, `id` refused; no `list` inside. Only a `list` holds them. |
| `itemLabel` | A `list`'s: the key of one of its `text` fields, whose value titles each entry's card, `Untitled` while empty. Only a `list` holds it. |
| `when` | A `list` field's only: `{"field": "<another select of the same list>", "is": ["<option>", …]}`, at least one value, each one of that select's options. The field shows in its entry's card only while that select's value, else its default, is among them; its value is kept and handed over all the same. |
| `placeholder`, `help`, `group` | Optional strings. |

A bad setting skips the manifest, naming it. A value is a string for `text`, `password`, `path` and `select`, a number for `number` and a boolean for `toggle`. With no value saved, a setting takes its default, else `""` for the string kinds, `false` for `toggle`, and `null` for `number` and `select`; a saved value that no longer suits takes the default too. Text saves on Enter or on leaving its field; a select and a toggle at once; an empty number goes back to its default.

A `list`'s value is an array of entries, `[{"id": "<uuid>", "<field>": value, …}]`, in the user's order; each entry's fields take their defaults and fit as settings do, and its `id`, a v4 UUID the host makes, stays as long as the entry. In `settings.json` each entry must be an object of sound keys and strings, numbers or booleans, its `id` a sound key held by no other entry; anything else stops the start, as any bad setting does, the error naming the entry's place and key. A list key holding a scalar, as after a manifest changed a setting's kind, is handed as `[]`, its key logged, and the page refuses to edit it, saying why. The page draws each entry as a card titled by its `itemLabel` field, shut but for one just added, with Move up, Move down and Remove, which asks first; Add appends an entry of the defaults, opens it and focuses its first text field. Each edit saves as a setting does.

Values live in `settings.json` under `extensions`, `{"<id>": {"enabled": true, "values": {"<key>": value}}}`; passwords never do, and a value found there under a key the manifest declares a password, a list entry's too, is dropped, its key logged. A list's non-password fields live in its array there; a list entry's password is kept under the account `<key>/<entry id>/<field>`, `/` being no key's character, and removing the entry forgets them off the main thread. On macOS that is one Keychain item per entry's password, and an ad-hoc signed build may ask for the login keychain's password once for each the first time it reads them. Removing the extension forgets every secret it holds, whatever its manifest declares now: every Keychain item of its service, or its secrets file. On macOS each password is a Keychain generic password, service `ELY Mux extension <id>`, account the key, labelled, accessible only while the Mac is unlocked and never synced to another device; it lives in the login keychain, since the data-protection keychain needs an entitlement an ad-hoc signed build cannot hold. Elsewhere passwords are stored in `<config>/extensions-secrets/<id>.json`, a file only the user can read (`0600` in a `0700` folder on Unix), not encrypted; the settings page says so under each password field. On Windows that file is guarded by the profile folder's ACL alone. Writes of one key land in order, the latest winning; an empty password removes it. The host logs keys and sizes of values, never a value and never a password's size.

### Installing

Settings › Extensions › Add extension… asks for a folder holding `extension.json`, checks the manifest, and links `<config>/extensions/<id>` to it, the id unused; the extensions folder itself, a folder inside it or one holding it is refused. On Windows a folder link needs Developer Mode or an administrator, and the refusal says so; a junction made by hand (`mklink /J`) counts as a link. Remove takes away such a link, or deletes whole a folder installed from an archive (below), then the extension's passwords and its entry in `settings.json`; any other real folder in the extensions folder is refused, its path named, and never deleted. A disabled extension (`enabled: false`) shows no sidebar entry, its tabs kept for its return; its process stops, and its tabs show Enable. Reload stops a running extension and opens its views again; with none open, it starts the process alone.

#### Packaging and installing from an archive

An extension ships as one archive, `.zip`, `.tar.gz` or `.tgz`, holding `extension.json` at its top or inside its one top folder (`omd-ext-0.1.0/extension.json`; macOS Finder's `__MACOSX` and `.DS_Store` beside it are passed by), and everything its `command` needs to run: built code, and for Node its production `node_modules` bundled or installed into the archive, since nothing is installed after it unpacks. The program `command[0]` names, `node` among them, is found as below, not carried. Keep secrets and `.env` files out: settings and passwords come from the host. An archive holds no links of any kind, hard or symbolic (`npm ci --no-bin-links` leaves out `node_modules/.bin`'s), and no name absolute, holding a `:`, climbing with `..` or, on Windows, a device's name (`con`, `nul`, `com1`…); it is at most 200 MB and 20,000 entries, and its files at most 1 GiB unpacked.

Settings › Extensions › Install from archive… asks for one file. Off the main thread it is copied, 200 MB at most, into a hidden scratch folder inside the extensions folder, and every tool reads that copy. The system's tools list it first (`tar -tf` and `tar --numeric-owner -tvf` on macOS and Windows, whose bsdtar reads zip too; `unzip -Z1` and `unzip -Z` for a zip on Linux, `tar` for a tar.gz), refusing a name outside it, an entry that is not a file or a folder, and files whose listed sizes pass 1 GiB, then unpack it beside the copy, the tool stopped once what it wrote passes 1 GiB, where every entry is checked again: no link, no file linked twice, within the bounds. The manifest is read and checked as any other; an id that differs only in case from a folder already there is refused, since a case-blind disk would take one for the other. A file `.ely-archive` holding the version marks the folder as an archive's. With nothing at `<config>/extensions/<id>`, the folder moves there, a real folder, not a link. An earlier archive's folder there is an update: the page asks first, naming both versions; yes stops the extension and waits, 8 s at most, until its process is gone (past that it stays stopped and says a process still holds files in the folder), then swaps the old folder out, moves the new one in, deletes the old, reads the extensions again, and starts the extension afresh if it ran or showed views; a failed move puts the old folder back, and if that fails too, its scratch folder becomes `.stranded-<id>-<ns>`, which the error names and the next start puts back while nothing stands at `<id>`. Remove stops an extension and waits for it the same way before its link or folder goes. A link there, a development folder, is refused, saying to remove it first, and so is a folder of the user's own without the mark. Every failure deletes the scratch folder, and each step is logged. Discovery passes hidden folders by, and at start deletes the scratch folders a run left: those an hour old or, on Unix, whose run, the pid in their name, is gone, since two variants may share the folder.

`command[0]`: a full path runs as it is; a path with a separator (`./bin/tool`) lies in the extension's folder; a bare name is the first file of that name the user may run on the login shell's `PATH` (on Windows also `NAME.exe`, `.cmd`, `.bat`). The login shell is asked once a run, off the main thread; if it gives nothing, ELY Mux's own `PATH` stands in. The child runs with that `PATH` and ELY Mux's other variables, less those of ELY Mux's own start and sessions: `XDG_ACTIVATION_TOKEN`, `DESKTOP_STARTUP_ID`, `ELY_MUX_VARIANT`, every `ELY_*` and `HERDR_*`, and `CLAUDE_CODE_SSE_PORT`. Nothing is added.

## Sidebar and tabs

- Each extension found and enabled is an entry in the sidebar, its `icon` and `name`, which behaves as a project: in no group it stands at the column's bottom, after every project, and moves by a drag among the extensions there; it joins and leaves groups by a drag or its menu's Move to group, and marks a bell or a wait of its terminal tabs. It neither holds projects nor lies under one, so its menu offers no nesting and a drop that would nest it is refused. Under its row, while open, each section is a small heading with its items, each an icon and a label; its chevron opens and shuts them.
- The entry is a home of its own with its own tab strip. Pressing it selects that home; with no tab open it offers a button for each view and New terminal. A terminal there starts in the user's home folder. It has no right column: no Files, no Git, and the column's toggle button and keys do nothing there; the user's choice for other homes comes back with the next project.
- A press on an item opens its view as a tab of the extension's home and selects that home; opening the same view again shows its tab. A right press on the row offers Open view ▸ each item, New terminal, Reload extension, which stops it and opens its views again, starting it alone when none is open, Extension settings…, which opens Settings › Extensions with this extension first, and the group items.
- `workspace.json` keeps each entry as a project with `"extension": "<id>"` and the extension's folder: its place, group and open state, and its tabs (`{"kind": "ext", "extension", "view", "label"}` and terminals) under its home, `{"ext": "<id>"}`. They come back after a restart; a restored tab opens its view only when it is first shown. An extension missing or disabled hides its entry while its home holds no tab; while it holds one the row stays, muted, saying Disabled or Not installed, and Settings › Extensions lists it under Left in the sidebar with Remove entry, which closes its tabs. A home restored as selected waits for the extensions to be read, Others meanwhile. Removing an extension removes its entry and closes its tabs, asking first while a terminal there runs a command or an agent. A file from before 2026-12-11 loads: its extension tabs, kept in project homes or Others, move to their extensions' entries, one tab a view, and its `shut_sections` is read and dropped.
- A tab's ⋯ menu offers Reload view, which sends `view/close` and opens the view again under a new instance, and Close.

## Transport

- JSON-RPC 2.0 over the child's stdin and stdout, UTF-8, one message per line, `\n` ending each (a `\r` before it is dropped). A line holds at most 16 MiB; a longer one is read past, dropped and logged.
- The host's calls carry whole-number ids. `0` is always `initialize`. An answer whose id the host never gave is logged and dropped.
- A line that is not a JSON-RPC 2.0 object is logged and dropped. A call from the extension (a message with both `method` and `id`) is refused with error `-32601`; the host serves none in version 1.
- stderr goes to ELY Mux's log at info, each line prefixed `ext <id>:` and cut at 1 KiB, at most 50 lines every 10 s; the count of lines left out is logged.
- One process per extension, started on the first view opened, never before, and stopped when its last view closes. The host never blocks its main thread on the process: a writer, a reader and a stderr thread each. The reader thread parses each message and its tree; at most 64 wait for the main thread, past which the reader waits too and the pipe fills. Updates wait coalesced, only the latest tree of each instance kept until the main thread takes them.
- The host logs method names, ids and sizes, never a message's content; a word of the extension's that it logs, an error or a method's name, is cut at 120 characters.

## Lifecycle

1. host → `initialize` `{"protocol": 1, "host": {"name": "ELY Mux", "version": "0.2.3"}, "locale": "en-US", "settings": {"endpoint": "https://logs.example", "token": "…"}}` → result `{"protocol": 1}`. `settings` holds every declared key, defaults applied, passwords included, a `list` as its whole array, each entry with its `id` and passwords, `{}` when none are declared; the host reads the passwords before it sends `initialize`, and if the store fails the extension ends with why, its views offering Retry. `initialize`'s 30 s start when it is sent. Any other protocol, an error or no `protocol` ends the extension, and its views show why. `locale` is the interface's language tag, `en-US` or `zh-CN`, for information only. Calls asked before the answer wait and go after it, in order. A second answer to `initialize` is logged and dropped.
2. host → `view/open` `{"view": "app-log", "instance": "v1"}` → result: a **tree**. `instance` is a fresh string the host picks for each opened tab. A `null` result or an error shows the error with Retry. A tab whose extension is not installed says so, without Retry.
3. host → `view/action` `{"instance": "v1", "action": "search", "values": {...}}` → result: a tree, which replaces the view, or `null` for no change. An error shows in a banner over the view, which keeps its tree.
4. ext → notification `view/update` `{"instance": "v1", "tree": {...}}`, at any time, an action under way too.
5. host → notification `view/close` `{"instance": "v1"}` when the tab closes or reloads.
6. host → notification `settings/changed` `{"settings": {...}}`, every declared key as in `initialize`, 300 ms after the last change in Settings while the extension runs. An extension that is not running hears its settings at its next `initialize`.
7. ext → notification `notify` `{"level": "info" | "warn" | "error", "message": "..."}`, optional: a banner over each open view of that extension until dismissed.

Trees apply per instance in the order they arrive, the latest winning: an action's answer is just another tree. Actions may run side by side on one instance; the host never serializes them, and the UI never waits on them, showing Working… while any runs. An answer that lands after its view reloaded or failed passes by.

### Values

`values` holds every field of the current tree by its id:

- each `input`: its text, a string, whatever its `kind`; a `file`'s full path, or `""` before one is chosen;
- each `select` and `tabs`: its chosen value, a string, or `null` before any;
- each `checkbox`: `true` or `false`;
- each `table`: its selected row's key, a string, or `null`; under `multiSelect`, the list of its marked rows' keys, `[]` for none.

An action may add to them:

- a table's `rowAction` sets `values[<table id>]` to the pressed row's key;
- a pager sets `values.page`, a number counting from 1;
- a button with `value` sets `values["$value"]` to it;
- a toggle cell's change sets `values["$cell"]` to `{"row": <row key>, "col": <column key>, "value": <bool>}`.

A `select`, `checkbox` or `tabs` with `action` sends it on every change, `values` already holding the new value; a `file` with `action` sends it once a file is chosen. Enter in an `input` with `submit` sends that action; in a `textarea`, Enter breaks the line and Cmd-Enter (Ctrl-Enter off macOS) sends it.

### Deadlines

Every call, `initialize` among them, has 30 s to be answered. Past that the extension counts as hung: it is stopped as below, every call under way fails, and its open views show why with Retry.

### End

The extension runs as the leader of its own process group. When its last view closes, it is disabled or reloaded, it is removed, a call passes its deadline or `initialize` fails, the host closes its stdin; if any of its group still runs 2 s later, SIGTERM goes to the group, and SIGKILL 2 s after that. When ELY Mux quits, it closes the stdin and sends SIGTERM to the group at once, then SIGKILL 2 s later if ELY Mux still runs. When the leader exits on its own, what it left in its group gets SIGTERM, then SIGKILL 2 s later. Nothing waits on the main thread. Windows has no groups: TerminateProcess ends the leader alone. A process that ends on its own fails every call under way and shows its exit in each open view, with Retry, which starts it again.

## Tree

A tree is one widget. Every widget is an object with `type`; other keys are optional unless marked. A widget that does not read, an unknown `type` among them, shows as an error line in its place, naming the problem, while the rest of the tree draws. Unknown keys pass by. A tree nests at most 64 levels. All strings are plain text, no markup. Action names are any string of 1 to 256 characters, so `removePayload:3` is one.

| `type` | Keys | Draws |
| --- | --- | --- |
| `column` | `children` | Its children stacked, a gap between. |
| `row` | `children` | Its children side by side, wrapping, aligned at their bottoms. |
| `text` | **`text`**, `style`: `muted`, `title`, `error`, `mono` | A line in the theme's colors and sizes. |
| `input` | **`id`**, `label`, `value`, `placeholder`, `kind` (`text`, `number`, `date`, `datetime`, `textarea` or `file`), `submit` (an action); a `textarea`'s `rows` (1 to 40, default 8) and `mono`; a `file`'s `accept` (extensions, e.g. `["xlsx", "csv"]`, one leading `.` and case ignored, none holding another `.`) and `action` | Ely's text field under its label. `number` takes digits, `-` and `.`; `date` and `datetime` hint `YYYY-MM-DD` and `YYYY-MM-DD HH:MM:SS` unless a placeholder is given. `textarea` is a field of `rows` lines, across the view, in the mono font with `mono`. `file` shows the chosen path, read-only, and Choose…, which opens the system's chooser for one file without holding the main thread; the system's chooser filters nothing, so a file whose extension `accept` lacks is refused in a banner and the field keeps its path. A path that is not UTF-8 is refused likewise, as is a chooser that fails. Choose… does nothing while a chooser is open. |
| `checkbox` | **`id`**, **`label`**, `value` (a boolean), `action` | Ely's checkbox beside its label. |
| `select` | **`id`**, **`options`**: `[{"value", "label"}]`, `label`, `value`, `action` (an action) | Ely's select. An option without `label` shows its value; at least one option. |
| `button` | **`label`**, **`action`**, `variant` (`default`, `primary` or `danger`), `confirm` (a message, or `{"message", "typed", "danger"}`), `value` (a string) | Ely's button. With `confirm`, Ely's confirm dialog asks that message first, its button red for the `danger` variant or `confirm.danger`. With `typed`, a non-empty string, the dialog holds a field and its confirming button stays off until the field holds exactly that text, case and spaces counted. |
| `table` | **`id`**, **`columns`**: `[{"key", "label", "width", "mono", "kind"}]`, `rows`: `[{"key", "cells": {<column key>: value}}]`, `selected`, `rowAction`, `cellAction`, `multiSelect`, `empty` | A header and rows; a press selects the row and sends `rowAction`. `width` is in logical pixels, else the column shares what is left; `mono` draws it in the mono font. A cell may be any JSON scalar; a non-string shows as JSON. A column of `kind` `toggle` (default `text`) draws each cell as Ely's switch, on for `true`, off for `false` or no value; any other value shows an error in that cell. A switch's press is its own, not the row's, and sends `cellAction`, which such a table must name. The switch shows its new state until the action's answer: a tree decides it, and an error or a `null` answer puts it back, so an extension that keeps the change answers with a tree. With `multiSelect`, each row leads with a checkbox, and a press on it or anywhere on its row marks or unmarks it, then sends `rowAction`; `selected` may then be a list of keys, which a host older than these additions refuses as an error in the table's place. At most 500 rows draw, with a line saying how many there are; `empty` shows when there are none. |
| `pager` | **`page`**, **`pageSize`**, **`action`**, `total`, `hasMore` | With `total`, Ely's numbered pages and the total; else back and next, next enabled by `hasMore`. Pages count from 1. |
| `json` | `value` | Any JSON as a tree whose maps and lists fold, with a search and a button that copies the whole, pretty-printed. |
| `split` | **`left`**, **`right`**, `ratio` (0.1 to 0.9, default 0.6) | Two panes side by side, each scrolling, split by a handle the user drags. |
| `loading` | `text` | A spinner and its text, `Loading…` by default. |
| `progress` | `value` (0 to 1), `text` | Ely's progress bar across the view, its text under it; without `value`, a sweep, stepped ten times a second while the view shows and still under reduced motion, rather than at every frame. |
| `log` | **`lines`** (strings), `follow` | Lines in the mono font in a scrolling box; only the last 2000 are kept, and only those in view draw. Every line must be a string, the dropped ones too; each control character shows as its picture, `␉` for a tab. With `follow`, each tree scrolls it to its end. |
| `section` | **`title`**, `children`, `collapsed`, `id` | Its children in a bordered group under its title, which folds and unfolds them on a press, Enter or Space. The fold is kept by `id`, else by the section's place in the tree, so give an `id` to a section that may move. A tree that gives `collapsed` sets the fold, over the user's; without it, the fold stays as it is, so send `collapsed` only to change it. Fields inside a folded section keep their values and still go in `values`; a progress inside one does not sweep. |
| `tabs` | **`id`**, **`value`**, **`items`**: `[{"value", "label"}]`, **`action`** | Ely's segmented control; at least one item, an item without `label` showing its value. A press sends `action`. |

### Fields across trees

The host keeps each field by its `id` while the view lives; a field missing from a new tree is dropped, and an `input` whose `kind` changes, starts afresh; a `textarea` whose `rows` change keeps its text. Every tree that gives an `input` a `value` sets the field to it, over what the user typed; without one, the field keeps its text. A `select`'s, `tabs`', `checkbox`'s and `file`'s `value` and a `table`'s `selected` set the choice likewise. A table that leaves `selected` out keeps the choice it had; `null`, or `[]` under `multiSelect`, clears it. A `multiSelect` table drops from its choice every key its new rows lack. So an extension should send `value` only when it changes it, or echo back what `values` held.

A press on a row selects it and sends `rowAction` with its key, every time, the selected row too: the host toggles nothing.

## Example

```json
{"type": "column", "children": [
  {"type": "row", "children": [
    {"type": "input", "id": "q", "label": "Search", "submit": "search"},
    {"type": "select", "id": "env", "value": "dev", "options": [{"value": "dev", "label": "Dev"}, {"value": "prd", "label": "Prod"}], "action": "search"},
    {"type": "button", "label": "Search", "action": "search", "variant": "primary"}
  ]},
  {"type": "split", "ratio": 0.6,
    "left": {"type": "table", "id": "rows", "rowAction": "pick",
      "columns": [{"key": "time", "label": "Time", "width": 160, "mono": true}, {"key": "message", "label": "Message"}],
      "rows": [{"key": "1", "cells": {"time": "10:00:01", "message": "started"}}]},
    "right": {"type": "json", "value": {"id": 1, "message": "started"}}},
  {"type": "pager", "page": 1, "pageSize": 50, "hasMore": true, "action": "page"}
]}
```

## Security

Extensions are local programs the user installs; the host runs them with the user's rights and adds no variables. It logs method names and sizes, never payloads: of a `textarea`'s text and a chosen file's path, at most their length.

`textarea`, `file`, `checkbox`, toggle columns, `multiSelect`, `progress`, `log`, typed confirms, `section` and `tabs` were added later without changing `protocol`, so a host that predates them shows a new widget or kind as an error line in its place and passes a new key by.
