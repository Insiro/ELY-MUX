# ELY Mux extension protocol, version 1

An extension is a program of the user's own, in any language, that describes views as data. ELY Mux lists its views in the sidebar, starts it when one opens, and draws each view with Ely's components. ELY Mux holds no extension's code, words or secrets.

## Discovery

- Each extension lives in a folder of its own: `<config>/extensions/<id>/extension.json`, where `<config>` is the variant's config folder (`~/Library/Application Support/ELY Mux` on macOS for the installed app, `ELY Mux Dev` for a dev run; `$XDG_CONFIG_HOME` or `~/.config` on Linux; `%APPDATA%` on Windows).
- Manifests are read once, at start. A manifest that does not read is skipped: its error, naming the file, goes to the log and shows once in a notice. It never stops the app. Nothing else runs until a view opens.

```json
{
  "id": "acme",
  "name": "Acme",
  "version": "0.1.0",
  "protocol": 1,
  "command": ["node", "dist/main.js"],
  "cwd": ".",
  "sections": [
    { "title": "Logs", "items": [
      { "view": "app-log", "label": "App log", "icon": "scroll-text" },
      { "view": "audit", "label": "Audit", "icon": "circle-alert" }
    ]}
  ]
}
```

| Key | Rule |
| --- | --- |
| `id` | 1 to 64 of ASCII letters, digits, `-`, `_`, `.`, not starting with `.`; equal to its folder's name. |
| `name` | Not blank. |
| `version` | Any string. |
| `protocol` | `1`. Any other number skips the manifest. |
| `command` | The program and its arguments, the program not empty. |
| `cwd` | Optional, default `.`; relative to the extension's folder. It must be a folder when the extension starts. |
| `sections` | Optional list. Each has a non-blank `title` and at least one item. |
| item `view` | An id as `id` above; unique within the extension. |
| item `label` | Not blank; the sidebar row's and the tab's title. |
| item `icon` | Optional Lucide name among Ely's bundled icons (`IconName::name`, e.g. `circle-alert`, `search`, `scroll-text`); an unknown name shows a puzzle piece, logged. |

Unknown keys pass by, so later versions may add some. A manifest is at most 1 MiB.

`command[0]`: a full path runs as it is; a path with a separator (`./bin/tool`) lies in the extension's folder; a bare name is the first file of that name on the login shell's `PATH` (on Windows also `NAME.exe`, `.cmd`, `.bat`). The login shell is asked once a run, off the main thread; if it gives nothing, ELY Mux's own `PATH` stands in. The child runs with that `PATH`, ELY Mux's other variables unchanged, and nothing added.

## Sidebar and tabs

- Below the projects, each manifest section is a collapsible heading with its items, each an icon and a label. Whether a section is shut is kept in `workspace.json`'s `shut_sections`, as `id#place`.
- A press on an item opens an extension tab in the selected home's tab strip, titled by the item's label. Opening the same view in the same home again shows its tab.
- Tabs are kept in `workspace.json` (`{"kind": "ext", "extension", "view", "label"}`) and come back after a restart; a restored tab opens its view only when it is first shown.
- A tab's ⋯ menu offers Reload view, which sends `view/close` and opens the view again under a new instance, and Close.

## Transport

- JSON-RPC 2.0 over the child's stdin and stdout, UTF-8, one message per line, `\n` ending each (a `\r` before it is dropped). A line holds at most 16 MiB; a longer one is read past, dropped and logged.
- The host's calls carry whole-number ids. `0` is always `initialize`. An answer whose id the host never gave is logged and dropped.
- A line that is not a JSON-RPC 2.0 object is logged and dropped. A call from the extension (a message with both `method` and `id`) is refused with error `-32601`; the host serves none in version 1.
- stderr goes to ELY Mux's log at info, each line prefixed `ext <id>:`, at most 50 lines every 10 s; the count of lines left out is logged.
- One process per extension, started on the first view opened, never before. The host never blocks its main thread on the process: a writer, a reader and a stderr thread each.
- The host logs method names, ids and sizes, never a message's content.

## Lifecycle

1. host → `initialize` `{"protocol": 1, "host": {"name": "ELY Mux", "version": "0.2.3"}, "locale": "en-US"}` → result `{"protocol": 1}`. Any other protocol, an error or no `protocol` ends the extension, and its views show why. `locale` is the interface's language tag, `en-US` or `zh-CN`, for information only. Calls asked before the answer wait and go after it, in order.
2. host → `view/open` `{"view": "app-log", "instance": "v1"}` → result: a **tree**. `instance` is a fresh string the host picks for each opened tab. A `null` result or an error shows the error with Retry.
3. host → `view/action` `{"instance": "v1", "action": "search", "values": {...}}` → result: a tree, which replaces the view, or `null` for no change. An error shows in a banner over the view, which keeps its tree.
4. ext → notification `view/update` `{"instance": "v1", "tree": {...}}`, at any time, an action under way too.
5. host → notification `view/close` `{"instance": "v1"}` when the tab closes or reloads.
6. ext → notification `notify` `{"level": "info" | "warn" | "error", "message": "..."}`, optional: a banner over each open view of that extension until dismissed.

