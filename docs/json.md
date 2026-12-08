# chatkeep JSON output

`--json` makes chatkeep print exactly one JSON document on stdout, for apps and scripts that run
the `chatkeep` binary as a subprocess. This file is the contract: field names are snake_case and
stable, and every command an app may call is described below with its exact `data` shape.

```bash
chatkeep ls --json
chatkeep --json mv -n ~/old/app ~/new/app
```

`--json` is a global flag: it may stand anywhere before a `--`. Without it, every command prints
text exactly as before.

## What `--json` changes

- **One document on stdout.** The document is one line of JSON followed by a newline. Nothing
  else is written to stdout: no tables, spinners, progress bars, colors, banners, update notices,
  or hint lines. stderr can still carry a warning line (for example when the index cannot be
  opened); never parse stderr.
- **It never asks.** A run with `--json` is never interactive, also in a terminal. A command that
  would ask for a missing argument, or show a picker, fails with `missing_argument` instead.
- **Writes need `-n` or `-y`.** A command that changes data and takes `-y` fails with
  `needs_confirmation` unless it gets `-n` (show the plan, change nothing) or `-y` (run it). See
  [Writes](#writes).
- **History.** Every write that a run without `--json` logs in chatkeep's command log is logged
  the same way: the [writes](#writes) that take `-y`, `claude accounts name`,
  `claude sync auto on|off`, and `cursor cache scan` (it rewrites the index), each only when it is
  no dry run. The queue commands are not logged, as without `--json`. Read commands (`ls`, `ls ID`,
  `stats`, `cursor cache stats`, `cursor cache scan -n`, and the `claude` read commands) are not
  logged, unlike a text run, so an app that polls does not fill the log.

## Envelope

### Success

```json
{
  "ok": true,
  "command": "ls",
  "dry_run": false,
  "results": [
    { "tool": "claude", "data": {} },
    { "tool": "cursor", "data": {} }
  ]
}
```

| Field     | Type   | Meaning                                                        |
| --------- | ------ | -------------------------------------------------------------- |
| `ok`      | bool   | Always `true`.                                                 |
| `command` | string | The command's words, see [Command names](#command-names).      |
| `dry_run` | bool   | `true` when `-n` was given.                                    |
| `results` | array  | One entry per tool the command ran for, in the order they ran. |

Each result is `{"tool": "cursor" | "claude" | null, "data": {...}}`.

**The `tool` rule:** `tool` names the tool whose data the result is about. Commands that run per
tool (`ls`, `stats`, `mv`, `cp`, `rm`, `split`, `combine`, `export`, `import`) give one result
per tool they ran for; with both tools that is Claude Code first, then Cursor. Every
`chatkeep cursor ...` command gives one result with `"cursor"`, every `chatkeep claude ...`
command one with `"claude"`. Commands about chatkeep's own state (`history`, every `queue`
command, `--version`) give one result with `null`.

### Error

```json
{
  "ok": false,
  "command": "mv",
  "error": {
    "kind": "tool_running",
    "message": "Cursor is running: default (Cursor, pid 4242).",
    "hint": "Queue it with: chatkeep queue add -- mv -y /Users/me/old/app /Users/me/new/app",
    "queue_args": ["mv", "-y", "/Users/me/old/app", "/Users/me/new/app"],
    "reason": null
  },
  "results": []
}
```

| Field              | Type           | Meaning                                                                                                                                                    |
| ------------------ | -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ok`               | bool           | Always `false`.                                                                                                                                            |
| `command`          | string or null | The command's words; `null` when the arguments could not be parsed.                                                                                        |
| `error.kind`       | string         | One of the [error kinds](#error-kinds).                                                                                                                    |
| `error.message`    | string         | What went wrong, in one line, for people.                                                                                                                  |
| `error.hint`       | string or null | What to do about it, for people.                                                                                                                           |
| `error.queue_args` | array or null  | Only with `tool_running`: the arguments `queue add` would store, see below.                                                                                |
| `error.reason`     | string or null | Only with `failed`, for the refusals listed under [Reasons](#reasons): why, as a word that stays the same when the message is worded anew. Null otherwise. |
| `results`          | array          | The parts that finished before the error, in the result shape above. Usually empty.                                                                        |

`results` is not empty in two cases: a command that ran for both tools and failed in its Cursor
part after its Claude Code part was done (the Claude Code result is there), and `queue execute`,
whose result describes every entry also when the run stopped early.

### Exit codes

| Code | When                                                       |
| ---- | ---------------------------------------------------------- |
| `0`  | `ok` is `true`.                                            |
| `1`  | Any error except the two below.                            |
| `2`  | `usage`: the arguments could not be parsed.                |
| `75` | `tool_running`: Cursor or Claude Code still uses the data. |

### Error kinds

| Kind                  | Meaning                                                                                                                                                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `usage`               | clap could not parse the arguments: an unknown command or flag, a bad value. `command` is `null`. Also for a `queue add` whose stored command does not parse.                                                                               |
| `missing_argument`    | The command needs something a terminal would have asked for: an argument, a pick from a list, or `--profile` when several Cursor installations hold the project. The message names it. Also `claude gateway set-key` with nothing on stdin. |
| `needs_confirmation`  | A write command got neither `-n` nor `-y`.                                                                                                                                                                                                  |
| `tool_running`        | Cursor is open, or a Claude Code session or the Claude desktop app uses the chats. Nothing was changed by the part that hit it.                                                                                                             |
| `unsupported_in_json` | The command has no JSON output: `update`, `uninstall`, `github`, `help` (and `-h`), `claude sync watch`, `claude gateway serve`, `__refresh-index`.                                                                                         |
| `failed`              | Anything else: no project matches, an archive is broken, a refused combination of flags. Read `message`. Some carry a [`reason`](#reasons).                                                                                                 |

**Queueing a blocked command.** With `tool_running`, `queue_args` is non-null when the command
can be queued: run `chatkeep --json queue add -- <queue_args...>` and run
`chatkeep --json queue execute -y` once the tool is closed. `queue_args` is the command as it was
given (without `--json`). When its Claude Code part already ran, `--tool cursor` is added so the
queue runs only Cursor's part: it goes before the first `--` (or replaces the value of a `--tool`
already given), so positionals after `--` stay positionals. For example
`mv -y -- /x/a /x/b` gives `["mv", "-y", "--tool", "cursor", "--", "/x/a", "/x/b"]`. A
`queue execute` that stops after an entry's Claude Code part stores the entry's command the
same way. `queue_args` is `null` when `queue execute` itself was blocked: the entries are
already queued.

### Reasons

Some refusals of kind `failed` are worth telling apart without reading `message`. They carry a
`reason`; every other error has `reason` null. New values may be added, so show an unknown one
as the plain `failed` it also is.

| Command                                               | `reason`               | When                                                                                                                                                                                                                  |
| ----------------------------------------------------- | ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `claude sync decide`                                  | `conflict_changed`     | A conflict named with `--expect` is not as it was shown any more, or is no conflict now. Nothing changed.                                                                                                             |
| `claude sync restore-environments`                    | `app_running`          | The Claude desktop app is running. Quit it and run the command again.                                                                                                                                                 |
| `claude sync restore-environments`                    | `storage_in_use`       | Another program has the app's page storage open, though the app itself is not running. Quit that program and run the command again.                                                                                   |
| `claude sync restore-environments`                    | `processes_unknown`    | chatkeep could not check whether the Claude desktop app is running: the running programs could not be read. Nothing changed.                                                                                          |
| `claude sync restore-environments`                    | `no_environments`      | The desktop app keeps no saved environments on this computer, so there is nothing to put back.                                                                                                                        |
| `claude sync restore-environments`                    | `no_backup`            | chatkeep has made no backup of the saved environments yet.                                                                                                                                                            |
| `claude sync restore-environments`                    | `backup_changed`       | The backup `--backup ID` named is not the newest backup any more: a newer one was made, or the named one was removed. Nothing changed.                                                                                |
| `claude gateway ...`                                  | `unknown_connector`    | No gateway connector has that key or name.                                                                                                                                                                            |
| `claude gateway add`                                  | `bad_address`          | The address is no web address, not https (http only for this computer), or holds a user name, password or `#` part.                                                                                                   |
| `claude gateway add`, `rename`                        | `bad_name`             | A name has 1 to 100 characters and no line breaks.                                                                                                                                                                    |
| `claude gateway add`, `rename`                        | `name_taken`           | Another gateway connector has that name.                                                                                                                                                                              |
| `claude gateway add`                                  | `duplicate_address`    | The list has that address already.                                                                                                                                                                                    |
| `claude gateway add`, `sign-in`, `set-key`, `refresh` | `unreachable`          | The server (or its sign-in service) does not answer.                                                                                                                                                                  |
| `claude gateway add`, `set-key`, `refresh`            | `bad_answer`           | The server answered with an error, or not like an MCP server.                                                                                                                                                         |
| `claude gateway sign-in`                              | `no_sign_in`           | The server offers no way for chatkeep to sign in by itself: no sign-in metadata, no registration, or no PKCE. Ask the user for a key (`set-key`) instead.                                                             |
| `claude gateway sign-in`                              | `sign_in_refused`      | The user or the sign-in service refused the sign-in, or the service refused to finish it.                                                                                                                             |
| `claude gateway sign-in`                              | `sign_in_failed`       | The sign-in service did something chatkeep does not trust or cannot use: it points at another server, its answer came from another service (`iss`), it did not register chatkeep, or the browser could not be opened. |
| `claude gateway sign-in`                              | `sign_in_timeout`      | The sign-in was not finished within `--wait`.                                                                                                                                                                         |
| `claude gateway set-key`                              | `key_refused`          | The server refused the key. Nothing was kept.                                                                                                                                                                         |
| `claude gateway set-key`                              | `bad_key`              | What came on stdin has spaces or line breaks in it, or is longer than 8 KiB.                                                                                                                                          |
| `claude gateway refresh KEY`                          | `sign_in_needed`       | The connector is not signed in, or its sign-in ran out and could not be renewed.                                                                                                                                      |
| `claude gateway tools`                                | `unknown_tool`         | The server did not list a tool of that name. `refresh` reads the list again.                                                                                                                                          |
| `claude gateway uninstall`                            | `config_unreadable`    | The app's `claude_desktop_config.json` is no valid JSON, or not an object, or its `mcpServers` is not one. Nothing changed.                                                                                           |
| `claude gateway sign-in`, `set-key`, `sign-out`       | `keychain_unavailable` | This system has no Keychain chatkeep uses: every system but macOS. A Keychain that refuses on a Mac is a plain `failed`.                                                                                              |
| `claude gateway address on`, `port`                   | `port_taken`           | Another program uses that port of this computer. Pick another one with `address port PORT`. Nothing changed.                                                                                                          |
| `claude gateway address`, `on`, `port`                | `address_unreadable`   | `gateway/address.json` is not an address chatkeep can read. `address new` makes a new one.                                                                                                                            |

```json
{
  "ok": false,
  "command": "claude sync restore-environments",
  "error": {
    "kind": "failed",
    "message": "The Claude desktop app is running (pid 4242). Quit it first.",
    "hint": null,
    "queue_args": null,
    "reason": "app_running"
  },
  "results": []
}
```

## Command names

`command` is the command's words with aliases resolved: `ls`, `mv`, `cp`, `split`, `combine`,
`rm`, `export`, `import`, `history`, `stats`, `queue add`, `queue list`, `queue rm`,
`queue clear`, `queue retry`, `queue execute`, `cursor save`, `cursor rx`, `cursor cache clear`,
`cursor cache scan`, `cursor cache stats`, `claude accounts ls`, `claude accounts cp`,
`claude accounts name`, `claude accounts doctor`, `claude accounts prune`, `claude cache clear`,
`claude cache stats`, `claude sync` (running a sync), `claude sync profiles`, `claude sync set`,
`claude sync add`, `claude sync rm`, `claude sync log`, `claude sync pending`,
`claude sync items`, `claude sync decide`, `claude sync restore-environments`, `claude sync auto on`,
`claude sync auto off`, `claude sync auto status`, `claude connectors ls`,
`claude connectors make-local`, `claude connectors remove-local`, `claude connectors todo`,
`claude plugins ls`, `claude plugins make-local`, `claude plugins remove-local`,
`claude plugins todo`, `claude gateway ls`, `claude gateway add`, `claude gateway rename`,
`claude gateway remove`, `claude gateway on`, `claude gateway off`, `claude gateway tools`,
`claude gateway sign-in`, `claude gateway set-key`, `claude gateway sign-out`,
`claude gateway refresh`, `claude gateway uninstall`, `claude gateway log`,
`claude gateway log clear`,
`claude gateway address show` (also for `claude gateway address`), `claude gateway address on`,
`claude gateway address off`, `claude gateway address new`, `claude gateway address port`,
`claude gateway serve` (only in an `unsupported_in_json` error), and `version`.

## Values

| Kind of value  | Format                                                                                                                            |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| Time           | ISO 8601 in UTC, whole seconds: `"2026-10-27T23:21:38Z"`. `null` when unknown. Swift: `JSONDecoder.DateDecodingStrategy.iso8601`. |
| Path           | Absolute path string as the file system spells it.                                                                                |
| Size           | Integer bytes; the field name ends in `_bytes` (or is `bytes`).                                                                   |
| Duration       | Integer milliseconds; the field name ends in `_ms`.                                                                               |
| Tokens, counts | Integers.                                                                                                                         |
| `name`         | A display label, as the text tables show it: a project path with the home folder as `~`. Use `path` for the real path.            |

A field documented as "or null" is always present, with `null` when it has no value. Fields are
never left out, except that rows of one tool have a few fields the other tool's rows do not
(listed per shape). New fields may be added; existing ones keep their name and type.

## Reads

### `ls`

`chatkeep ls --json [--tool TOOL] [--profile NAME] [--unsaved] [--fresh]`

One result per tool. `data`:

| Field              | Type                         | Meaning                                                                                                   |
| ------------------ | ---------------------------- | --------------------------------------------------------------------------------------------------------- |
| `index_as_of`      | time or null                 | Cursor: when the index last read the rows, when they came from the index. Always `null` for Claude Code.  |
| `index_refreshing` | bool                         | Cursor: a background refresh of the index runs now. Always `false` for Claude Code.                       |
| `projects`         | array of [Project](#project) | Missing destinations first, then the largest. Sort by `last_active` in the app for a "recent first" view. |

### `ls ID`

`chatkeep ls --json ID` (ID: a folder path, a Cursor workspace hash, or a Claude Code project folder name)

One result per tool that has the project. `data`:

| Field              | Type         | Meaning                                                                    |
| ------------------ | ------------ | -------------------------------------------------------------------------- |
| `index_as_of`      | time or null | As for `ls`.                                                               |
| `index_refreshing` | bool         | As for `ls`.                                                               |
| `details`          | array        | One entry per Cursor installation that has the project (Claude Code: one). |

Each entry of `details`:

| Field         | Type                   | Meaning                            |
| ------------- | ---------------------- | ---------------------------------- |
| `project`     | [Project](#project)    | The project row.                   |
| `last_active` | time or null           | The same as `project.last_active`. |
| `chats`       | array of [Chat](#chat) | Every chat, newest first.          |

### Project

| Field                 | Type           | Cursor                                                                                                                         | Claude Code                                                       |
| --------------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------- |
| `tool`                | string         | `"cursor"`                                                                                                                     | `"claude"`                                                        |
| `id`                  | string         | Workspace hash (32 hex characters), or the id of an unsaved or empty window                                                    | Folder name in `~/.claude/projects`                               |
| `kind`                | string         | `folder`, `code-workspace`, `unsaved`, `empty-window`, or `remote`                                                             | `project`                                                         |
| `name`                | string         | Display label                                                                                                                  | Display label                                                     |
| `path`                | string or null | The folder or `.code-workspace` file                                                                                           | The folder, when chatkeep could tell                              |
| `uri`                 | string or null | The URI Cursor stores                                                                                                          | `null`                                                            |
| `storage_dir`         | string         | `workspaceStorage/<id>` folder                                                                                                 | The project folder in `~/.claude/projects`                        |
| `install`             | string or null | Cursor installation name, e.g. `default`                                                                                       | `null`                                                            |
| `profile`             | string or null | VS Code profile, `default` for the default one                                                                                 | `null`                                                            |
| `profile_label`       | string or null | `install`, or `install/profile` for another VS Code profile                                                                    | `null`                                                            |
| `chats`               | int            | Top-level chats                                                                                                                | Sessions                                                          |
| `subagents`           | int            | Subagent chats                                                                                                                 | Subagent transcripts                                              |
| `archived`            | int or null    | Archived chats (top-level and subagent)                                                                                        | `null`                                                            |
| `size_bytes`          | int            | Size of `storage_dir`                                                                                                          | Size of `storage_dir`                                             |
| `last_active`         | time or null   | Newest `updated_at` of its chats, subagent chats included (`created_at` for a chat with no `updated_at`); `null` without chats | Newest change of its session transcripts; `null` without sessions |
| `destination`         | string         | `present`, `missing`, or `none` (a kind with no folder of its own)                                                             | `present`, `missing`, or `none` (no known path)                   |
| `destination_missing` | bool           | `destination == "missing"`                                                                                                     | `destination == "missing"`                                        |
| `memory_files`        | int            | (not present)                                                                                                                  | Files in the project's `memory/` folder                           |

### Chat

| Field        | Type           | Cursor                                                                        | Claude Code                                        |
| ------------ | -------------- | ----------------------------------------------------------------------------- | -------------------------------------------------- |
| `id`         | string         | Chat (composer) id                                                            | Session id                                         |
| `title`      | string or null | Chat title                                                                    | Custom title                                       |
| `created_at` | time or null   | When the chat was created                                                     | `null` (not recorded)                              |
| `updated_at` | time or null   | Last update of the chat                                                       | Last change of the transcript file                 |
| `archived`   | bool or null   | Archived in Cursor                                                            | `null`                                             |
| `subagent`   | bool           | A chat an agent started                                                       | `false`                                            |
| `model`      | string or null | Model of the chat, when Cursor recorded it                                    | The model that gave most answers                   |
| `tokens`     | object or null | `{"input", "output", "context"}`, `null` when Cursor has no data for the chat | `{"input", "output", "cache_write", "cache_read"}` |
| `cost_cents` | int or null    | Usage cost Cursor recorded                                                    | (not present)                                      |
| `requests`   | int or null    | Requests Cursor recorded                                                      | (not present)                                      |
| `subagents`  | int            | (not present)                                                                 | Subagent transcripts of the session                |
| `size_bytes` | int            | (not present)                                                                 | Transcript plus its session folder                 |
| `cwd`        | string or null | (not present)                                                                 | The folder the session started in                  |
| `transcript` | string         | (not present)                                                                 | The `.jsonl` transcript                            |

Cursor `tokens.input` and `tokens.output` only count tokens stored inline in the chat; newer
chats store them per message, so they are often `0`. `tokens.context` is the context window in
use at the last turn.

Example (`chatkeep ls --json ~/projects/resolved/api`, one chat kept per tool):

```json
{
  "ok": true,
  "command": "ls",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "index_as_of": null,
        "index_refreshing": false,
        "details": [
          {
            "project": {
              "tool": "claude",
              "id": "-Users-me-projects-resolved-api",
              "kind": "project",
              "name": "~/projects/resolved/api",
              "path": "/Users/me/projects/resolved/api",
              "uri": null,
              "storage_dir": "/Users/me/.claude/projects/-Users-me-projects-resolved-api",
              "install": null,
              "profile": null,
              "profile_label": null,
              "chats": 43,
              "subagents": 200,
              "archived": null,
              "size_bytes": 439708356,
              "last_active": "2026-10-27T23:22:02Z",
              "destination": "present",
              "destination_missing": false,
              "memory_files": 17
            },
            "last_active": "2026-10-27T23:22:02Z",
            "chats": [
              {
                "id": "88cc22dd-0000-4000-8000-000000000088",
                "title": "Fix login redirect",
                "created_at": null,
                "updated_at": "2026-10-27T23:22:02Z",
                "archived": null,
                "subagent": false,
                "model": "claude-opus-5-5",
                "tokens": {
                  "input": 304,
                  "output": 173503,
                  "cache_write": 269684,
                  "cache_read": 28345607
                },
                "subagents": 8,
                "size_bytes": 10830749,
                "cwd": "/Users/me/projects/resolved/api",
                "transcript": "/Users/me/.claude/projects/-Users-me-projects-resolved-api/88cc22dd-0000-4000-8000-000000000088.jsonl"
              }
            ]
          }
        ]
      }
    },
    {
      "tool": "cursor",
      "data": {
        "index_as_of": "2026-10-27T23:21:38Z",
        "index_refreshing": false,
        "details": [
          {
            "project": {
              "tool": "cursor",
              "id": "0fe570bb46aa058cdd9bdfcf83698bfb",
              "kind": "folder",
              "name": "~/projects/resolved/api",
              "path": "/Users/me/projects/resolved/api",
              "uri": "file:///Users/me/projects/resolved/api",
              "storage_dir": "/Users/me/Library/Application Support/Cursor/User/workspaceStorage/0fe570bb46aa058cdd9bdfcf83698bfb",
              "install": "default",
              "profile": "default",
              "profile_label": "default",
              "chats": 1,
              "subagents": 0,
              "archived": 0,
              "size_bytes": 89225785,
              "last_active": "2026-09-24T13:33:37Z",
              "destination": "present",
              "destination_missing": false
            },
            "last_active": "2026-09-24T13:33:37Z",
            "chats": [
              {
                "id": "75b81147-47da-4df0-b342-bdd8bfc2e5cd",
                "title": "Add the export button",
                "created_at": "2026-09-24T13:33:34Z",
                "updated_at": "2026-09-24T13:33:37Z",
                "archived": false,
                "subagent": false,
                "model": "grok-4.7",
                "tokens": { "input": 0, "output": 0, "context": 156861 },
                "cost_cents": 0,
                "requests": 0
              }
            ]
          }
        ]
      }
    }
  ]
}
```

`chatkeep ls --json` without an ID has the same `index_as_of` and `index_refreshing`, and
`projects` holds the bare [Project](#project) rows, `last_active` included. For Cursor, rows
read from the index carry the times the index holds as of `index_as_of`; the background refresh
(or `--fresh`) brings them up to date.

### `stats`

`chatkeep stats --json [--tool TOOL] [--profile NAME] [--fresh]`

One result per tool.

**Cursor `data`:**

| Field              | Type         | Meaning                                                                                                                                                                                                                                                                         |
| ------------------ | ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `index_as_of`      | time or null | As for `ls`.                                                                                                                                                                                                                                                                    |
| `index_refreshing` | bool         | As for `ls`.                                                                                                                                                                                                                                                                    |
| `installations`    | int          | Cursor installations counted.                                                                                                                                                                                                                                                   |
| `user_profiles`    | int          | Extra VS Code profiles in them.                                                                                                                                                                                                                                                 |
| `profiles`         | array        | `{"name", "root", "workspaces", "chats", "subagents", "global_db_bytes", "user_profile"}` per installation, then per VS Code profile. `root` is the installation's user data folder; `global_db_bytes` is `null` for a VS Code profile (it shares the installation's database). |
| `workspaces`       | int          | Workspaces.                                                                                                                                                                                                                                                                     |
| `by_kind`          | array        | `{"kind", "workspaces"}`, most first.                                                                                                                                                                                                                                           |
| `chats`            | int          | Top-level chats.                                                                                                                                                                                                                                                                |
| `subagents`        | int          | Subagent chats.                                                                                                                                                                                                                                                                 |
| `archived`         | int          | Archived chats and subagent chats.                                                                                                                                                                                                                                              |
| `usage`            | object       | `conversations`, `cost_cents`, `requests`, `cost_chats`, `context_tokens`, `context_chats`, `input_tokens`, `output_tokens`, `token_chats`: totals, and how many conversations carried each.                                                                                    |
| `models`           | array        | `{"model", "chats"}`, most first.                                                                                                                                                                                                                                               |
| `per_month`        | array        | `{"month": "YYYY-MM", "chats"}` by creation month, oldest first.                                                                                                                                                                                                                |
| `busiest`          | array        | `{"name", "kind", "chats"}` per workspace, most chats first. `kind` may be `null`.                                                                                                                                                                                              |
| `global_db_bytes`  | int or null  | Size of every `globalStorage/state.vscdb` together.                                                                                                                                                                                                                             |
| `workspace_dbs`    | array        | `{"name", "kind", "bytes"}` per workspace database, largest first.                                                                                                                                                                                                              |

`name` in `busiest` and `workspace_dbs` is a display label; with several installations it ends in
` (installation)`.

**Claude Code `data`:**

| Field             | Type   | Meaning                                                                            |
| ----------------- | ------ | ---------------------------------------------------------------------------------- |
| `projects`        | int    | Projects.                                                                          |
| `missing`         | int    | Projects whose folder is gone.                                                     |
| `sessions`        | int    | Sessions.                                                                          |
| `subagents`       | int    | Subagent transcripts.                                                              |
| `memory_files`    | int    | Memory files.                                                                      |
| `size_bytes`      | int    | Size of every project folder.                                                      |
| `tokens`          | object | `{"input", "output", "cache_write", "cache_read"}` of the sessions.                |
| `subagent_tokens` | object | The same for the subagent transcripts.                                             |
| `models`          | array  | `{"model", "sessions"}`: sessions by the model that gave most answers, most first. |
| `per_month`       | array  | `{"month": "YYYY-MM", "sessions"}`, oldest first.                                  |
| `busiest`         | array  | `{"name", "sessions"}` per project, most first.                                    |
| `largest`         | array  | `{"name", "size_bytes"}` per project, largest first.                               |

Example (arrays cut to one entry):

```json
{
  "ok": true,
  "command": "stats",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "projects": 40,
        "missing": 18,
        "sessions": 82,
        "subagents": 769,
        "memory_files": 32,
        "size_bytes": 1847276300,
        "tokens": {
          "input": 277412,
          "output": 21661122,
          "cache_write": 114940596,
          "cache_read": 10853438900
        },
        "subagent_tokens": {
          "input": 224672,
          "output": 9228788,
          "cache_write": 776797006,
          "cache_read": 18135669495
        },
        "models": [{ "model": "claude-opus-5-5", "sessions": 71 }],
        "per_month": [{ "month": "2026-09", "sessions": 5 }],
        "busiest": [{ "name": "~/projects/resolved/api", "sessions": 43 }],
        "largest": [
          {
            "name": "~/Library/Application Support/Claude/scratch-workspaces/4b0d0d0d/scratch-2026-10-07-8b8195",
            "size_bytes": 659715219
          }
        ]
      }
    },
    {
      "tool": "cursor",
      "data": {
        "index_as_of": "2026-10-27T23:21:38Z",
        "index_refreshing": false,
        "installations": 8,
        "user_profiles": 0,
        "profiles": [
          {
            "name": "default",
            "root": "/Users/me/Library/Application Support/Cursor",
            "workspaces": 73,
            "chats": 1144,
            "subagents": 1049,
            "global_db_bytes": 34357874688,
            "user_profile": false
          }
        ],
        "workspaces": 184,
        "by_kind": [{ "kind": "folder", "workspaces": 111 }],
        "chats": 3620,
        "subagents": 12363,
        "archived": 2233,
        "usage": {
          "conversations": 15983,
          "cost_cents": 61466,
          "requests": 9476,
          "cost_chats": 213,
          "context_tokens": 1620491356,
          "context_chats": 13623,
          "input_tokens": 21433261,
          "output_tokens": 1197591,
          "token_chats": 60
        },
        "models": [{ "model": "grok-4.6", "chats": 781 }],
        "per_month": [{ "month": "2025-02", "chats": 25 }],
        "busiest": [
          {
            "name": "~/projects/verbleif/verbleif.code-workspace (default)",
            "kind": "code-workspace",
            "chats": 1092
          }
        ],
        "global_db_bytes": 158142390272,
        "workspace_dbs": [
          {
            "name": "~/projects/verbleif/frontend (default)",
            "kind": "folder",
            "bytes": 19136512
          }
        ]
      }
    }
  ]
}
```

### `history`

`chatkeep history --json`

One result, `tool: null`. `data`:

| Field        | Type   | Meaning                                                              |
| ------------ | ------ | -------------------------------------------------------------------- |
| `path`       | string | The log file.                                                        |
| `entries`    | array  | Oldest first. `{"at", "command", "args", "outcome", "duration_ms"}`. |
| `unreadable` | int    | Lines that are not JSON; they are left out.                          |

Per entry: `at` time or null; `command` string or null (`mv`, `claude accounts`, ...); `args`
array of strings with empty ones left out; `outcome` `"ok"` or `"error"` (or null);
`duration_ms` int or null.

```json
{
  "ok": true,
  "command": "history",
  "dry_run": false,
  "results": [
    {
      "tool": null,
      "data": {
        "path": "/Users/me/.chatkeep/history.jsonl",
        "entries": [
          {
            "at": "2026-09-24T10:04:28Z",
            "command": "mv",
            "args": ["/Users/me/old/app", "/Users/me/new/app"],
            "outcome": "ok",
            "duration_ms": 162
          }
        ],
        "unreadable": 0
      }
    }
  ]
}
```

### `queue list`

`chatkeep queue list --json`

One result, `tool: null`. `data` is `{"entries": [Entry, ...]}` in queue order.

**Entry:**

| Field          | Type            | Meaning                                                                                                                                              |
| -------------- | --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`           | string          | Entry id, 8 hex characters.                                                                                                                          |
| `position`     | int or null     | Run order among the pending entries, from 1; `null` when not pending.                                                                                |
| `status`       | string          | `pending`, `running`, `failed`, or `skipped`.                                                                                                        |
| `interrupted`  | bool            | `failed` because a `queue execute` stopped while it ran.                                                                                             |
| `argv`         | array of string | The stored command, without `chatkeep`.                                                                                                              |
| `command`      | string          | `argv` quoted for a shell.                                                                                                                           |
| `tool`         | string or null  | `cursor` or `claude` when the command names its tool (its namespace, `--tool`, `--profile`, `--unsaved`); `null` when chatkeep decides when it runs. |
| `cwd`          | string          | The folder it was queued in; relative paths in `argv` resolve against it.                                                                            |
| `profile`      | string or null  | `--profile` of the command.                                                                                                                          |
| `created_at`   | time or null    | When it was queued.                                                                                                                                  |
| `tool_version` | string          | chatkeep version that queued it.                                                                                                                     |
| `warnings`     | array of string | Warnings of its plan when it was queued.                                                                                                             |
| `last_error`   | string or null  | Why it failed or was skipped.                                                                                                                        |

```json
{
  "ok": true,
  "command": "queue list",
  "dry_run": false,
  "results": [
    {
      "tool": null,
      "data": {
        "entries": [
          {
            "id": "de1cd8d8",
            "position": null,
            "status": "failed",
            "interrupted": false,
            "argv": [
              "combine",
              "--move",
              "--profile",
              "resolved",
              "b42728393cad7ca6161e8ee23cf1cc08",
              "7b86a000ce7c6377c39429a3bd7e2080",
              "-y"
            ],
            "command": "combine --move --profile resolved b42728393cad7ca6161e8ee23cf1cc08 7b86a000ce7c6377c39429a3bd7e2080 -y",
            "tool": "cursor",
            "cwd": "/Users/me/projects/chatkeep",
            "profile": "resolved",
            "created_at": "2026-10-01T10:27:20Z",
            "tool_version": "1.1.0",
            "warnings": [],
            "last_error": "collision: transcript already exists: /Users/me/.cursor/projects/x/agent-transcripts/24f3dae7\nAll changes were rolled back."
          }
        ]
      }
    }
  ]
}
```

### `queue add`

`chatkeep --json queue add -- COMMAND [ARGS...]`

Validates the command with a dry run and stores it. It does not take `-y`. One result,
`tool: null`; `data` is `{"entry": Entry}` with `position` set. It fails with `failed` when the
command would not wait for a tool ("can run directly") or its dry run fails, and with `usage`
when the stored command does not parse.

```json
{
  "ok": true,
  "command": "queue add",
  "dry_run": false,
  "results": [
    {
      "tool": null,
      "data": {
        "entry": {
          "id": "3f9c2a1b",
          "position": 1,
          "status": "pending",
          "interrupted": false,
          "argv": ["mv", "-y", "/Users/me/old/app", "/Users/me/new/app"],
          "command": "mv -y /Users/me/old/app /Users/me/new/app",
          "tool": null,
          "cwd": "/Users/me",
          "profile": null,
          "created_at": "2026-10-28T09:30:00Z",
          "tool_version": "1.2.0",
          "warnings": [],
          "last_error": null
        }
      }
    }
  ]
}
```

### `cursor cache stats`

`chatkeep cursor cache stats --json [--profile NAME]`

One result, `tool: "cursor"`. `data`:

| Field          | Type           | Meaning                                                                  |
| -------------- | -------------- | ------------------------------------------------------------------------ |
| `path`         | string         | `index.db`.                                                              |
| `exists`       | bool           | Whether it exists.                                                       |
| `size_bytes`   | int            | Its size with `-wal` and `-shm`.                                         |
| `schema`       | int or null    | Its schema version.                                                      |
| `refreshed_at` | time or null   | Last refresh.                                                            |
| `spawned_at`   | time or null   | Last background refresh start.                                           |
| `refresh`      | object or null | The lock holder: `{"pid", "started_at", "alive"}`; `null` when unlocked. |
| `last_log`     | string or null | Last line of the background refresh log.                                 |
| `installs`     | array          | Per installation, see below.                                             |

Per install: `name`; `root` (user data folder); `found` (false for rows of an installation that
is no longer on this machine); `scanned_at`, `dirty_at` (time or null); `scan_duration_ms` (int
or null); `workspaces`, `chats`, `subagents` (ints); `stale` (`{"sources", "reasons"}` or null
when unknown).

```json
{
  "ok": true,
  "command": "cursor cache stats",
  "dry_run": false,
  "results": [
    {
      "tool": "cursor",
      "data": {
        "path": "/Users/me/.chatkeep/index.db",
        "exists": true,
        "size_bytes": 7409664,
        "schema": 1,
        "refreshed_at": "2026-10-27T23:21:38Z",
        "spawned_at": "2026-10-27T23:21:38Z",
        "refresh": null,
        "last_log": "2026-10-28 00:21:38 pid 47627 refresh done in 105ms",
        "installs": [
          {
            "name": "default",
            "root": "/Users/me/Library/Application Support/Cursor",
            "found": true,
            "scanned_at": "2026-10-27T23:21:38Z",
            "scan_duration_ms": 77,
            "dirty_at": null,
            "workspaces": 73,
            "chats": 1144,
            "subagents": 1049,
            "stale": { "sources": 1, "reasons": ["global db changed"] }
          }
        ]
      }
    }
  ]
}
```

### `cursor cache scan`

`chatkeep cursor cache scan --json [-n] [--full] [--profile NAME]`

Refreshes chatkeep's own index; it reads Cursor's files and never writes them, so it needs no
`-y`. One result, `tool: "cursor"`.

With `-n`, nothing is read again: `data` is
`{"installs": [{"name", "root", "scanned", "stale_sources", "reasons"}]}`, where `scanned` says
whether the installation was ever scanned, `stale_sources` is int or null, and `reasons` lists
what changed (empty when up to date).

```json
{
  "ok": true,
  "command": "cursor cache scan",
  "dry_run": true,
  "results": [
    {
      "tool": "cursor",
      "data": {
        "installs": [
          {
            "name": "default",
            "root": "/Users/me/Library/Application Support/Cursor",
            "scanned": true,
            "stale_sources": 1,
            "reasons": ["global db changed"]
          }
        ]
      }
    }
  ]
}
```

Without `-n`: `data` is
`{"full", "duration_ms", "path", "installs": [{"name", "workspaces", "chats", "subagents", "changed_sources", "chats_read", "duration_ms"}]}`.

```json
{
  "ok": true,
  "command": "cursor cache scan",
  "dry_run": false,
  "results": [
    {
      "tool": "cursor",
      "data": {
        "full": false,
        "duration_ms": 86,
        "path": "/Users/me/.chatkeep/index.db",
        "installs": [
          {
            "name": "default",
            "workspaces": 73,
            "chats": 1144,
            "subagents": 1049,
            "changed_sources": 1,
            "chats_read": 2,
            "duration_ms": 78
          }
        ]
      }
    }
  ]
}
```

### `claude cache stats`

`chatkeep claude cache stats --json`

One result, `tool: "claude"`. `data`: `enabled` (false with `CHATKEEP_NO_INDEX`), `exists`,
`path`, `size_bytes`, and `transcripts` (int), `refreshed_at` (time), `schema` (int), each
`null` when the index is off or not built yet.

```json
{
  "ok": true,
  "command": "claude cache stats",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "enabled": true,
        "exists": true,
        "path": "/Users/me/.chatkeep/claude-index.db",
        "size_bytes": 602112,
        "transcripts": 851,
        "refreshed_at": "2026-10-27T23:22:04Z",
        "schema": 1
      }
    }
  ]
}
```

### `claude accounts ls`

`chatkeep claude accounts ls --json`

One result, `tool: "claude"`. `data` is `{"app": {...}, "accounts": [...]}`. `app` says what the
desktop app has open, by the same look at its processes, settings and log that a sync takes
before it lets a change wait:

| Field        | Type           | Meaning                                                                                                                                                                                                                       |
| ------------ | -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `running`    | bool or null   | The desktop app runs. Null when that is not known: the running programs could not be looked at (see `error`).                                                                                                                 |
| `open`       | string or null | The `account/organization` it has open, when its settings and its log say so beyond doubt. Null while it is quit, and while it runs or may run and that is not known.                                                         |
| `open_known` | bool           | Whether `open` can be believed: true while the app is quit (nothing is open) and when `open` is set; false otherwise, so any list of the signed-in account, or of any account when the app's settings name none, may be open. |
| `error`      | string or null | Why the running programs could not be looked at, on a platform where chatkeep cannot list them or when the list came back incomplete. `running` and `open` are then null and `open_known` is false. Null otherwise.           |

The accounts are listed all the same when `error` is set. A sync (`claude sync`) does not run
then: it fails, as it cannot tell which lists the app holds.

`accounts` has one row per organization of each desktop app account:

| Field               | Type           | Meaning                                                                             |
| ------------------- | -------------- | ----------------------------------------------------------------------------------- |
| `account`           | string         | Account id.                                                                         |
| `label`             | string         | How chatkeep shows it: its name, else its e-mail address, else the start of its id. |
| `name`              | string or null | The name given with `claude accounts name`.                                         |
| `email`             | string or null | Its e-mail address, when a login or the desktop app's storage showed it.            |
| `full_name`         | string or null | The name of the person, when the desktop app's storage showed it.                   |
| `organization`      | string         | Organization id.                                                                    |
| `organization_name` | string or null | The name of the organization, when a login or the desktop app's storage showed it.  |
| `member`            | string         | `account/organization`, the value sync profiles store and accept.                   |
| `chats`             | int            | Chats the app lists for it.                                                         |
| `on_disk`           | int            | Of those, chats whose transcript is on this machine.                                |
| `signed_in`         | bool           | The app is signed in with this account.                                             |
| `dir`               | string         | The folder the app keeps the list in.                                               |

```json
{
  "ok": true,
  "command": "claude accounts ls",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "app": {
          "running": true,
          "open": "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6",
          "open_known": true,
          "error": null
        },
        "accounts": [
          {
            "account": "31aa22bb-0000-4000-8000-000000000031",
            "label": "31aa22bb",
            "name": null,
            "email": null,
            "full_name": null,
            "organization": "d60c0c0c-0000-4000-8000-0000000000d6",
            "organization_name": null,
            "member": "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6",
            "chats": 79,
            "on_disk": 79,
            "signed_in": false,
            "dir": "/Users/me/Library/Application Support/Claude/claude-code-sessions/31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6"
          }
        ]
      }
    }
  ]
}
```

### `claude accounts doctor`

`chatkeep claude accounts doctor --json`

One result, `tool: "claude"`. `data`:

| Field            | Type           | Meaning                                                                                                                                                                                                                                            |
| ---------------- | -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | ------ | ------------------------------------------------- |
| `desktop_app`    | bool           | The desktop app keeps data on this machine.                                                                                                                                                                                                        |
| `desktop`        | object or null | The account it is signed in with: `{"account", "label", "name", "email", "full_name", "organizations", "organization_names"}`. `organization_names` has one name or null per id in `organizations`.                                                |
| `session`        | object or null | The account of the Claude Code session chatkeep runs in: `{"account", "label", "email", "full_name", "organization", "organization_name"}`.                                                                                                        |
| `login`          | object or null | The last login in `.claude.json`, same fields.                                                                                                                                                                                                     |
| `app_storage`    | array          | The accounts the desktop app's own storage describes, the open one and any it has not cleared away yet: `{"account", "label", "email", "full_name", "organizations"}`, with `organizations` a list of `{"id", "name"}` the account is a member of. |
| `claude_command` | string or null | The `claude` command on `PATH`.                                                                                                                                                                                                                    |
| `stale_caches`   | int            | Entries `claude accounts prune` would remove.                                                                                                                                                                                                      |
| `findings`       | array          | `{"level": "ok"                                                                                                                                                                                                                                    | "warn" | "info" | "hint", "text"}`, what the text output concludes. |

```json
{
  "ok": true,
  "command": "claude accounts doctor",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "desktop_app": true,
        "desktop": {
          "account": "44cc44dd-0000-4000-8000-000000000044",
          "label": "me@example.com",
          "name": null,
          "email": "me@example.com",
          "full_name": "Sam Example",
          "organizations": ["3a0a0a0a-0000-4000-8000-00000000003a"],
          "organization_names": ["Example Organization"]
        },
        "session": {
          "account": "44cc44dd-0000-4000-8000-000000000044",
          "label": "me@example.com",
          "email": "me@example.com",
          "full_name": null,
          "organization": "c40b0b0b-0000-4000-8000-0000000000c4",
          "organization_name": null
        },
        "login": {
          "account": "44cc44dd-0000-4000-8000-000000000044",
          "label": "me@example.com",
          "email": "me@example.com",
          "full_name": null,
          "organization": "c40b0b0b-0000-4000-8000-0000000000c4",
          "organization_name": "Example Organization"
        },
        "app_storage": [
          {
            "account": "44cc44dd-0000-4000-8000-000000000044",
            "label": "me@example.com",
            "email": "me@example.com",
            "full_name": "Sam Example",
            "organizations": [
              {
                "id": "3a0a0a0a-0000-4000-8000-00000000003a",
                "name": "Example Organization"
              }
            ]
          }
        ],
        "claude_command": "/Users/me/.local/bin/claude",
        "stale_caches": 7,
        "findings": [
          {
            "level": "ok",
            "text": "Desktop sessions use the account the desktop app is signed in with."
          },
          {
            "level": "hint",
            "text": "Remove the cache entries of accounts not in use: chatkeep claude accounts prune (7 entries)"
          }
        ]
      }
    }
  ]
}
```

### `claude sync profiles`

`chatkeep claude sync profiles --json` (alias `claude sync ls`)

One result, `tool: "claude"`. `data`:

- `profiles`: `[{"name", "accounts": [...]}]`, sorted by name. Each account has `account`,
  `label`, `name`, `email`, `full_name` (as in `claude accounts ls`), `organization` (string or
  null), `organization_name` (string or null), `member` (the stored `account/organization`), and
  `signed_in`.
- `auto`: the [background sync status](#claude-sync-auto-status).

```json
{
  "ok": true,
  "command": "claude sync profiles",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "profiles": [
          {
            "name": "main",
            "accounts": [
              {
                "account": "31aa22bb-0000-4000-8000-000000000031",
                "label": "31aa22bb",
                "name": null,
                "email": null,
                "full_name": null,
                "organization": "d60c0c0c-0000-4000-8000-0000000000d6",
                "organization_name": null,
                "member": "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6",
                "signed_in": false
              }
            ]
          }
        ],
        "auto": {
          "state": "stopped",
          "installed": true,
          "running": false,
          "log_path": "/Users/me/.chatkeep/sync-log.jsonl"
        }
      }
    }
  ]
}
```

### `claude sync pending`

`chatkeep claude sync pending --json [PROFILE]`

What waits for a decision: the chats, scheduled tasks and environments that one account deleted
while another account of the profile still lists them, and the environments whose accounts hold
different versions. And what waits for the desktop app: changes that are ready and that nobody
has to decide on. One result, `tool: "claude"`. `data` is `{"profiles": [...]}`, one row per
sync profile:

| Field       | Type           | Meaning                                                                             |
| ----------- | -------------- | ----------------------------------------------------------------------------------- |
| `name`      | string         | The sync profile.                                                                   |
| `error`     | string or null | Why this profile could not be read. The three lists are then empty.                 |
| `chats`     | array          | The chats, scheduled tasks and environments that wait for a decision, see below.    |
| `conflicts` | array          | The environments whose accounts hold different versions, see below.                 |
| `waiting`   | array          | Always present. The additions and updates that wait for the desktop app, see below. |

Each entry of `waiting` counts the changes for one account that wait for one reason. Removals
are not counted here: they wait for a decision first (`remove_waits` says whether they wait for
the app after that).

| Field     | Type    | Meaning                                                                                                                                       |
| --------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `account` | string  | The `account/organization` whose lists the changes are for.                                                                                   |
| `changes` | integer | How many changes wait.                                                                                                                        |
| `reason`  | string  | `app_open`, `chat_held`, `log_incomplete` or `environments`, see below. New reasons may be added: show an unknown one as waiting for the app. |

- `app_open`: the desktop app has this organization open and would write its own copy back. The
  changes are made once the app is quit or switched to another organization. When the app's log
  does not say which organization is open, every organization of the account it is signed in
  with waits under this reason; when the app's settings do not say which account that is, every
  list does.
- `chat_held`: the desktop app may still hold this chat though it has left the organization. With
  several accounts signed in, the app keeps a chat that is at work when it switches, and goes on
  saving that chat's entry in the list it left. A chat counts as held when it runs, or ran at an
  earlier look, in a process that started before the switch, or when its entry was written after
  the switch by something other than chatkeep. A chat started or continued after the switch runs
  in a newer process and does not count. The change is made once the app is quit, or has gone
  back to that organization and away again. `account` may be of another account than the one the
  app is signed in with.
- `log_incomplete`: the app's log does not go back to when the app started (that part was set
  aside and removed, a file cannot be read, or a line cannot be placed in time), so chatkeep
  cannot tell which lists the app left. A change then waits for a chat that runs, or whose entry
  was written since the app started by something other than chatkeep. Quitting the app once
  ends it.
- `environments`: environment changes, which are only written while the desktop app is quit.
  `account` is the first member of the profile that belongs to the account.

Each chat, scheduled task or environment in `chats`:

| Field          | Type            | Meaning                                                                                                                                                        |
| -------------- | --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `kind`         | string          | `chat`, `task` for a scheduled task of the desktop app, or `environment` for a saved environment.                                                              |
| `chat`         | string          | The chat id, `task:ID` for a task, or `env:NAME` for an environment; pass it to `claude sync decide`.                                                          |
| `title`        | string or null  | The chat title, or the name of the scheduled task or the environment.                                                                                          |
| `deleted_in`   | array of string | The `account/organization` of every account that deleted it.                                                                                                   |
| `listed_in`    | array of string | The `account/organization` of every account that still lists it.                                                                                               |
| `remove_waits` | bool            | Removing it has to wait: the desktop app holds the list of such an account. For an environment: the desktop app is open at all, and putting it back waits too. |
| `environment`  | object or null  | For an environment: the version still listed, as an [environment](#environment). Null for a chat or a task.                                                    |

An environment is one saved environment of the Code tab of the desktop app. Its key is `env:`
plus its name, trimmed and in lower case: accounts hold the same environment when they hold one
of that name. The environments of an account belong to all of its organizations, so
`deleted_in`, `listed_in` and `accounts` name every member of the profile that belongs to the
account.

Each entry of `conflicts`:

| Field           | Type            | Meaning                                                                                                                                                                                                                                                                                                        |
| --------------- | --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `key`           | string          | `env:NAME`; pass it to `claude sync decide --use` or `--keep-apart`.                                                                                                                                                                                                                                           |
| `kind`          | string          | Always `environment`.                                                                                                                                                                                                                                                                                          |
| `title`         | string          | The name of the environment, as the version used last spells it.                                                                                                                                                                                                                                               |
| `agreed_before` | bool            | The accounts held one version at an earlier sync and changed it differently since.                                                                                                                                                                                                                             |
| `waits`         | bool            | Choosing a version cannot be carried out now: the desktop app is open. Keeping them apart can.                                                                                                                                                                                                                 |
| `differs`       | array of string | The fields of the [environment](#environment) that are not the same in every version: `name`, `target`, `cwd`, `folders`, `folder_settings`, `model`, `effort`, `worktree`, `fast_mode`, and `other` for a difference those fields do not show.                                                                |
| `also_changes`  | array of string | Always present. The names of other environments, in any account of the profile, whose model, effort, chip level or fast mode a pick of one of the versions changes along, as the pick would carry it out: they start in the same folder as that version in an account that gets it. Empty when there are none. |
| `fingerprint`   | string          | What this conflict is now, as an opaque text: pass it to `claude sync decide --expect`. Equal while the conflict is the same; see below what changes it.                                                                                                                                                       |
| `versions`      | array           | The versions, the one used last first. Each is `{"accounts": [...], "environment": {...}}`: the `account/organization` of every account that holds it, and the [environment](#environment) itself.                                                                                                             |

`versions` holds one version when every account that lists the environment agrees, and it cannot
be copied to another account: an environment there starts in the same folder with another model
or effort, and the desktop app keeps one model and effort per folder. `differs` then names those.
The same goes for an environment that is in `also_changes` of another one once that one was
picked: its model or effort changed along, nobody chose that for it, so it is in `conflicts`
itself until it is picked too, kept apart, or every account holds one version of it.

`fingerprint` is worked out by the same code a decision runs. For each version, chatkeep works
out what `claude sync decide --use KEY=ACCOUNT` with an account of that version would do, and
what `--keep-apart KEY` would do, without writing anything. The fingerprint is a hash of all
of that together with what this entry shows:

- per choice, every write to the saved environments (account, add, update or removal, the
  environment as it is written, the environment it replaces, and the folder values it
  replaces in that account, also when no environment of that account starts in the folder),
  the lines the run would report, and every change it would make to what chatkeep records
  about the environments;
- per choice, whether the app's storage would take those writes: the checks the store write
  makes before it writes anything, asked of the same functions, against the store as this
  read saw it. Those are: whether the file that mirrors the store (`ccd-session-presets.json`)
  can be read, an account that is not in the store or in a form chatkeep does not know, a name
  twice in an account (cloud environments included), an id twice, an environment the app
  would drop, more environments than the app keeps, a place that is no folder, and the size of
  an account's stored environments. When the store would refuse, the choice counts with the
  words the write would say (`environments were not changed: ...`), but without the byte
  count of a value that is too large: that count moves each time the app uses an environment
  of that account, while what would be written does not. A write the store refuses is
  refused whole: nothing is written for any account;
- per choice, a refusal of the decision itself (two picked versions that cannot both hold),
  with its reason;
- what is shown: the versions in their order, every setting of each (also one that only
  counts as `other` in `differs`), the accounts that hold each, `differs`, `waits` and
  `agreed_before`.

Not in it: whether the storage may be written right now (the app is open or another program
holds it): that is `waits`, shown, and the write checks it itself; and anything that changes
after this read, see `claude sync decide --expect`.

So anything that changes what a choice does changes it: an account that joins, leaves, or
can be read since; a keep that was recorded; a cloud environment of that name in an account a
pick reaches; an account at the most environments the app keeps, or near the size the app
keeps per account; another environment in the same folder that changes or gets a change of
its own; a folder value a pick replaces. It does not change for what changes neither: not
from one run to the next, not for the id and times a new copy would get, not when the app
stores fields in another order, and not when the profile names its accounts or an account's
organizations in another order. A version's `last_used` counts only through the order of
`versions`. It is a SHA-256 in hexadecimal now; compare it only as a whole text.

`also_changes` comes from the same work: the other environments some pick changes along, as
the pick would carry it out. This work is done only where it is used: by `claude sync pending`
(for every conflict, also in the terminal), by `claude sync` in a terminal when it asks about
conflicts, and by `claude sync decide --expect` (only for the conflicts it names). A sync run
without questions, the watcher and `claude sync items` do not do it. Where it is done, it is
done once per version and once for keeping apart, per conflict, from what was already read:
the app's store is read once, each account in it is read and measured once, and each choice
only plans the profile's environments again in memory, without the chats and scheduled tasks.

#### Environment

| Field             | Type            | Meaning                                                                                |
| ----------------- | --------------- | -------------------------------------------------------------------------------------- |
| `name`            | string          | The name.                                                                              |
| `target`          | string or null  | Where a session runs: `local` for a folder on this computer, `ssh` for one on another. |
| `cwd`             | string or null  | The folder a session starts in.                                                        |
| `folders`         | array of string | More folders a session may use.                                                        |
| `folder_settings` | object          | Per folder path: `{"worktree": bool or null, "branch": string or null}`.               |
| `model`           | string or null  | The model id.                                                                          |
| `effort`          | string or null  | The effort level.                                                                      |
| `worktree`        | bool or null    | Whether a session works in a worktree.                                                 |
| `fast_mode`       | bool or null    | Whether fast mode is on.                                                               |
| `last_used`       | time or null    | When a session last started with it; the newest time of the accounts that hold it.     |

```json
{
  "name": "work",
  "error": null,
  "chats": [],
  "conflicts": [
    {
      "key": "env:api",
      "kind": "environment",
      "title": "Api",
      "agreed_before": true,
      "waits": false,
      "differs": ["cwd", "model"],
      "also_changes": ["Api tests"],
      "fingerprint": "5f0c1e9a7d2b4c6e8a1f3b5d7c9e0a2b4d6f8a0c2e4b6d8f0a1c3e5b7d9f1a3c",
      "versions": [
        {
          "accounts": [
            "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a"
          ],
          "environment": {
            "name": "Api",
            "target": "local",
            "cwd": "/Users/me/projects/api",
            "folders": [],
            "folder_settings": {},
            "model": "claude-opus-4-5",
            "effort": "high",
            "worktree": true,
            "fast_mode": null,
            "last_used": "2026-11-29T16:02:11Z"
          }
        },
        {
          "accounts": [
            "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10"
          ],
          "environment": {
            "name": "Api",
            "target": "local",
            "cwd": "/Users/me/projects/api-next",
            "folders": [],
            "folder_settings": {},
            "model": null,
            "effort": "high",
            "worktree": true,
            "fast_mode": null,
            "last_used": "2026-11-21T09:40:00Z"
          }
        }
      ]
    }
  ],
  "waiting": [
    {
      "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
      "changes": 12,
      "reason": "app_open"
    }
  ]
}
```

### `claude sync items`

`chatkeep claude sync items --json [PROFILE]`

Every chat, scheduled task and environment that any account of a sync profile lists, with how
each account holds it and where it stands, so a screen can show one table per kind with one
column per account. It is worked out by the same plan as a sync and `claude sync pending`, so
the three never disagree, and it writes nothing: no list, no record, no log line. One result,
`tool: "claude"`. `data` is `{"profiles": [...]}`, one row per sync profile:

| Field                | Type            | Meaning                                                                                             |
| -------------------- | --------------- | --------------------------------------------------------------------------------------------------- |
| `name`               | string          | The sync profile.                                                                                   |
| `error`              | string or null  | Why this profile could not be read. The three lists are then empty.                                 |
| `accounts`           | array of string | The `account/organization` of every member, in the profile's order: the columns. Also on `error`.   |
| `chats`              | array           | The chats, see below.                                                                               |
| `tasks`              | array           | The scheduled tasks of the desktop app, see below.                                                  |
| `environments`       | array           | The saved environments, see below.                                                                  |
| `environments_error` | string or null  | Why the desktop app's store of environments cannot be read right now. `environments` is then empty. |

Every item in the three lists has these fields:

| Field        | Type            | Meaning                                                                                                    |
| ------------ | --------------- | ---------------------------------------------------------------------------------------------------------- |
| `kind`       | string          | `chat`, `task` or `environment`.                                                                           |
| `key`        | string          | The chat id, `task:ID` or `env:NAME`: what `claude sync decide` takes.                                     |
| `title`      | string or null  | The chat title, or the name of the task or the environment.                                                |
| `status`     | string          | Where it stands, see below. New values may be added: show an unknown one as not in sync.                   |
| `waits`      | array of string | For `waits`: why, with the `reason` values of [`claude sync pending`](#claude-sync-pending). Else empty.   |
| `changed_at` | time or null    | A chat: when its entry changed last, the newest of the accounts. Always null for a task or an environment. |
| `accounts`   | array           | One entry per member, in the order of `accounts` above, see below.                                         |

`status`:

- `in_sync`: a sync has nothing to do. Every account lists it, runs the app's own import of it,
  or the user chose to keep it out of that account after it was deleted there.
- `ready`: the next sync changes it.
- `waits`: a change for it waits for the desktop app; `waits` says why.
- `to_decide`: it is in `chats` or `conflicts` of `claude sync pending`.
- `kept_apart`: an environment whose versions the user keeps apart, and none of them changed
  since.
- `left_alone`: the accounts do not hold it alike, and the sync leaves it as it is: a scheduled
  task that is the app's own import (`imported_from`), an account whose list cannot be read, a
  chat without a transcript on this computer, a task the desktop app would not take, and the
  like. `claude sync -n` says why.

Each entry of an item's `accounts`:

| Field          | Type         | Meaning                                                                                                                                                           |
| -------------- | ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `account`      | string       | The `account/organization`.                                                                                                                                       |
| `state`        | string       | `listed`, `missing` (it does not list it), `differs` (it holds another version than the one shown, see below), `imported` or `unknown` (its list cannot be read). |
| `enabled`      | bool or null | Tasks only: whether this account's copy is switched on. Null when it does not list it.                                                                            |
| `cloud_linked` | bool         | Tasks only: this account's copy moved to the cloud, so the sync keeps it switched off there: switching the task on in another account does not reach it.          |

`imported` is for a task: the account runs the desktop app's own import of it under another id
(`<id>-imported`), so it does not get the task itself. `unknown` for a task: the account's list
cannot be read, or it holds a task the desktop app rejects, so the app reads the whole list as
empty; every task of such a list is `unknown` in that account, and the sync leaves the list as
it is. `differs` for a task: the account's copy is not the one shown, and the sync leaves it as
it is, because the desktop app would not take the copy (its id or another field), or what
chatkeep records about tasks cannot be read. A copy that only ran at another time does not
differ. A task that is `unknown` or `differs` in an account is `left_alone`, unless the next
sync still changes the copy of another member: then it is `ready` or `waits`. A copy the next
sync changes is `listed`. The environments of an account belong to all of its organizations, so
every member of one account has the same `state`.

A chat also has `folder` (string or null): the folder it runs in, as the entry that changed last
says.

A task also has:

| Field           | Type           | Meaning                                                                                                               |
| --------------- | -------------- | --------------------------------------------------------------------------------------------------------------------- |
| `schedule`      | object         | `{"cron": string or null, "fire_at": time or null}`: the cron line, or when a one-time task runs, as the list has it. |
| `enabled`       | bool or null   | Whether the copy shown is switched on.                                                                                |
| `last_run`      | time or null   | The newest last run of the accounts.                                                                                  |
| `imported_from` | string or null | For the app's own import of a task of another account of the profile: the `key` of that task. Status `left_alone`.    |

The copy shown is the one a sync gives every account, or while nothing decides that, the copy
in the list that changed last.

An environment also has `environment`: the [environment](#environment) as the accounts are to
hold it, or while they hold different versions and nothing decides which, the version used last.
Its `cwd` and `folders` are the folders a session uses. It also has `renamed_from` (string or
null): when one account renamed it and the next sync renames it in at least one other account
too, the key it had. A rename the sync cannot carry out anywhere (another account has a cloud
environment of that name, say) is no rename here: then both keys are items of their own. Such
an environment is one item, under its new key: an account that still holds it under the old
name has `state` `differs`, and the old key is no item of its own.

`environments` is empty while the app keeps no environments on this computer, and for a profile
whose members all belong to one account; `environments_error` is null then. While the app's
store cannot be read (a form this chatkeep does not know, or a file that cannot be read right
now), `environments` is empty too and `environments_error` says why. The text form says it in a
line above the tables.

```json
{
  "name": "work",
  "error": null,
  "accounts": [
    "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
    "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10"
  ],
  "chats": [
    {
      "kind": "chat",
      "key": "70aa11bb-0000-4000-8000-000000000070",
      "title": "Plan the release",
      "status": "waits",
      "waits": ["app_open"],
      "changed_at": "2026-12-02T09:14:03Z",
      "accounts": [
        {
          "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
          "state": "listed"
        },
        {
          "account": "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10",
          "state": "listed"
        }
      ],
      "folder": "/Users/me/projects/api"
    }
  ],
  "tasks": [
    {
      "kind": "task",
      "key": "task:mail",
      "title": "Morning mail",
      "status": "in_sync",
      "waits": [],
      "changed_at": null,
      "accounts": [
        {
          "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
          "state": "listed",
          "enabled": false,
          "cloud_linked": true
        },
        {
          "account": "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10",
          "state": "listed",
          "enabled": true,
          "cloud_linked": false
        }
      ],
      "schedule": { "cron": "0 8 * * 1-5", "fire_at": null },
      "enabled": true,
      "last_run": "2026-12-02T08:00:12Z",
      "imported_from": null
    }
  ],
  "environments": [
    {
      "kind": "environment",
      "key": "env:api",
      "title": "Api",
      "status": "kept_apart",
      "waits": [],
      "changed_at": null,
      "accounts": [
        {
          "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
          "state": "listed"
        },
        {
          "account": "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10",
          "state": "differs"
        }
      ],
      "environment": {
        "name": "Api",
        "target": "local",
        "cwd": "/Users/me/projects/api",
        "folders": [],
        "folder_settings": {},
        "model": "claude-opus-4-5",
        "effort": "high",
        "worktree": true,
        "fast_mode": null,
        "last_used": "2026-11-29T16:02:11Z"
      },
      "renamed_from": null
    }
  ],
  "environments_error": null
}
```

### `claude sync decide`

`chatkeep claude sync decide --json NAME [--remove ID]... [--keep ID]... [--restore ID]... [--use KEY=ACCOUNT]... [--keep-apart KEY]... [--exact] [--expect KEY=FINGERPRINT]... -y|-n`

A write: it answers with a report like `claude sync`. `--remove` takes the chat, scheduled task
or environment out of the accounts that still list it, `--keep` leaves it there and stops
asking, `--restore` lists it again in the account that deleted it. ID is the `chat` field of
`claude sync pending`: a chat id, `task:ID` for a scheduled task, `env:NAME` for an environment,
or the start of one.

For an environment in `conflicts`: `--use KEY=ACCOUNT` gives every account the version ACCOUNT
holds, except an account that deleted the environment. KEY is the `key` of the conflict or the
start of it; ACCOUNT is an `account/organization` from `versions[].accounts`, the account id, or
the start of that id. `--keep-apart KEY` leaves every version where it is and stops asking; when
one of those versions changes later, the environment is in `conflicts` again.

**`--exact`.** Without it, an ID or KEY that matches no key in full is taken as the start of
one, so a key that went stale (`env:api`, after that environment was decided elsewhere) can
name another item (`env:api tests`). With `--exact` every ID and KEY must be a whole `chat` or
`key`, and ACCOUNT a whole `account/organization` or account id, all taken as given, outer
spaces included (without `--exact` an ACCOUNT is trimmed). One that matches nothing fails
with `failed` and changes nothing, also when the other decisions of the same run would match.
An app that passes the keys it was shown should always give `--exact`.

**`--expect KEY=FINGERPRINT`.** Ties a choice to what was shown. KEY is matched like the other
keys (in full under `--exact`); FINGERPRINT is the `fingerprint` of that conflict in
`claude sync pending`. Give it for every conflict the run decides on. Before anything else, a
dry run and a real run alike check that each KEY is still a conflict with that fingerprint.
When one is not (it changed, also by a sync in the background, or it is no conflict any more),
the run fails with `failed`, `reason` `conflict_changed`, and changes nothing: no list, no
record, no log line, no page storage, also not for the other decisions of the same run. Show
`claude sync pending` again and ask again. Without `--expect` nothing is checked.

A decision reads the saved environments twice: once to find the conflicts (that read is
checked against the fingerprints), and once more to work out what to write. With `--expect`,
right after the second read and before anything else (before it looks at the app again, and
before it refuses two picked versions that cannot both hold), it works out what the decision
asked for does to the environments from the first read and from the second, by the same code,
and compares the two: the writes, the report lines, the changes to the records, whether the
store would take the writes, and whether the decision is refused and why. When they differ,
or when any list of the profile's accounts in the store changed between the two reads, the
run fails with `conflict_changed` and nothing is written. What remains is the short time
between the second read and the write: right before it writes, chatkeep checks again that the
lists of the profile's accounts are what the second read saw, but cloud environments and the
folder values the app keeps outside any environment are not part of that last check, and
nothing keeps two chatkeep runs apart. The store write itself makes its checks again then,
and refuses the whole write for any of them.

```json
{
  "ok": false,
  "command": "claude sync decide",
  "error": {
    "kind": "failed",
    "message": "Api changed since it was shown. Look at it again before you choose.",
    "hint": null,
    "queue_args": null,
    "reason": "conflict_changed"
  },
  "results": []
}
```

The message names the environment by its `title` now, or by KEY as given when it is no
conflict any more.

A picked version brings its model, effort and fast mode to its folder in every account that gets
it, and so to every other environment of that account that starts in the same folder
(`also_changes` of the conflict names them beforehand). Each of those is counted in `applied`
as an update of its own, has a line in `warnings` (`choosing Api also changes the model of
environment Api tests in ...`), and an `update` in the sync log. A dry run (`-n`) shows the
same lines.

Every change to the environments needs the desktop app quit. While it is open, `--remove`,
`--restore` and `--use` for an environment change nothing and answer with a warning to quit the
app and decide again; `--keep` and `--keep-apart` only change what chatkeep records, so they
work at once.

### `claude sync restore-environments`

`chatkeep claude sync restore-environments --json [--backup ID] -y|-n`

A write. Before a sync changes the environments it copies the desktop app's page storage and the
file that mirrors it to `~/.chatkeep/backups/environments/`, one folder per write, and keeps the
newest 10. This command puts the newest one back.

That page storage is one database for the whole app. It holds the environments of every
account, in a sync profile or not, and whatever else the app keeps there. **All of it goes back
to the moment the backup was taken**: everything the app stored there since is replaced. So show
the user how old the backup is (`backup.taken_at`) before running it with `-y`.

What is there now is backed up first, the same way, so running the command once more undoes it.
The old storage is only removed once the backup is in place and reads back as it should;
otherwise it is moved back and the command fails with `failed`, saying that the storage is as it
was. It also fails with `failed`, and changes nothing, with this `reason` (see
[Reasons](#reasons)):

- `no_environments`: the app keeps no saved environments on this computer.
- `processes_unknown`: the running programs could not be read, so it is not known whether the
  app runs.
- `app_running`: the desktop app is running.
- `storage_in_use`: the app is not running, but another program has its page storage open.
- `no_backup`: there is no backup.
- `backup_changed`: `--backup ID` was given and that backup is not the newest one any more.

They are checked in this order, so the first that holds is the one reported.

**`--backup ID`.** Without it the command puts back whatever backup is newest when it runs. A
sync between the dry run and the real run makes a newer backup, which would then go back
unseen. So pass the `backup.id` of the dry run: the real run then puts back that backup only,
and when that backup is not the newest one any more (a newer one was made, or it was removed)
it fails with `failed`, `reason` `backup_changed`, and changes nothing. Show the new dry run and ask again. A dry run with `--backup` checks the
same.

```json
{
  "ok": false,
  "command": "claude sync restore-environments",
  "error": {
    "kind": "failed",
    "message": "The backup 20261130T172634.657Z that was shown is not the newest backup of the saved environments any more: the newest is 20261130T191502.114Z. Look at it again before you put it back.",
    "hint": null,
    "queue_args": null,
    "reason": "backup_changed"
  },
  "results": []
}
```

It answers with a report, title `Restore environments (Claude Code)`, plus `backup`:

| Field       | Type           | Meaning                                                                |
| ----------- | -------------- | ---------------------------------------------------------------------- |
| `id`        | string         | What names the backup: the name of its folder. `--backup` takes it.    |
| `path`      | string         | The folder of the backup that is put back.                             |
| `taken_at`  | time or null   | When that backup was taken: the moment the page storage goes back to.  |
| `kept_path` | string or null | The backup made of what was there until now. Null in a dry run (`-n`). |

With `-n` nothing changes: `applied` and `backup` say which backup it would take. After a real
run the sync profiles no longer hold which version their accounts agreed on: environments that
differ are in `conflicts` of `claude sync pending`, and no sync picks one of them.

```json
{
  "title": "Restore environments (Claude Code)",
  "warnings": [],
  "skipped": [],
  "applied": [
    "put all page storage of the Claude app, of every account, back to how it was on 2026-11-30 18:26 (2 hours ago), from the backup in ~/.chatkeep/backups/environments/20261130T172634.657Z"
  ],
  "rewritten_keys": [],
  "backup": {
    "id": "20261130T172634.657Z",
    "path": "/Users/me/.chatkeep/backups/environments/20261130T172634.657Z",
    "taken_at": "2026-11-30T17:26:34Z",
    "kept_path": null
  }
}
```

### `claude sync log`

`chatkeep claude sync log --json [--last N]` (default 30)

One result, `tool: "claude"`. `data` is `{"entries": [...]}`, the newest N, oldest first:

| Field     | Type            | Meaning                                                                                                                         |
| --------- | --------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| `at`      | time or null    | When (the last time, for a repeated change).                                                                                    |
| `profile` | string or null  | The sync profile.                                                                                                               |
| `action`  | string          | `add`, `update`, `remove`, `keep`, `note` (from the watcher, or about a backup), `make_local` or `remove_local`.                |
| `chat`    | string or null  | The chat id, `task:ID` for a scheduled task, or `env:NAME` for an environment.                                                  |
| `title`   | string or null  | The chat title, the name of the task or the environment, or the text of a note.                                                 |
| `account` | string or null  | The `account/organization` whose list changed. For an environment, the first member of the profile that belongs to the account. |
| `kind`    | string          | `chat`, `task` for a scheduled task, `environment`, `connector` or `plugin`. A note about environments has `environment` too.   |
| `source`  | string          | `manual` for a sync someone ran, `watch` for the watcher.                                                                       |
| `changed` | array of string | For an update: what differed, e.g. `title`.                                                                                     |
| `times`   | int             | How often this happened in a row.                                                                                               |

For an environment, `changed` holds the parts of it that differed: `name`, `target` (where it
runs: the folder and what goes with it) and `settings` (model, effort, worktree and the like). A
rename is an `update` with `name` in `changed`, under the new key. Choosing a version with
`claude sync decide --use` logs an `update` for every account that changed, and
`--keep-apart` logs a `keep` for every account. Another environment that changes along with a
picked version (it starts in the same folder of that account) is logged as an `update` too, with
the fields that changed in `changed`: `model`, `effort`, `fast_mode` or `chip_level`. The watcher notes an environment that differs
or was deleted once, with the environment in `chat`, and again when its versions change.

A successful `claude connectors make-local` or `claude plugins make-local` logs a `make_local`,
and `claude connectors remove-local` or `claude plugins remove-local` a `remove_local`, with
`kind` `connector` or `plugin` and the name in Claude Code in `title`: the local server name, or
the plugin name. Nothing else of it is logged, never an address. `profile`, `chat` and `account`
are null, `source` is `manual`. A dry run, a run with nothing to do and a run that fails log
nothing.

```json
{
  "ok": true,
  "command": "claude sync log",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "entries": [
          {
            "at": "2026-10-27T23:20:07Z",
            "profile": "main",
            "action": "update",
            "chat": "70aa11bb-0000-4000-8000-000000000070",
            "title": "Plan the release",
            "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
            "kind": "chat",
            "source": "watch",
            "changed": ["lastActivityAt"],
            "times": 1
          },
          {
            "at": "2026-11-30T10:02:41Z",
            "profile": "main",
            "action": "update",
            "chat": "env:backend",
            "title": "Backend",
            "account": "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a",
            "kind": "environment",
            "source": "manual",
            "changed": ["name"],
            "times": 1
          },
          {
            "at": "2026-11-30T10:05:12Z",
            "profile": "main",
            "action": "note",
            "chat": "env:api",
            "title": "environment Api differs between the accounts; choose a version with chatkeep claude sync decide main, or in the Chatkeep app",
            "account": null,
            "kind": "environment",
            "source": "watch",
            "changed": [],
            "times": 1
          },
          {
            "at": "2026-12-01T14:30:00Z",
            "profile": null,
            "action": "make_local",
            "chat": null,
            "title": "plane",
            "account": null,
            "kind": "connector",
            "source": "manual",
            "changed": [],
            "times": 1
          }
        ]
      }
    }
  ]
}
```

### `claude sync auto status`

`chatkeep claude sync auto status --json`

One result, `tool: "claude"`. `data`: `state` (`on`: installed and running; `stopped`: installed
but not running; `off`), `installed`, `running`, and `log_path`.

```json
{
  "ok": true,
  "command": "claude sync auto status",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "state": "stopped",
        "installed": true,
        "running": false,
        "log_path": "/Users/me/.chatkeep/sync-log.jsonl"
      }
    }
  ]
}
```

### `claude connectors ls`

`chatkeep claude connectors ls --json` (also `claude connectors`)

One result, `tool: "claude"`. It reads only: the connectors each desktop app account has on
Anthropic's side, next to the servers that are local on this machine. chatkeep reads no token,
cookie or Keychain entry for it.

What an account has comes from its chat records. One record holds the connectors that chat was
started with: the app hands them over per chat, without the ones that were switched off or not
connected then, so two chats of one day can differ. chatkeep therefore takes the records of the
last 14 days of the account together (counted back from its newest record, by `lastActivityAt`,
not by the date of the file) and leaves out records that list nothing. An account has a connector
when one of those records has it. It lacks one only when its newest record is at most 30 days old
and none of those records has it; otherwise that is unknown.

Text read from the app's files has its control characters removed before it is printed. `data`:

| Field            | Type           | Meaning                                                                       |
| ---------------- | -------------- | ----------------------------------------------------------------------------- |
| `accounts`       | array          | One [connector account](#connector-account) per organization of each account. |
| `connectors`     | array          | One row per server, see below.                                                |
| `claude_command` | string or null | The `claude` command the writes go through; `null` when none was found.       |

#### Connector account

| Field               | Type           | Meaning                                                                                                                                                                               |
| ------------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `account`           | string         | Account id.                                                                                                                                                                           |
| `organization`      | string         | Organization id.                                                                                                                                                                      |
| `organization_name` | string or null | The name of the organization, when a login or the desktop app's storage showed it.                                                                                                    |
| `member`            | string         | `account/organization`.                                                                                                                                                               |
| `label`             | string         | How chatkeep shows it. When the account has several organizations, with the name of the organization in brackets, or `(org ...)` with the start of its id when the name is not known. |
| `name`              | string or null | The name given with `claude accounts name`.                                                                                                                                           |
| `email`             | string or null | Its e-mail address, when a login or the desktop app's storage showed it.                                                                                                              |
| `full_name`         | string or null | The name of the person, when the desktop app's storage showed it.                                                                                                                     |
| `signed_in`         | bool           | The app is signed in with this account.                                                                                                                                               |
| `known`             | bool           | Its newest record that lists connectors is at most 30 days old, so `missing_in` can name it.                                                                                          |
| `seen_at`           | time or null   | The last activity of that newest record. `null`: no record lists connectors.                                                                                                          |
| `records`           | int or null    | How many records its list was put together from. `null` in `claude plugins ls`.                                                                                                       |

A connector row. Entries with exactly the same address are one row, whatever each account calls
it; entries that differ anywhere, also in a part that is not shown, are different rows.

Of an address only what is certainly no secret is shown: the scheme, the last two labels of the
host, labels before them that are common words (`api`, `mcp`, `www`, `app`, `staff`, `staging`,
..., also joined by hyphens, as in `staff-mcp`), a host that is an IP address, the port, and path
parts from a short list of plain words (`mcp`, `sse`, `api`, `http`, `v1`, ...). Every other path
part and host label is `...`, a query is `?...`, sign-in data and a fragment are left out. An
address that is no http or https address is `(not a web address)`. When anything was left out,
`url_masked` is `true`, and the address is never offered for copying, never put in a link, and
only made local when the user types it.

| Field                  | Type           | Meaning                                                                                                                                                                                                                                                                                                                                                                                          |
| ---------------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `key`                  | string         | What names the row: the shown address, or `local:SOURCE:NAME` for a local server without a web address. When the address has a hidden part, ` #` and eight hex characters follow: a mark of the whole address made with a key that only this machine has (`connector-key` in chatkeep's home), so it tells nothing about the address and stays the same from run to run. Accepted by the writes. |
| `name`                 | string         | The name most accounts use, or the local name.                                                                                                                                                                                                                                                                                                                                                   |
| `url`                  | string or null | The address as far as it is shown, see above.                                                                                                                                                                                                                                                                                                                                                    |
| `url_masked`           | bool           | `url` leaves something out, so it is not the address to connect to.                                                                                                                                                                                                                                                                                                                              |
| `built_in`             | bool           | Anthropic runs it; it comes with the account and cannot be made local.                                                                                                                                                                                                                                                                                                                           |
| `accounts`             | array          | `member`, `name` (as that account calls it), `uuid`, and `seen_at` (the newest record of the account that had it) per account that has it.                                                                                                                                                                                                                                                       |
| `missing_in`           | array          | The `member` of each account that is `known` and has it in none of its records. Empty for a `built_in` row and for a row no account has.                                                                                                                                                                                                                                                         |
| `duplicate_in`         | array          | The accounts that have it while it is also local in Claude Code: there the Code tab may list its tools twice.                                                                                                                                                                                                                                                                                    |
| `local`                | array          | `name`, `source` (`claude_code`, `desktop_config`, `extension`), `transport` (`http`, `sse`, `stdio`), `removable` per local entry. Several entries can share the row: pass the `name` of a `removable` one to `remove-local`.                                                                                                                                                                   |
| `suggested_name`       | string         | The local name `make-local` gives it by default.                                                                                                                                                                                                                                                                                                                                                 |
| `can_make_local`       | bool           | `make-local` can run for it.                                                                                                                                                                                                                                                                                                                                                                     |
| `make_local_blocked`   | string or null | Why not, in a sentence.                                                                                                                                                                                                                                                                                                                                                                          |
| `needs_url`            | bool           | `make-local` needs `--url`: the known address is masked.                                                                                                                                                                                                                                                                                                                                         |
| `can_remove_local`     | bool           | `remove-local` can run for at least one of its `local` entries.                                                                                                                                                                                                                                                                                                                                  |
| `remove_local_blocked` | string or null | Why not, in a sentence: not local, set up in the desktop app, or a name chatkeep does not hand to Claude Code.                                                                                                                                                                                                                                                                                   |

```json
{
  "ok": true,
  "command": "claude connectors ls",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "accounts": [
          {
            "account": "310c27f1-df40-42ae-b1c7-e12574811802",
            "organization": "d68212da-94ca-4311-9743-1c72b0f9362b",
            "organization_name": null,
            "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
            "label": "Work",
            "name": "Work",
            "email": null,
            "full_name": null,
            "signed_in": true,
            "known": true,
            "seen_at": "2026-12-02T17:00:00Z",
            "records": 1
          },
          {
            "account": "9efbfc68-3574-4c71-94bc-b94c905d05d0",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "organization_name": null,
            "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "Home",
            "name": "Home",
            "email": null,
            "full_name": null,
            "signed_in": false,
            "known": true,
            "seen_at": "2026-12-01T17:00:00Z",
            "records": 1
          },
          {
            "account": "c051b75b-a5b7-4612-b2d0-f33553cc774f",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "organization_name": null,
            "member": "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "c051b75b",
            "name": null,
            "email": null,
            "full_name": null,
            "signed_in": false,
            "known": false,
            "seen_at": null,
            "records": null
          }
        ],
        "connectors": [
          {
            "key": "local:desktop_config:Books",
            "name": "Books",
            "url": null,
            "url_masked": false,
            "built_in": false,
            "accounts": [],
            "missing_in": [],
            "duplicate_in": [],
            "local": [
              {
                "name": "Books",
                "source": "desktop_config",
                "transport": "stdio",
                "removable": false
              }
            ],
            "suggested_name": "books",
            "can_make_local": false,
            "make_local_blocked": "No account has this as a connector.",
            "needs_url": false,
            "can_remove_local": false,
            "remove_local_blocked": "Set up in the desktop app settings. Remove it in the Claude app."
          },
          {
            "key": "https://....example.com/mcp?... #50773a25",
            "name": "Hooks",
            "url": "https://....example.com/mcp?...",
            "url_masked": true,
            "built_in": false,
            "accounts": [
              {
                "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
                "name": "Hooks",
                "uuid": "9c1d2b7a-3f64-4e0b-8a43-6d1f0c2e5b90",
                "seen_at": "2026-12-01T17:00:00Z"
              }
            ],
            "missing_in": [
              "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
            ],
            "duplicate_in": [],
            "local": [],
            "suggested_name": "hooks",
            "can_make_local": true,
            "make_local_blocked": null,
            "needs_url": true,
            "can_remove_local": false,
            "remove_local_blocked": "Not local on this machine."
          },
          {
            "key": "local:claude_code:notes",
            "name": "notes",
            "url": null,
            "url_masked": false,
            "built_in": false,
            "accounts": [],
            "missing_in": [],
            "duplicate_in": [],
            "local": [
              {
                "name": "notes",
                "source": "claude_code",
                "transport": "stdio",
                "removable": true
              }
            ],
            "suggested_name": "notes",
            "can_make_local": false,
            "make_local_blocked": "Already local as notes.",
            "needs_url": false,
            "can_remove_local": true,
            "remove_local_blocked": null
          },
          {
            "key": "https://mcp.plane.so/http/mcp",
            "name": "Plane",
            "url": "https://mcp.plane.so/http/mcp",
            "url_masked": false,
            "built_in": false,
            "accounts": [
              {
                "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
                "name": "Plane",
                "uuid": "830053a4-72e6-4470-a7de-8aed4521eb48",
                "seen_at": "2026-12-02T17:00:00Z"
              },
              {
                "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
                "name": "Plane",
                "uuid": "e7ffc820-a150-47ef-977c-cb5089a0b3ea",
                "seen_at": "2026-12-01T17:00:00Z"
              }
            ],
            "missing_in": [],
            "duplicate_in": [],
            "local": [],
            "suggested_name": "plane",
            "can_make_local": true,
            "make_local_blocked": null,
            "needs_url": false,
            "can_remove_local": false,
            "remove_local_blocked": "Not local on this machine."
          },
          {
            "key": "https://staff-mcp.example.com/mcp",
            "name": "Staff MCP",
            "url": "https://staff-mcp.example.com/mcp",
            "url_masked": false,
            "built_in": false,
            "accounts": [
              {
                "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
                "name": "Staff MCP",
                "uuid": "04db0fc3-fa77-4039-a883-4ce0aac55f92",
                "seen_at": "2026-12-02T17:00:00Z"
              }
            ],
            "missing_in": [
              "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"
            ],
            "duplicate_in": [],
            "local": [],
            "suggested_name": "staff-mcp",
            "can_make_local": true,
            "make_local_blocked": null,
            "needs_url": false,
            "can_remove_local": false,
            "remove_local_blocked": "Not local on this machine."
          },
          {
            "key": "https://api.example.org/mcp",
            "name": "Tracker",
            "url": "https://api.example.org/mcp",
            "url_masked": false,
            "built_in": false,
            "accounts": [
              {
                "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
                "name": "Tracker",
                "uuid": "5d0c6f2e-0d57-4a8e-9a55-2f1c0a6b7e11",
                "seen_at": "2026-12-02T17:00:00Z"
              }
            ],
            "missing_in": [
              "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"
            ],
            "duplicate_in": [
              "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
            ],
            "local": [
              {
                "name": "tracker",
                "source": "claude_code",
                "transport": "http",
                "removable": true
              }
            ],
            "suggested_name": "tracker",
            "can_make_local": false,
            "make_local_blocked": "Already local as tracker.",
            "needs_url": false,
            "can_remove_local": true,
            "remove_local_blocked": null
          },
          {
            "key": "https://api.anthropic.com/v1/.../mcp #a733d62e",
            "name": "Claude Docs",
            "url": "https://api.anthropic.com/v1/.../mcp",
            "url_masked": true,
            "built_in": true,
            "accounts": [
              {
                "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
                "name": "Claude Docs",
                "uuid": "1a59c906-04da-521d-bda7-7f71b9f9e01c",
                "seen_at": "2026-12-02T17:00:00Z"
              },
              {
                "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
                "name": "Claude Docs",
                "uuid": "1a59c906-04da-521d-bda7-7f71b9f9e01c",
                "seen_at": "2026-12-01T17:00:00Z"
              }
            ],
            "missing_in": [],
            "duplicate_in": [],
            "local": [],
            "suggested_name": "claude-docs",
            "can_make_local": false,
            "make_local_blocked": "Anthropic runs this connector itself. It comes with the account.",
            "needs_url": false,
            "can_remove_local": false,
            "remove_local_blocked": "Not local on this machine."
          }
        ],
        "claude_command": "/Users/me/bin/claude"
      }
    }
  ]
}
```