Trees apply per instance in the order they arrive, the latest winning: an action's answer is just another tree. Actions may run side by side on one instance; the host never serializes them, and the UI never waits on them, showing Working… while any runs. An answer that lands after its view reloaded or failed passes by.

### Values

`values` holds every field of the current tree by its id:

- each `input`: its text, a string, whatever its `kind`;
- each `select`: its chosen value, a string, or `null` before any;
- each `table`: its selected row's key, a string, or `null`.

An action may add to them:

- a table's `rowAction` sets `values[<table id>]` to the pressed row's key;
- a pager sets `values.page`, a number counting from 1;
- a button with `value` sets `values["$value"]` to it.

A `select` with `action` sends it on every change, `values` already holding the new choice. Enter in an `input` with `submit` sends that action.

### End

The process stops when ELY Mux quits or after `initialize` fails: the host closes its stdin, and if it still runs 2 s later, sends SIGTERM to its process group (TerminateProcess on Windows). Nothing waits on the main thread, so a host that quits sooner leaves the closed stdin as the only signal. A process that ends on its own fails every call under way and shows its exit in each open view, with Retry, which starts it again.

## Tree

A tree is one widget. Every widget is an object with `type`; other keys are optional unless marked. A widget that does not read, an unknown `type` among them, shows as an error line in its place, naming the problem, while the rest of the tree draws. Unknown keys pass by. A tree nests at most 64 levels. All strings are plain text, no markup. Action names are any string of 1 to 256 characters, so `removePayload:3` is one.

| `type` | Keys | Draws |
| --- | --- | --- |
| `column` | `children` | Its children stacked, a gap between. |
| `row` | `children` | Its children side by side, wrapping, aligned at their bottoms. |
| `text` | **`text`**, `style`: `muted`, `title`, `error`, `mono` | A line in the theme's colors and sizes. |
| `input` | **`id`**, `label`, `value`, `placeholder`, `kind`: `text`, `number`, `date`, `datetime`, `submit` | Ely's text field under its label. `number` takes digits, `-` and `.`; `date` and `datetime` hint `YYYY-MM-DD` and `YYYY-MM-DD HH:MM:SS` unless a placeholder is given. |
| `select` | **`id`**, **`options`**: `[{"value", "label"}]`, `label`, `value`, `action` | Ely's select. An option without `label` shows its value; at least one option. |
| `button` | **`label`**, **`action`**, `variant`: `default`, `primary`, `danger`, `confirm`, `value` | Ely's button. With `confirm`, Ely's confirm dialog asks that message first, its button red for `danger`. |
| `table` | **`id`**, **`columns`**: `[{"key", "label", "width", "mono"}]`, `rows`: `[{"key", "cells": {<column key>: value}}]`, `selected`, `rowAction`, `empty` | A header and rows; a press selects the row and sends `rowAction`. `width` is in logical pixels, else the column shares what is left; `mono` draws it in the mono font. A cell may be any JSON scalar; a non-string shows as JSON. At most 500 rows draw, with a line saying how many there are; `empty` shows when there are none. |
| `pager` | **`page`**, **`pageSize`**, **`action`**, `total`, `hasMore` | With `total`, Ely's numbered pages and the total; else back and next, next enabled by `hasMore`. Pages count from 1. |
| `json` | `value` | Any JSON as a tree whose maps and lists fold, with a search and a button that copies the whole, pretty-printed. |
| `split` | **`left`**, **`right`**, `ratio` (0.1 to 0.9, default 0.6) | Two panes side by side, each scrolling, split by a handle the user drags. |
| `loading` | `text` | A spinner and its text, `Loading…` by default. |

### Fields across trees

The host keeps each field by its `id` while the view lives. When a tree gives an `input` a `value`, the field takes it; without one, the field keeps what the user typed. A `select`'s `value` and a `table`'s `selected` set the choice likewise; a table without `selected` has none. So an extension that echoes `values` back keeps the user's text, and one that sends a new `value` replaces it.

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

Extensions are local programs the user installs; the host runs them with the user's rights and adds no variables. It logs method names and sizes, never payloads.