### `claude plugins ls`

`chatkeep claude plugins ls --json` (also `claude plugins`)

One result, `tool: "claude"`. The plugins each account has, from the caches the desktop app keeps
(`rpm/manifest.json` and `plugin-list`), next to the plugins Claude Code installed at user scope.
`data`: `accounts` ([connector accounts](#connector-account); `seen_at` is when the app last
refreshed the account's plugins), `claude_command`, `skills` and `plugins`.

`skills` is `local` (skills in `~/.claude/skills`, for every account) and `accounts`: per account
with a skills cache its `member`, `total`, and `own` (the names of the ones not made by Anthropic).

A plugin row:

| Field                  | Type           | Meaning                                                                                                                 |
| ---------------------- | -------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `key`                  | string         | `NAME@MARKETPLACE`. Accepted by the writes.                                                                             |
| `name`                 | string         | The name the account's list gives it; for a plugin from a catalog that can be an id.                                    |
| `install_name`         | string or null | The name it gets in Claude Code: the one its own manifest declares. `null`: chatkeep cannot tell.                       |
| `title`                | string         | The name to show.                                                                                                       |
| `marketplace`          | string or null | The marketplace the account got it from.                                                                                |
| `kind`                 | string or null | How the account got it, in the app's word: `anthropic_catalog`, `other_catalog`, `account_uploads`.                     |
| `upstream_url`         | string or null | The repository of its marketplace.                                                                                      |
| `accounts`             | array          | `member`, `enabled` (bool or null) and `cached` (the app keeps a copy on this machine that is safe to use) per account. |
| `missing_in`           | array          | The `member` of each account whose plugins are known and that lacks it.                                                 |
| `local`                | object or null | The plugin in Claude Code: `id` (`NAME@MARKETPLACE`), `marketplace`, `version` (or null), `enabled`.                    |
| `sources`              | array          | Where it can be installed from, the default first: `upstream` (its marketplace), `cached` (the app's copy).             |
| `can_make_local`       | bool           | `make-local` can run for it.                                                                                            |
| `make_local_blocked`   | string or null | Why not, in a sentence.                                                                                                 |
| `can_remove_local`     | bool           | `remove-local` can run for it: it is installed, or an earlier removal left its copy behind.                             |
| `remove_local_blocked` | string or null | Why not, in a sentence.                                                                                                 |

```json
{
  "ok": true,
  "command": "claude plugins ls",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "accounts": [
          {
            "account": "310c27f1-df40-42ae-b1c7-e12574811802",
            "organization": "d68212da-94ca-4311-9743-1c72b0f9362b",
            "organization_name": null,
            "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
            "label": "Work",
            "name": "Work",
            "email": null,
            "full_name": null,
            "signed_in": true,
            "known": true,
            "seen_at": "2026-12-01T10:13:28Z",
            "records": null
          },
          {
            "account": "9efbfc68-3574-4c71-94bc-b94c905d05d0",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "organization_name": null,
            "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "Home",
            "name": "Home",
            "email": null,
            "full_name": null,
            "signed_in": false,
            "known": true,
            "seen_at": "2026-12-02T17:42:29Z",
            "records": null
          },
          {
            "account": "c051b75b-a5b7-4612-b2d0-f33553cc774f",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "organization_name": null,
            "member": "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "c051b75b",
            "name": null,
            "email": null,
            "full_name": null,
            "signed_in": false,
            "known": false,
            "seen_at": null,
            "records": null
          }
        ],
        "plugins": [
          {
            "key": "engineering@knowledge-work-plugins",
            "name": "engineering",
            "install_name": "engineering",
            "title": "Engineering",
            "marketplace": "knowledge-work-plugins",
            "kind": "anthropic_catalog",
            "upstream_url": "https://github.com/anthropics/knowledge-work-plugins",
            "accounts": [
              {
                "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
                "enabled": null,
                "cached": true
              }
            ],
            "missing_in": [
              "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
            ],
            "local": {
              "id": "engineering@knowledge-work-plugins",
              "marketplace": "knowledge-work-plugins",
              "version": "1.2.0",
              "enabled": true
            },
            "sources": ["upstream", "cached"],
            "can_make_local": false,
            "make_local_blocked": "Already local as engineering@knowledge-work-plugins.",
            "can_remove_local": true,
            "remove_local_blocked": null
          },
          {
            "key": "spark@My Uploads",
            "name": "spark",
            "install_name": "spark",
            "title": "Spark",
            "marketplace": "My Uploads",
            "kind": "account_uploads",
            "upstream_url": null,
            "accounts": [
              {
                "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
                "enabled": null,
                "cached": true
              }
            ],
            "missing_in": [
              "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
            ],
            "local": null,
            "sources": ["cached"],
            "can_make_local": true,
            "make_local_blocked": null,
            "can_remove_local": false,
            "remove_local_blocked": "Not installed on this machine."
          }
        ],
        "skills": {
          "local": 1,
          "accounts": [
            {
              "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
              "total": 2,
              "own": ["house-style"]
            }
          ]
        },
        "claude_command": "/Users/me/bin/claude"
      }
    }
  ]
}
```

### `claude connectors todo` and `claude plugins todo`

`chatkeep claude connectors todo --json [--account ACCOUNT]`
`chatkeep claude plugins todo --json [--account ACCOUNT]`

One result, `tool: "claude"`. What only the user can change, in Claude itself: connectors and
account plugins live on Anthropic's side, per account. `data` is `accounts` and
`unknown_accounts` (the `member` of each account no list was found for; nothing is asked of
those). Each account has `account`, `organization`, `member`, `label`, `signed_in` and `items`:

| Field        | Type           | Meaning                                                                                                                                 |
| ------------ | -------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `action`     | string         | `add`: another account has it and this one lacks it. `remove`: it is local on this machine too, so this account's own copy is a double. |
| `kind`       | string         | `connector` or `plugin`.                                                                                                                |
| `name`       | string         | The name to type or look for.                                                                                                           |
| `url`        | string or null | The address to paste: of the connector, or of the plugin's marketplace.                                                                 |
| `url_masked` | bool           | `url` leaves a part out; it cannot be pasted as it is.                                                                                  |
| `reason`     | string         | Why, in a sentence.                                                                                                                     |
| `steps`      | string         | Where to click once the page is open.                                                                                                   |
| `web_url`    | string         | The page on claude.ai. For adding a connector with a whole address it opens the dialog with name and address filled in.                 |
| `app_url`    | string         | The same section in the desktop app (`claude://claude.ai/...`).                                                                         |

Both links open for the account that is signed in there, so `signed_in: false` means: sign in
with that account first.

```json
{
  "ok": true,
  "command": "claude connectors todo",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "accounts": [
          {
            "account": "310c27f1-df40-42ae-b1c7-e12574811802",
            "organization": "d68212da-94ca-4311-9743-1c72b0f9362b",
            "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
            "label": "Work",
            "signed_in": true,
            "items": [
              {
                "action": "add",
                "kind": "connector",
                "name": "Hooks",
                "url": "https://....example.com/mcp?...",
                "url_masked": true,
                "reason": "These accounts have it: Home.",
                "steps": "Customize, Connectors, Add connector, Add custom connector. Fill in the name and the address, then connect.",
                "web_url": "https://claude.ai/customize/connectors",
                "app_url": "claude://claude.ai/customize/connectors"
              },
              {
                "action": "remove",
                "kind": "connector",
                "name": "Tracker",
                "url": "https://api.example.org/mcp",
                "url_masked": false,
                "reason": "Also local on this machine as tracker, so the Code tab may list its tools twice. Chat and Cowork lose it when it is removed here.",
                "steps": "Customize, Connectors, open Tracker, then remove it from its menu.",
                "web_url": "https://claude.ai/customize/connectors?connector=5d0c6f2e-0d57-4a8e-9a55-2f1c0a6b7e11",
                "app_url": "claude://claude.ai/customize/connectors"
              }
            ]
          },
          {
            "account": "9efbfc68-3574-4c71-94bc-b94c905d05d0",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "member": "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "Home",
            "signed_in": false,
            "items": [
              {
                "action": "add",
                "kind": "connector",
                "name": "Staff MCP",
                "url": "https://staff-mcp.example.com/mcp",
                "url_masked": false,
                "reason": "These accounts have it: Work.",
                "steps": "Customize, Connectors, Add connector, Add custom connector. Fill in the name and the address, then connect.",
                "web_url": "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=Staff%20MCP&connectorUrl=https%3A%2F%2Fstaff-mcp.example.com%2Fmcp",
                "app_url": "claude://claude.ai/customize/connectors"
              },
              {
                "action": "add",
                "kind": "connector",
                "name": "Tracker",
                "url": "https://api.example.org/mcp",
                "url_masked": false,
                "reason": "Local on this machine as tracker, so Claude Code has it already. Add it here only to use it in Chat and Cowork too.",
                "steps": "Customize, Connectors, Add connector, Add custom connector. Fill in the name and the address, then connect.",
                "web_url": "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=Tracker&connectorUrl=https%3A%2F%2Fapi.example.org%2Fmcp",
                "app_url": "claude://claude.ai/customize/connectors"
              }
            ]
          },
          {
            "account": "c051b75b-a5b7-4612-b2d0-f33553cc774f",
            "organization": "3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "member": "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d",
            "label": "c051b75b",
            "signed_in": false,
            "items": []
          }
        ],
        "unknown_accounts": [
          "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"
        ]
      }
    }
  ]
}
```

`claude plugins todo --account Work`:

```json
{
  "ok": true,
  "command": "claude plugins todo",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "accounts": [
          {
            "account": "310c27f1-df40-42ae-b1c7-e12574811802",
            "organization": "d68212da-94ca-4311-9743-1c72b0f9362b",
            "member": "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b",
            "label": "Work",
            "signed_in": true,
            "items": [
              {
                "action": "add",
                "kind": "plugin",
                "name": "Engineering",
                "url": "https://github.com/anthropics/knowledge-work-plugins",
                "url_masked": false,
                "reason": "Local on this machine as engineering@knowledge-work-plugins, so Claude Code has it already. Add it here only to use it in Chat and Cowork too.",
                "steps": "Customize, Plugins, Browse plugins. Look for Engineering and install it.",
                "web_url": "https://claude.ai/customize/plugins",
                "app_url": "claude://claude.ai/customize/plugins"
              },
              {
                "action": "add",
                "kind": "plugin",
                "name": "Spark",
                "url": null,
                "url_masked": false,
                "reason": "These accounts have it: Home.",
                "steps": "Customize, Plugins, Add plugin, Upload plugin. Upload the same file of Spark the other account got.",
                "web_url": "https://claude.ai/customize/plugins",
                "app_url": "claude://claude.ai/customize/plugins"
              }
            ]
          }
        ],
        "unknown_accounts": [
          "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"
        ]
      }
    }
  ]
}
```

### `claude gateway ls`

`chatkeep claude gateway ls --json` (also `claude gateway`)

One result, `tool: "claude"`. It reads only: chatkeep's own list of gateway connectors
(`gateway/connectors.json` in chatkeep's home) and the Claude app's chat records (for
`also_in_claude`). It never reads the Keychain and never contacts a server.

The gateway is chatkeep as one local MCP server at one address on this computer (see
[address](#claude-gateway-address) and [serve](#claude-gateway-serve)). Behind it chatkeep
connects to the user's remote MCP servers, signs in to each of them itself, and hands their tools
on to every app that uses the address: Claude Code in a terminal, Cursor and others. Sign-ins
and keys are kept only in the macOS login Keychain, under the service `chatkeep-gateway`, in one
or more items per connector (a long sign-in is kept in pieces); no output, file, log or error ever
holds one. chatkeep makes and reads them through the system's `/usr/bin/security`, so an update of
chatkeep does not make macOS ask for the Keychain password again. What runs as the user can read
them the same way. The item of a chatkeep home
other than `~/.chatkeep` of the user carries that home in its name, so a second home never shares
a sign-in with the first.

`data`:

| Field        | Type   | Meaning                                                                                      |
| ------------ | ------ | -------------------------------------------------------------------------------------------- |
| `store_path` | string | chatkeep's list of gateway connectors. It holds no secret.                                   |
| `keychain`   | bool   | Whether this system can keep sign-ins: `true` on macOS. Elsewhere only `auth: "none"` works. |
| `connectors` | array  | One [gateway connector](#gateway-connector) each, in the order they were added.              |

#### Gateway connector

| Field            | Type           | Meaning                                                                                                                                                                                                                                                                                                                            |
| ---------------- | -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `key`            | string         | Stable id: made from the name when it was added, never changed by `rename`. Pass it as `KEY`.                                                                                                                                                                                                                                      |
| `name`           | string         | The name the user gave it.                                                                                                                                                                                                                                                                                                         |
| `url`            | string         | The whole address, as the user typed it (written out again by the parser).                                                                                                                                                                                                                                                         |
| `url_shown`      | string         | The address with every part that could be a secret left out, as `claude connectors ls` shows addresses.                                                                                                                                                                                                                            |
| `url_masked`     | bool           | Whether `url_shown` leaves something out.                                                                                                                                                                                                                                                                                          |
| `prefix`         | string         | What its tool names start with at the address: the name lowercase with `_`, at most 20 characters; `_2` and on when two connectors would share one. A `rename` changes it.                                                                                                                                                         |
| `auth`           | string         | How it signs in: `oauth` (chatkeep signs in in the browser), `key` (a key the user gave, sent as a bearer token), `none`.                                                                                                                                                                                                          |
| `state`          | string         | `ready` (signed in, key kept, or nothing needed), `signed_out` (never signed in, or signed out), `sign_in_again` (the sign-in ran out and could not be renewed, or the server refused it).                                                                                                                                         |
| `enabled`        | bool           | Whether the user has it on.                                                                                                                                                                                                                                                                                                        |
| `listed`         | bool           | Whether the gateway hands its tools on now: `enabled` and `state` is `ready`.                                                                                                                                                                                                                                                      |
| `added_at`       | time           | When it was added.                                                                                                                                                                                                                                                                                                                 |
| `tools_total`    | int            | How many tools the server listed last.                                                                                                                                                                                                                                                                                             |
| `tools_enabled`  | int            | How many of those are on.                                                                                                                                                                                                                                                                                                          |
| `tools_read_at`  | time or null   | When the server was last asked for its tools; `null`: never.                                                                                                                                                                                                                                                                       |
| `tools`          | array          | Per tool: `name` (on the server), `exposed_name` (at the address), `title` and `description` (string or null, as the server gave them), `enabled` (bool).                                                                                                                                                                          |
| `last_error`     | object or null | `{"at": time, "reason": string or null, "message": string}`: the last thing that went wrong, in one plain sentence, with its [reason](#reasons) word (`unreachable`, `sign_in_needed`, `key_refused`, `keychain_unavailable` or `bad_answer`; `null` when an older chatkeep wrote it). Cleared by a good refresh, sign-in or call. |
| `sign_in`        | object or null | For a connector chatkeep registered at a sign-in service: `issuer`, `client_id`, `scopes` (array), `resource` (string or null), `token_endpoint`, `renewable` (bool or null: whether the last sign-in renews by itself; `null` before the first sign-in). Public values only.                                                      |
| `also_in_claude` | array          | The accounts that have the same address as a connector of their own in Claude itself, so an app that has both shows its tools twice: `member` (`ACCOUNT/ORGANIZATION`), `label`, `name` (theirs).                                                                                                                                  |

A tool name at the address is `<prefix>__<tool>`. MCP clients take at most 64 characters from
`[a-zA-Z0-9_-]`; a tool whose name does not fit, or has other characters, keeps as much of its
name as fits, other characters as `_`, then `_` and 6 hex characters made from its whole name.
Two tools that would get one name both get that form.

```json
{
  "ok": true,
  "command": "claude gateway ls",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "store_path": "/Users/me/.chatkeep/gateway/connectors.json",
        "keychain": true,
        "connectors": [
          {
            "key": "linear",
            "name": "Linear",
            "url": "https://mcp.linear.app/mcp",
            "url_shown": "https://mcp.linear.app/mcp",
            "url_masked": false,
            "prefix": "linear",
            "auth": "oauth",
            "state": "ready",
            "enabled": true,
            "listed": true,
            "added_at": "2026-12-07T09:12:00Z",
            "tools_total": 2,
            "tools_enabled": 1,
            "tools_read_at": "2026-12-07T09:40:02Z",
            "tools": [
              {
                "name": "list_issues",
                "exposed_name": "linear__list_issues",
                "title": null,
                "description": "List issues",
                "enabled": true
              },
              {
                "name": "delete_issue",
                "exposed_name": "linear__delete_issue",
                "title": null,
                "description": "Delete an issue",
                "enabled": false
              }
            ],
            "last_error": null,
            "sign_in": {
              "issuer": "https://mcp.linear.app",
              "client_id": "x1Yz",
              "scopes": ["read", "write"],
              "resource": "https://mcp.linear.app/mcp",
              "token_endpoint": "https://mcp.linear.app/token",
              "renewable": true
            },
            "also_in_claude": [
              {
                "member": "aaaaaaaa-.../org-a",
                "label": "Work",
                "name": "Linear"
              }
            ]
          }
        ]
      }
    }
  ]
}
```

### `claude gateway refresh`

`chatkeep claude gateway refresh --json [KEY]`

Asks each connector whose `state` is `ready` for its tools, side by side, and keeps the lists;
with `KEY`, only that one. It takes neither `-n` nor `-y` and is not kept in the history: it only
renews what the servers gave, as an index does. `gateway serve --http` also does this by itself,
in the background, for connectors whose list is older than 10 minutes.

`data` is `{"connectors": [...]}`, one entry per connector asked, sorted by key:

| Field         | Type           | Meaning                                                                                                                             |
| ------------- | -------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `key`         | string         | The connector.                                                                                                                      |
| `name`        | string         | Its name.                                                                                                                           |
| `ok`          | bool           | Whether it answered.                                                                                                                |
| `tools_total` | int or null    | How many tools it has now; `null` when it failed.                                                                                   |
| `error`       | string or null | One plain sentence, e.g. `"Sign in to Linear again in Chatkeep."`.                                                                  |
| `reason`      | string or null | The [reason](#reasons) word of the failure: `unreachable`, `sign_in_needed`, `key_refused`, `keychain_unavailable` or `bad_answer`. |

With `KEY`, a connector that is not `ready`, or that fails, fails the command with that reason
instead. A connector that fails is also written down in its `last_error`; one whose sign-in could
not be renewed gets `state` `sign_in_again` and leaves the list the gateway hands on.

### `claude gateway address`

`chatkeep claude gateway address --json` (also `claude gateway address show`)

The gateway as one address on this computer, for MCP clients: Claude Code in a terminal, Cursor
and others that speak MCP over HTTP. `chatkeep claude gateway serve
--http` answers there (see [serve](#claude-gateway-serve)); the launch agent
`dev.chatkeep.gateway` keeps it answering from login on (macOS only). The address is
`http://127.0.0.1:PORT/mcp/KEY`: the key is 32 random bytes in base64url, made once, kept in
`gateway/address.json` in chatkeep's home (mode 600) and nowhere else. Anyone who has the whole
address can use the user's connectors. This command is the only one that gives it; the writes
below leave it out.

It reads `gateway/address.json` and asks launchd whether the agent is installed and running.
When there is an address, it asks `GET /health` on its port which chatkeep answers there. It
writes nothing and makes no address.

`data`:

| Field                 | Type           | Meaning                                                                                                                                  |
| --------------------- | -------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `settings_path`       | string         | `gateway/address.json` in chatkeep's home.                                                                                               |
| `address`             | object or null | `null` when there is no address yet. Else `url` (the whole address, key and all), `port` (int), `made_at` (time: when the key was made). |
| `service`             | object         | The background service, see [Gateway service](#gateway-service).                                                                         |
| `claude_code_command` | string or null | The command that adds the address to Claude Code: `claude mcp add --transport http chatkeep URL`. `null` without an address.             |

#### Gateway service

| Field          | Type           | Meaning                                                                                                                                                                                            |
| -------------- | -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `label`        | string         | Always `dev.chatkeep.gateway`.                                                                                                                                                                     |
| `available`    | bool           | Whether this system can run it in the background: `true` on macOS.                                                                                                                                 |
| `agent_path`   | string or null | Its launch agent file; `null` where it is not available.                                                                                                                                           |
| `installed`    | bool           | Whether that file is there.                                                                                                                                                                        |
| `running`      | bool           | Whether launchd has it loaded.                                                                                                                                                                     |
| `version`      | string or null | The chatkeep version that answers `GET /health` on the address's port; `null` when nothing (or something other than chatkeep) answers there. It also answers for a `serve --http` started by hand. |
| `this_version` | string         | The version of the chatkeep that ran this command. When `version` differs, `address on` makes this one take over.                                                                                  |

```json
{
  "ok": true,
  "command": "claude gateway address show",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "settings_path": "/Users/me/.chatkeep/gateway/address.json",
        "address": {
          "port": 47600,
          "made_at": "2026-12-07T10:00:00Z",
          "url": "http://127.0.0.1:47600/mcp/0000000000000000000000000000000000000000000"
        },
        "service": {
          "label": "dev.chatkeep.gateway",
          "available": true,
          "agent_path": "/Users/me/Library/LaunchAgents/dev.chatkeep.gateway.plist",
          "installed": true,
          "running": true,
          "version": "1.8.0",
          "this_version": "1.8.0"
        },
        "claude_code_command": "claude mcp add --transport http chatkeep http://127.0.0.1:47600/mcp/0000000000000000000000000000000000000000000"
      }
    }
  ]
}
```

#### The address writes

```
chatkeep claude gateway address on   --json (-n | -y)
chatkeep claude gateway address off  --json (-n | -y)
chatkeep claude gateway address new  --json (-n | -y)
chatkeep claude gateway address port --json (-n | -y) PORT
```

- **`on`** makes the address when there is none (port 47600), then installs the launch agent
  (`RunAtLoad`, `KeepAlive`) that runs this chatkeep with `claude gateway serve --http`, and
  starts it. When it is installed already it is started again, so this chatkeep takes over after
  an update. It then waits up to 5 seconds for `GET /health` to answer; when nothing does,
  `warnings` says so (the agent stays installed). A port that another program uses fails with
  `port_taken` before anything changes. On a system other than macOS it fails (`failed`, no
  reason).
- **`off`** stops the agent and removes its file. The address stays. When it was not on, the line
  is in `skipped`.
- **`new`** makes a new key: the old address stops working at once, also in a `serve --http`
  that runs. A file that cannot be read is replaced too. When the agent is installed, it is
  started again.
- **`port`** keeps the key and changes the port (1024 to 65535); without an address yet it makes
  one on that port. A port another program uses fails with `port_taken`; the same port is a line
  in `skipped`. When the agent is installed, it is started again.

A dry run writes, installs and starts nothing. Every one of them is kept in chatkeep's history
when it is no dry run, never with the key. No report line holds the key.

`data` is the [Report](#report) plus `settings_path`, `address` and `service` as in
[`claude gateway address`](#claude-gateway-address), as they are afterwards (in a dry run: as
they are now), except that `address` has no `url` and there is no `claude_code_command`.
Titles: `Gateway address on`, `Gateway address off`, `Gateway address new`,
`Gateway address port`.

```json
{
  "ok": true,
  "command": "claude gateway address on",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "title": "Gateway address on",
        "warnings": [],
        "skipped": [],
        "applied": [
          "make the gateway address, on port 47600",
          "keep the gateway address answering in the background, from login on (~/Library/LaunchAgents/dev.chatkeep.gateway.plist)"
        ],
        "rewritten_keys": [],
        "settings_path": "/Users/me/.chatkeep/gateway/address.json",
        "address": { "port": 47600, "made_at": "2026-12-07T10:00:00Z" },
        "service": {
          "label": "dev.chatkeep.gateway",
          "available": true,
          "agent_path": "/Users/me/Library/LaunchAgents/dev.chatkeep.gateway.plist",
          "installed": true,
          "running": true,
          "version": "1.8.0",
          "this_version": "1.8.0"
        }
      }
    }
  ]
}
```

### `claude gateway log`

`chatkeep claude gateway log --json [--last N] [--connector NAME_OR_KEY] [--failed]` (default 50)

What used the gateway's [address](#claude-gateway-address): one entry per request that reached
it, newest first. `gateway serve --http` writes a line for every request at `/mcp/...`, also one it
turned away, before it sends the answer. A notification (answered with 202), the event stream
(`GET` with `Accept: text/event-stream`) and `GET /health` get no line. The file is
`gateway/traffic.jsonl` in chatkeep's home, one JSON object per line, readable by the user only
(mode 600). It holds at most 5,000 lines: a write that would make it longer first rewrites it to
the newest 4,000 (the new line included), whole or not at all. A line that cannot be written is
dropped; the request goes on as if nothing happened. A line that cannot be read is skipped.

The log never holds the key or any part of the path, the arguments of a call, what came back,
a request or answer body, a header other than the `User-Agent`, or a message a server wrote:
only the reason words below.

- `--last N`: at most N entries, 1 to 5000, counted from the newest after the filters.
- `--connector NAME_OR_KEY`: only calls to that connector, by the `key` or `name` the entry
  has (case ignored). A connector that was removed since still matches its old entries, and one
  that matches nothing gives an empty list, not an error.
- `--failed`: only entries with `ok` false, refused requests included.

One result, `tool: "claude"`. `data`:

| Field     | Type   | Meaning                                                               |
| --------- | ------ | --------------------------------------------------------------------- |
| `path`    | string | The log file.                                                         |
| `total`   | int    | Every line in the file, before the filters, unreadable ones included. |
| `shown`   | int    | How many entries `entries` has.                                       |
| `entries` | array  | One [traffic entry](#traffic-entry) each, newest first.               |

#### Traffic entry

| Field         | Type           | Meaning                                                                                                                                                                                            |
| ------------- | -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `at`          | time           | When the request arrived.                                                                                                                                                                          |
| `kind`        | string         | `call` (`tools/call`), `list` (`tools/list`), `start` (`initialize`), `refused` (turned away before the server read it), `other` (any other request that got an answer, such as `ping`).           |
| `client`      | string or null | For `start`: `clientInfo.name` and `clientInfo.version` the client sent. Else, or without them, its `User-Agent`. Without control characters, at most 80 characters. `null` when there is neither. |
| `connector`   | object or null | `{"key", "name"}` of the connector, for a call of a tool the gateway hands on. `null` otherwise.                                                                                                   |
| `tool`        | string or null | For a call: the tool's own name on its server, without the prefix. For a tool the gateway does not hand on, the name as asked, at most 120 characters. `null` for every other kind.                |
| `ok`          | bool           | Whether it worked. A call worked when its server answered without a JSON-RPC error and without `isError: true`.                                                                                    |
| `reason`      | string or null | Why not, see below. `null` when `ok`.                                                                                                                                                              |
| `duration_ms` | int            | From the arrival of the request until the answer was ready.                                                                                                                                        |
| `status`      | int            | The HTTP status sent.                                                                                                                                                                              |

The words of `reason`. New ones may be added: show an unknown one as "did not work".

| `kind`    | `reason`               | When                                                                                                                          |
| --------- | ---------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `call`    | `unreachable`          | The server does not answer, or chatkeep was still renewing its sign-in.                                                       |
| `call`    | `sign_in_needed`       | The connector is not signed in, or its sign-in ran out and could not be renewed.                                              |
| `call`    | `key_refused`          | The server refused the key chatkeep has for it.                                                                               |
| `call`    | `keychain_unavailable` | chatkeep could not read its sign-in from the Keychain.                                                                        |
| `call`    | `bad_answer`           | The server answered with an error (a JSON-RPC error too), or not like an MCP server.                                          |
| `call`    | `tool_error`           | The tool answered, with `isError: true`.                                                                                      |
| `call`    | `unknown_tool`         | The gateway hands on no tool of that name (switched off, its connector off or signed out, or never there), or none was named. |
| `other`   | `unknown_method`       | The server has no such method (JSON-RPC `-32601`).                                                                            |
| `refused` | `wrong_key`            | A wrong or missing key, or a path other than `/mcp/KEY` (404).                                                                |
| `refused` | `origin`               | The request had an `Origin` header, as one from a web page has (403).                                                         |
| `refused` | `host`                 | A `Host` other than `127.0.0.1:PORT` or `localhost:PORT` (403).                                                               |
| `refused` | `method`               | A method other than `GET` and `POST` (405).                                                                                   |
| `refused` | `accept`               | A `GET` without `Accept: text/event-stream` (406).                                                                            |
| `refused` | `too_large`            | A body over 4 MiB (413).                                                                                                      |
| `refused` | `protocol_version`     | An `MCP-Protocol-Version` header the server does not speak (400).                                                             |
| `refused` | `invalid_json`         | A body that is no JSON, a batch, or no JSON-RPC message (400).                                                                |

```json
{
  "ok": true,
  "command": "claude gateway log",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "path": "/Users/me/.chatkeep/gateway/traffic.jsonl",
        "total": 123,
        "shown": 2,
        "entries": [
          {
            "at": "2026-12-07T20:15:03Z",
            "kind": "call",
            "client": "claude-code 2.1.0",
            "connector": { "key": "sentry", "name": "Sentry" },
            "tool": "search_issues",
            "ok": true,
            "reason": null,
            "duration_ms": 412,
            "status": 200
          },
          {
            "at": "2026-12-07T20:14:58Z",
            "kind": "refused",
            "client": "curl/8.7.1",
            "connector": null,
            "tool": null,
            "ok": false,
            "reason": "wrong_key",
            "duration_ms": 0,
            "status": 404
          }
        ]
      }
    }
  ]
}
```

#### `claude gateway log clear`

`chatkeep claude gateway log clear --json (-n | -y)`

Empties the log. No copy of it is kept. A dry run counts the entries and empties nothing. When it
is no dry run it is kept in chatkeep's history. `data` is the [Report](#report) plus `path` (the
log file). Title: `Gateway log clear`. `applied` has one line, e.g.
`"empty the traffic log (123 entries); no copy is kept"`; a log that is empty already gives
`skipped: ["the traffic log is empty"]` and no `applied` line.

### `--version`

`chatkeep --json --version`

```json
{
  "ok": true,
  "command": "version",
  "dry_run": false,
  "results": [{ "tool": null, "data": { "version": "1.2.0" } }]
}
```

## Writes

These commands change data and take `-y`. With `--json` each needs `-n` (plan only, change
nothing) or `-y` (run), or fails with `needs_confirmation`:

`mv`, `cp`, `rm`, `split`, `combine`, `export`, `import`, `cursor save`, `cursor rx`,
`cursor cache clear`, `queue rm`, `queue clear`, `queue retry`, `queue execute`,
`claude accounts cp`, `claude accounts prune`, `claude cache clear`, `claude sync` (running a
sync), `claude sync set`, `claude sync add`, `claude sync rm`, `claude sync decide`,
`claude sync restore-environments`, `claude connectors make-local`,
`claude connectors remove-local`, `claude plugins make-local`, `claude plugins remove-local`,
`claude gateway add`, `claude gateway rename`, `claude gateway remove`, `claude gateway on`,
`claude gateway off`, `claude gateway tools` (with `--on`, `--off`, `--only` or `--all`),
`claude gateway sign-in`, `claude gateway set-key`, `claude gateway sign-out`,
`claude gateway uninstall`, `claude gateway log clear`.

These write without asking and take neither flag, as without `--json`: `claude accounts name`,
`claude sync auto on`, `claude sync auto off`, `queue add`.

A dry run (`-n`) returns the same shape as the real run, with what it would do.

### Report

Every write command's `data` is a report:

```json
{
  "title": "Move",
  "warnings": [
    "skipped 9602d48d5e4595972fd32e1bb8f58cf0: destination missing /tmp/new"
  ],
  "skipped": ["9602d48d5e4595972fd32e1bb8f58cf0"],
  "applied": [],
  "rewritten_keys": []
}
```

| Field            | Type            | Meaning                                                           |
| ---------------- | --------------- | ----------------------------------------------------------------- |
| `title`          | string          | What ran, for display: see the list below. Do not branch on it.   |
| `warnings`       | array of string | Warnings, for people.                                             |
| `skipped`        | array of string | Items left alone (ids or lines).                                  |
| `applied`        | array of string | One line per change made (or, in a dry run, planned), for people. |
| `rewritten_keys` | array of string | Cursor storage keys that were rewritten.                          |

Nothing to do is a report with empty `applied` and `skipped`. Titles: Cursor `Move`, `Copy`,
`Split`, `Combine`, `Remove`, `Export`, `Import`, `Save`, `Reindex`, `Cache clear`; Claude Code
`Move (Claude Code)`, `Copy (Claude Code)`, `Split (Claude Code)`, `Combine (Claude Code)`,
`Remove (Claude Code)`, `Export (Claude Code)`, `Import (Claude Code)`, `Accounts copy`,
`Account name`, `Accounts prune`, `Claude Code cache clear`, `Sync (Claude Code)`,
`Sync decisions (Claude Code)`, `Restore environments (Claude Code)`,
`Sync profile`, `Background sync on`, `Background sync off`; queue `Queue remove`,
`Queue clear`, `Queue retry`, `Queue execute`.

Example (`chatkeep mv -n --json --profile default ~/projects/auth /tmp/new`):

```json
{
  "ok": true,
  "command": "mv",
  "dry_run": true,
  "results": [
    {
      "tool": "cursor",
      "data": {
        "title": "Move",
        "warnings": [
          "skipped 9602d48d5e4595972fd32e1bb8f58cf0: destination missing /tmp/new"
        ],
        "skipped": ["9602d48d5e4595972fd32e1bb8f58cf0"],
        "applied": [],
        "rewritten_keys": []
      }
    }
  ]
}
```

### Per command

| Command                                                                                                                                                            | Result `tool`        | `data`                                                                            |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------- | --------------------------------------------------------------------------------- |
| `mv`, `cp`, `rm`, `combine`, `export`, `import`                                                                                                                    | each tool it ran for | Report                                                                            |
| `split`                                                                                                                                                            | each tool it ran for | Report plus `chats`, see [split](#split)                                          |
| `cursor save`, `cursor rx`, `cursor cache clear`                                                                                                                   | `cursor`             | Report                                                                            |
| `claude accounts cp`, `claude accounts name`, `claude accounts prune`, `claude cache clear`, `claude sync`, `claude sync set`, `claude sync add`, `claude sync rm` | `claude`             | Report                                                                            |
| `claude sync decide`                                                                                                                                               | `claude`             | Report                                                                            |
| `claude sync restore-environments`                                                                                                                                 | `claude`             | Report plus `backup`, see [there](#claude-sync-restore-environments)              |
| `claude sync auto on`, `claude sync auto off`                                                                                                                      | `claude`             | Report plus `auto` (the status afterwards)                                        |
| `claude connectors make-local`, `claude connectors remove-local`                                                                                                   | `claude`             | Report plus fields, see [there](#claude-connectors-make-local)                    |
| `claude plugins make-local`, `claude plugins remove-local`                                                                                                         | `claude`             | Report plus fields, see [there](#claude-plugins-make-local)                       |
| `claude gateway` writes                                                                                                                                            | `claude`             | Report plus fields, see [there](#claude-gateway-add-and-the-other-gateway-writes) |
| `claude gateway address on`, `off`, `new`, `port`                                                                                                                  | `claude`             | Report plus fields, see [there](#the-address-writes)                              |
| `claude gateway log clear`                                                                                                                                         | `claude`             | Report plus `path`, see [there](#claude-gateway-log)                              |
| `queue rm`, `queue clear`, `queue retry`                                                                                                                           | `null`               | Report: one `applied` line per entry, `"<verb> <id> <command>"`                   |
| `queue execute`                                                                                                                                                    | `null`               | Report plus `entries`, see [queue execute](#queue-execute)                        |

Notes:

- `rm` takes a project path, a Cursor workspace hash, or a chat id; `--json` never opens the
  picker, so the target is required.
- `claude sync` never removes chats from an account with `--json`: chats deleted in another
  account are only removed after a yes at a terminal. It never picks a version of an
  environment either. Both are decided with `claude sync decide`.
- A change to the environments that has to wait for the desktop app to quit is a line in
  `warnings`, e.g. `2 environment changes wait until the Claude app is quit; sync again then`.
  So is a write of the environments that failed, in full: it names the backup that was put
  back, or the backup that could not be put back. So is a desktop app that was started while
  chatkeep wrote: the line names the backup and `chatkeep claude sync restore-environments`.
  And so is a store that cannot be read right now, for one whose files are damaged or were
  caught half written. The chats and scheduled tasks of that run are written all the same.
- `queue rm` and `queue retry` fail with `failed` for an unknown id, also in a dry run, as the
  real run would.

### `claude connectors make-local`

`chatkeep claude connectors make-local --json (-n | -y) CONNECTOR [--name NAME] [--url URL] [--transport http|sse]`
`chatkeep claude connectors remove-local --json (-n | -y) NAME`

`make-local` adds a connector of an account to Claude Code at user scope, so it is there under
every account on this machine; `remove-local` takes such a server out again. `CONNECTOR` is a
row's `key`, its name, or its whole address. `NAME` is the name of a local server: exactly that
server is removed, never another one with the same address. A `key` or an address works too when
only one local server has it.

Both change Claude Code's settings only through Claude Code's own command
(`claude mcp add --transport ... --scope user -- NAME URL`,
`claude mcp remove --scope user -- NAME`), because Claude Code rewrites `.claude.json` while it
runs. A name never starts with a dash and always stands behind `--`. Only an http or https
address, trimmed and written out again by the parser, is handed over. chatkeep then reads the
settings back: the run fails when the server is not there with that address (or still there). It
copies no sign-in: the user connects once in Claude Code afterwards. They never wait for Claude
Code to be closed, so they give no `tool_running`. `-n` runs nothing. A run that changed
something adds a line with the server's name, and nothing else of it, to the
[sync log](#claude-sync-log).

A connector whose `needs_url` is `true` fails with `missing_argument` without `--url`: the address
chatkeep knows is masked, so the user types it (or gives the whole address as `CONNECTOR`). The
typed address has to be exactly the address the connector has in the account; then the row shows
as local afterwards. Another address fails, unless `--name` is given: then it is added as a
separate local server, and `warnings` says it is not linked to the connector.

A typed address is never repeated: `command`, the report, an error (`error.message` too) and the
history show it only as far as `url` would. A `CONNECTOR` or `NAME` that matches nothing is not
repeated either (the error only says that nothing matched), and the history keeps the action
without it. When an address was typed and `claude` fails, nothing of what `claude` answered is
shown: the error says that it refused and that its message is hidden.

`data` is the [Report](#report) plus:

| Field               | Type           | Meaning                                                                            |
| ------------------- | -------------- | ---------------------------------------------------------------------------------- |
| `local_name`        | string         | The name of the server in Claude Code.                                             |
| `command`           | string or null | What Claude Code is asked to run, for display. `null` when there is nothing to do. |
| `affected_accounts` | array          | The label of every account on this machine: the change reaches all of them.        |
| `next_step`         | string or null | What the user does after `make-local`: connect once.                               |
| `claude_command`    | string or null | The `claude` that runs it. Show it before the user confirms.                       |

`warnings` always says under which accounts it will be used, and that the rules of one of their
organizations may not allow it; show it before the user confirms. It also names the accounts that
keep their own connector for the same server.

```json
{
  "ok": true,
  "command": "claude connectors make-local",
  "dry_run": true,
  "results": [
    {
      "tool": "claude",
      "data": {
        "title": "Make connector local",
        "warnings": [
          "It will be used under every account on this machine: Home, Work, c051b75b. They belong to 2 organizations, and the rules of one of them may not allow it.",
          "These accounts keep their own connector for it: Work, Home. Claude Code in a terminal then shows the local one only; the Code tab of the desktop app may list its tools twice."
        ],
        "skipped": [],
        "applied": [
          "add Plane as local server plane (http, https://mcp.plane.so/http/mcp)"
        ],
        "rewritten_keys": [],
        "local_name": "plane",
        "command": "claude mcp add --transport http --scope user -- plane https://mcp.plane.so/http/mcp",
        "affected_accounts": ["Work", "Home", "c051b75b"],
        "next_step": "Sign in once: type /mcp in Claude Code, pick plane and connect. That sign-in is kept for every account.",
        "claude_command": "/Users/me/bin/claude"
      }
    }
  ]
}
```

### `claude plugins make-local`

`chatkeep claude plugins make-local --json (-n | -y) PLUGIN [--from upstream|cached]`
`chatkeep claude plugins remove-local --json (-n | -y) PLUGIN`

`make-local` installs a plugin of an account in Claude Code at user scope; `remove-local`
uninstalls one. `PLUGIN` is a row's `key`, its name or title, or the local `id`.

From `upstream` it runs `claude plugin install --marketplace URL --scope user -- NAME`. From
`cached` (the only way for an uploaded plugin) it first copies the folder the app cached into
chatkeep's own marketplace, `claude-plugins` in chatkeep's home, named `chatkeep-local`, and
installs from there; Claude Code reads that folder in place. A plugin name starts with a letter or
a digit and always stands behind `--`.

The cached folder is only used when its real path lies in the app's own cache and it is no link
itself. A folder a plugin list names (`installPath`) also has to sit directly in that account's
own cache folder and hold a plugin that calls itself by the listed name. A plugin that holds a
link to a place outside its own folder, or something that is no plain file (a pipe, a socket), is
refused. Links that stay inside the plugin are left out of the copy, and `warnings` says how many.
Each file is opened without following links and copied as content, so a file with several names
becomes a file of its own. chatkeep writes down which account plugin each copy was made from
(`origins.json` next to the copies), so two plugins of one name never replace each other: the
second one is refused until the first is removed.

chatkeep deletes only inside its own `claude-plugins` folder: a copy is deleted by a plain folder
name it read from that folder, and only when the folder really lies there.

`remove-local` runs `claude plugin uninstall --scope user -- ID`, lets Claude Code forget the
marketplace when the last copy goes (`claude plugin marketplace remove -- chatkeep-local`), and
deletes the copy. A removal that stopped half way can be finished: a row with a copy left behind
has `can_remove_local: true`, and `remove-local` then only cleans up. A failed install leaves
nothing behind: no copy, and no marketplace in Claude Code when no other copy uses it. `-n` copies
and runs nothing. After a run chatkeep reads Claude Code's list again and fails when the plugin
is not installed under the id it expected (or still is). A run that changed something adds a
line with the plugin's name to the [sync log](#claude-sync-log).

`data` is the [Report](#report) plus `plugin` (the name in Claude Code), `commands` (what Claude
Code is asked to run, for display), `source` (`upstream`, `cached`, or `null` for a removal or when
there is nothing to do), `affected_accounts` and `claude_command` (the `claude` that runs it; show
it before the user confirms).

```json
{
  "ok": true,
  "command": "claude plugins make-local",
  "dry_run": true,
  "results": [
    {
      "tool": "claude",
      "data": {
        "title": "Make plugin local",
        "warnings": [
          "The copy is the version the app cached. It does not follow later uploads: remove it and make it local again to update it.",
          "It will be used under every account on this machine: Home, Work, c051b75b. They belong to 2 organizations, and the rules of one of them may not allow it.",
          "These accounts keep their own copy: Home. Under them its skills and tools may show twice."
        ],
        "skipped": [],
        "applied": [
          "copy Spark from the app's cache to ~/.chatkeep/claude-plugins/plugins/spark",
          "install Spark for every account, from that copy"
        ],
        "rewritten_keys": [],
        "plugin": "spark",
        "commands": [
          "claude plugin install --marketplace /Users/me/.chatkeep/claude-plugins --scope user -- spark"
        ],
        "source": "cached",
        "affected_accounts": ["Work", "Home", "c051b75b"],
        "claude_command": "/Users/me/bin/claude"
      }
    }
  ]
}
```

### `claude gateway add` and the other gateway writes

```
chatkeep claude gateway add      --json (-n | -y) --name NAME --url URL [--auth oauth|key|none]
chatkeep claude gateway rename   --json (-n | -y) KEY --name NAME
chatkeep claude gateway remove   --json (-n | -y) KEY
chatkeep claude gateway on       --json (-n | -y) KEY
chatkeep claude gateway off      --json (-n | -y) KEY
chatkeep claude gateway tools    --json [(-n | -y)] KEY [--on TOOL...] [--off TOOL...] [--only [TOOL...]] [--all]
chatkeep claude gateway sign-in  --json (-n | -y) KEY [--wait SECONDS]
chatkeep claude gateway set-key  --json (-n | -y) KEY          (the key on stdin)
chatkeep claude gateway sign-out --json (-n | -y) KEY
chatkeep claude gateway uninstall --json (-n | -y)
```

`KEY` is a connector's `key`, or its name (case ignored). One that matches nothing fails with
reason `unknown_connector` and is not repeated in the error.

- **`add`** takes an address with `https://`, or `http://` on this computer only (`127.0.0.1`,
  `[::1]`, `localhost`), without a user name, password or `#` part. An address the list has
  already (compared as `claude connectors` compares addresses: a closing `/` makes no difference)
  is refused, and so is a name it has already. Without `--auth`, chatkeep asks the server once
  (one MCP `initialize` without a sign-in): an answer makes it `none`, a 401 or 403 makes it
  `oauth`. A dry run asks too. A connector that needs no sign-in has its tools read at once.
- **`rename`** changes `name`, and so `prefix` and every `exposed_name`; `key` stays. `warnings`
  says so: an app that uses the address may ask again before it uses a renamed tool.
- **`remove`** removes the connector and its Keychain item. In `data`, `connector` is `null`
  (in a dry run: the connector as it is).
- **`on`**, **`off`**: whether the gateway hands its tools on. `off` keeps the sign-in.
- **`tools`** switches tools on or off by their name on the server: `--on` and `--off` change
  those, `--only` sets the whole choice at once (exactly these on, every other off; `--only`
  alone switches all off), `--all` switches all on. A name the server did not list fails with
  `unknown_tool`. A tool the server adds later is on. Without any of these flags it changes
  nothing, needs neither `-n` nor `-y`, and returns the same shape with empty lists.
- **`sign-in`** signs chatkeep in, in the user's browser, and waits until that is done (default
  420 seconds, `--wait` 1 to 3600). It finds the sign-in service from the server (RFC 9728: the
  `resource_metadata` of a 401, else `/.well-known/oauth-protected-resource` with and without the
  path; then RFC 8414 `/.well-known/oauth-authorization-server` or
  `/.well-known/openid-configuration`), registers chatkeep there as a public client named
  `Chatkeep` (a later sign-in reuses that registration when its port on 127.0.0.1 is free, so
  the redirect still fits), and asks for the scopes the server's challenge names, else the ones
  the resource says it supports. It uses PKCE (S256), `state`, the resource indicator, and checks
  `iss`. The answer comes back to `http://127.0.0.1:PORT/callback`; nothing else can finish it.
  A dry run only finds the sign-in service: it registers nothing, opens no browser, writes
  nothing. A run that is stopped leaves the connector as it was (apart from a registration it
  may reuse). A connector with a key that signs in becomes `oauth`.
- **`set-key`** reads the key from stdin (to its end; one closing line break is dropped). It is
  checked with one `initialize` with `Authorization: Bearer KEY`, then kept, and the connector
  becomes `key`. A dry run reads nothing and checks nothing.
- **`sign-out`** removes the Keychain item; the connector stays, `state` `signed_out`.
- **`uninstall`** cleans up after an older version of chatkeep, which put the entry `Chatkeep`
  in `mcpServers` of the app's `claude_desktop_config.json` so the app started the gateway. The
  gateway no longer starts that way (see [serve](#claude-gateway-serve)). It takes that entry out
  when it is there. Every other key of the file is kept, in its order. Before it writes, the file
  as it was is copied to `backups/claude-desktop-config/` in chatkeep's home; both are written
  whole or not at all, readable by the user only (mode 600). A file that is no valid JSON is not
  changed (`config_unreadable`). Without the entry, or without the desktop app, there is nothing
  to remove: `applied` is empty and `skipped` says why. The app reads its settings only when it
  starts: `next_step` says to quit and open it again. chatkeep never starts or quits the app.

Every one of them is kept in chatkeep's history when it is no dry run, with the key and names
but never an address or a key. `refresh` and `tools` without flags are not.

`data` is the [Report](#report) plus `connector`: the [gateway connector](#gateway-connector) as
it is afterwards (in a dry run: as it would be). Titles: `Gateway add`, `Gateway rename`,
`Gateway remove`, `Gateway on`, `Gateway off`, `Gateway tools`, `Gateway sign-in`,
`Gateway set-key`, `Gateway sign-out`, `Gateway uninstall`. Besides:

| Command     | Field           | Type           | Meaning                                                                                                                           |
| ----------- | --------------- | -------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `add`       | `next_step`     | string or null | What the user does next: sign in, or give a key. `null` when it is ready.                                                         |
| `sign-in`   | `authorization` | object         | `issuer`, `scopes` (array), `reused_registration` (bool), `renewable` (bool, or null in a dry run: whether a refresh token came). |
| `uninstall` | `config_path`   | string or null | The app's `claude_desktop_config.json`; `null` when the desktop app was not found. `uninstall` has no `connector`.                |
| `uninstall` | `backup_path`   | string or null | Where the old settings were copied; `null` when nothing was written.                                                              |
| `uninstall` | `next_step`     | string or null | Quit and open the Claude app again; `null` in a dry run and when nothing changed.                                                 |

```json
{
  "ok": true,
  "command": "claude gateway add",
  "dry_run": false,
  "results": [
    {
      "tool": "claude",
      "data": {
        "title": "Gateway add",
        "warnings": [
          "Linear needs a sign-in: chatkeep claude gateway sign-in linear"
        ],
        "skipped": [],
        "applied": ["add Linear as linear (https://mcp.linear.app/mcp)"],
        "rewritten_keys": [],
        "connector": {
          "key": "linear",
          "name": "Linear",
          "auth": "oauth",
          "state": "signed_out",
          "...": "as in claude gateway ls"
        },
        "next_step": "Sign in: chatkeep claude gateway sign-in linear."
      }
    }
  ]
}
```

### `claude gateway serve`

`chatkeep claude gateway serve --http [--port PORT]` is the gateway's MCP server at its
[address](#claude-gateway-address), until it is stopped; it makes the address first when there is
none. It has no `--json` output (`unsupported_in_json`) and is not kept in the history. `--port`
changes the port for this run only. The launch agent of `address on` runs it this way.

`serve` without `--http` does not serve: it writes one line to stderr and exits with 1. It says
the gateway is no longer started by the Claude app, to use the address
(`chatkeep claude gateway address`), and that `chatkeep claude gateway uninstall` removes the old
entry. Only that entry, put in the app's settings by an older version of chatkeep, starts `serve`
that way.

It answers `initialize` (capability `tools.listChanged`) and `tools/list` at once from the list
of connectors, without contacting a server or the Keychain, and sends
`notifications/tools/list_changed` when that list changes on disk. `tools/call` goes to the
connector's server; a failure comes back as a tool result with `isError` and one plain sentence.
Results are passed on unchanged. It listens on 127.0.0.1 only, and speaks MCP Streamable HTTP
without sessions (no `Mcp-Session-Id`):

- `POST /mcp/KEY` with one JSON-RPC message (at most 4 MiB, else 413). A request gets its answer
  as `application/json` (200), a `tools/call` when the connector answered. A notification or an
  answer of the client gets 202 without a body. A batch (a JSON array) or a message that is not
  JSON gets 400 with a JSON-RPC error (`-32600` or `-32700`).
- `GET /mcp/KEY` with `Accept: text/event-stream` opens an event stream that stays open: it
  carries `notifications/tools/list_changed` to every open stream when the tools change, and a
  comment line now and then. Without that `Accept`: 406.
- `DELETE`, `OPTIONS` and every other method: 405. `GET /health` answers
  `{"name": "chatkeep", "version": "..."}` without the key.
- A wrong or missing key, and every other path: 404, without a body.
- A request with an `Origin` header (a web page): 403. No CORS header is ever sent.
- A `Host` other than `127.0.0.1:PORT` or `localhost:PORT`: 403.
- An `MCP-Protocol-Version` header that is not one of the versions the server speaks: 400.

A port that another program uses makes it fail at once with `port_taken`. The line it writes to
stderr names the port, never the key.

Every request at `/mcp/...`, also one it turns away, gets a line in the
[traffic log](#claude-gateway-log), never with the key, the body or a server's message.

### `split`

`chatkeep split --json (-n | -y) SOURCE TARGET... [--assign CHAT=TARGET]... [--move]`

`split` suggests a target for each chat from the files it touched. `--assign CHAT=TARGET` sends a
chat to `TARGET` instead; repeat it for more chats, or for one chat and several targets.
`--assign CHAT=` (empty target) keeps that chat out of the split. `TARGET` must be one of the
given targets; `CHAT` must be a chat of the source. Chats without `--assign` keep the suggestion.

A chat the suggestion places nowhere and that has no `--assign`:

- in a dry run (`-n`) it gets no target, and `warnings` starts with a line that says so;
- in a real run (`-y`) the command fails with `missing_argument`.

So an app runs `split -n --json`, shows `chats`, lets the user change them, and runs
`split -y --json` with one `--assign` per changed or unplaced chat.

`data` is a Report plus `chats`, one per top-level chat of the source, sorted by id:

| Field       | Type            | Meaning                                                           |
| ----------- | --------------- | ----------------------------------------------------------------- |
| `id`        | string          | Chat or session id: the `CHAT` of `--assign`.                     |
| `title`     | string or null  | Its title.                                                        |
| `suggested` | array of string | Targets the suggestion picked, absolute; empty for none.          |
| `targets`   | array of string | Targets it goes to in this run, after `--assign`; empty for none. |

```json
{
  "ok": true,
  "command": "split",
  "dry_run": true,
  "results": [
    {
      "tool": "cursor",
      "data": {
        "title": "Split",
        "warnings": [
          "1 chat match no target folder: a real run needs --assign CHAT=TARGET for each, or CHAT= to leave one out"
        ],
        "skipped": [],
        "applied": [
          "dry-run create workspace 62b2f48189be365121f05c77dbd2b880 for /Users/me/mono/api",
          "dry-run create workspace 0b441eeef91576ef8005ee48530d7cca for /Users/me/mono/web",
          "dry-run copy 1 chats source-hash -> 62b2f48189be365121f05c77dbd2b880",
          "dry-run copy 1 chats source-hash -> 0b441eeef91576ef8005ee48530d7cca",
          "source-hash"
        ],
        "rewritten_keys": [],
        "chats": [
          {
            "id": "aaaaaaaa-0000-4000-8000-000000000001",
            "title": "Refactor the API client",
            "suggested": ["/Users/me/mono/api"],
            "targets": ["/Users/me/mono/api"]
          },
          {
            "id": "bbbbbbbb-0000-4000-8000-000000000002",
            "title": "Style the login page",
            "suggested": ["/Users/me/mono/web"],
            "targets": ["/Users/me/mono/web"]
          },
          {
            "id": "cccccccc-0000-4000-8000-000000000003",
            "title": "Update the README",
            "suggested": [],
            "targets": []
          }
        ]
      }
    }
  ]
}
```

The `applied` lines of a split are for display; their wording differs per tool.

### `queue execute`

`chatkeep queue execute --json (-n | -y) [--continue-on-error]`

Plans every pending entry, then (without `-n`) runs them in order. One result, `tool: null`.
`data` is a Report (`applied`: entries that ran or, in a dry run, would run; `skipped`: entries
whose plan failed or that failed; `warnings`: plan warnings as `"<id>: <warning>"`) plus
`entries`, one per pending entry:

| Field           | Type            | Meaning                                                                                                                                 |
| --------------- | --------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `id`            | string          | Entry id.                                                                                                                               |
| `argv`          | array of string | Its stored command.                                                                                                                     |
| `command`       | string          | `argv` quoted for a shell.                                                                                                              |
| `plan`          | string          | `ok`, `warnings`, or `skip` (the plan failed; the entry is skipped).                                                                    |
| `plan_warnings` | array of string | Warnings of its plan.                                                                                                                   |
| `plan_error`    | string or null  | Why the plan failed.                                                                                                                    |
| `status`        | string          | `planned` (a dry run, or the run stopped before it), `done`, `failed`, `skipped`, or `blocked` (a tool was still open; it waits again). |
| `error`         | string or null  | Why it failed or was skipped.                                                                                                           |
| `results`       | array           | One Report per tool it ran for, each with an extra `dry_run` bool.                                                                      |

When an entry fails (and `--continue-on-error` is not given), or any entry failed or was
skipped, the envelope is an error (`failed`) whose `results` holds this same data. When a tool is
still open, it is `tool_running` with `queue_args: null`, and `results` holds the data so far.

```json
{
  "ok": true,
  "command": "queue execute",
  "dry_run": true,
  "results": [
    {
      "tool": null,
      "data": {
        "title": "Queue execute",
        "warnings": [],
        "skipped": [],
        "applied": [
          "b970b2f4 combine --move --profile resolved 5254ff40f20eb9f28d0493f27aa9307b e3ca3ba788c27c6259e41499d7f0bcd0 -y"
        ],
        "rewritten_keys": [],
        "entries": [
          {
            "id": "b970b2f4",
            "argv": [
              "combine",
              "--move",
              "--profile",
              "resolved",
              "5254ff40f20eb9f28d0493f27aa9307b",
              "e3ca3ba788c27c6259e41499d7f0bcd0",
              "-y"
            ],
            "command": "combine --move --profile resolved 5254ff40f20eb9f28d0493f27aa9307b e3ca3ba788c27c6259e41499d7f0bcd0 -y",
            "plan": "ok",
            "plan_warnings": [],
            "plan_error": null,
            "status": "planned",
            "error": null,
            "results": []
          }
        ]
      }
    }
  ]
}
```

## Errors, examples

```json
{"ok":false,"command":"mv","error":{"kind":"missing_argument","message":"mv needs FROM and TO, or --replace FROM TO","hint":"Pass it on the command line; --json never asks.","queue_args":null,"reason":null},"results":[]}
{"ok":false,"command":"mv","error":{"kind":"needs_confirmation","message":"mv changes data and --json never asks","hint":"Pass -n to see the plan, or -y to run it.","queue_args":null,"reason":null},"results":[]}
{"ok":false,"command":"mv","error":{"kind":"missing_argument","message":"/Users/me/projects/auth exists in profiles default, resolved","hint":"Pass --profile with one of: default, resolved.","queue_args":null,"reason":null},"results":[]}
{"ok":false,"command":null,"error":{"kind":"usage","message":"unrecognized subcommand 'bogus'","hint":null,"queue_args":null,"reason":null},"results":[]}
{"ok":false,"command":"update","error":{"kind":"unsupported_in_json","message":"update has no JSON output","hint":"Run it without --json.","queue_args":null,"reason":null},"results":[]}
```
