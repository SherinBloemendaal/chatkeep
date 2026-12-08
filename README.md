<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
  <img alt="Chatkeep: move the folder, keep the chats" src="assets/banner-light.svg" width="100%">
</picture>

<br>

<a href="https://github.com/SherinBloemendaal/chatkeep/actions/workflows/ci.yml"><img src="https://github.com/SherinBloemendaal/chatkeep/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
<a href="https://github.com/SherinBloemendaal/chatkeep/releases/latest"><img src="https://img.shields.io/github/v/release/SherinBloemendaal/chatkeep?style=flat-square&color=0D9488" alt="Latest release"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-yellow.svg?style=flat-square" alt="License: MIT"></a>
<img src="https://img.shields.io/badge/rust-1.88%2B-dea584.svg?style=flat-square" alt="Rust 1.88+">
<img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-555555.svg?style=flat-square" alt="macOS, Linux, Windows">

**Chatkeep** (`chatkeep`) keeps Cursor and Claude Code chat history attached to a project when the folder moves.<br>
Repo: [github.com/SherinBloemendaal/chatkeep](https://github.com/SherinBloemendaal/chatkeep)

[Install](#-install) · [How it works](#-how-it-works) · [Tool still open?](#-the-tool-is-still-open) · [Commands](#-commands) · [Claude Code](#-claude-code) · [Index](#-index) · [Profiles](#-profiles)

</div>

<br>

## ✨ Highlights

- **Chats follow the folder.** `mv` rewrites the local references of Cursor and Claude Code, so history reattaches at the new path.
- **One command, every tool.** `ls`, `mv`, `cp`, `rm`, `split`, `combine`, `export`, `import`, `stats`, and the queue work on Cursor and on Claude Code. `--tool` limits a run to one of them.
- **Reshape history.** `split` and `combine` hand chats to other projects, as copies or for good.
- **Safe writes.** Refuses while the tool still uses the chats, writes with an undo journal, and `-n` previews first.
- **Scheduled tasks follow you.** A scheduled task of the Claude desktop app shows up under every account of a sync profile, so it keeps running whichever account you are signed in with.
- **Environments follow you.** A saved environment of the Code tab of the Claude desktop app (a folder with its model, effort and worktree settings) shows up under every account of a sync profile. When two accounts changed the same one, you choose.
- **Connectors and plugins, once for every account.** `chatkeep claude connectors` shows which account has which connector and plugin and what is missing where; `make-local` adds one to Claude Code so every account on this Mac has it.
- **One gateway for your own connectors.** `chatkeep claude gateway` makes chatkeep one address on your Mac: you add a service once, chatkeep signs in to it, and every app that uses the address has its tools, such as Claude Code in a terminal and Cursor.
- **Accounts stay in step.** `chatkeep claude sync auto on` keeps the chat lists, scheduled tasks and environments of your Claude desktop accounts the same in the background: new chats, new titles, task changes and environment changes show up under every account of a sync profile.
- **Queue for later.** Blocked commands go into a queue that runs once the tool is closed.
- **Every installation.** Sees each Cursor profile, including windows started with `--user-data-dir`, and every account of the Claude desktop app.
- **Local only.** It never contacts the servers of Cursor or Anthropic. See [DISCLAIMER.md](DISCLAIMER.md).

## 📦 Install

### macOS / Linux

```bash
curl -fsSL https://sherin.dev/chatkeep/install.sh | bash
```

Pin a release with `bash -s`:

```bash
curl -fsSL https://sherin.dev/chatkeep/install.sh | bash -s v2.1.0
```

The script installs `chatkeep` to `~/.chatkeep/bin` (override with `CHATKEEP_INSTALL`). It adds that directory to your zsh, bash, or fish config when the line is missing, and links `chatkeep` into the first writable directory already on your `PATH` (`~/.local/bin`, `~/bin`, `/opt/homebrew/bin`, or `/usr/local/bin`), so it works at once in every open terminal. Without such a directory it prints the one `source` command that loads it. Run it again to upgrade in place. `chatkeep uninstall` removes the binary, that link, and that PATH line. `--purge` also deletes `~/.chatkeep`.

### Windows

```powershell
powershell -c "irm https://sherin.dev/chatkeep/install.ps1|iex"
```

`$env:CHATKEEP_VERSION` pins a tag (`v2.1.0`). `$env:CHATKEEP_INSTALL` overrides the install directory (default `%USERPROFILE%\.chatkeep\bin`). The script adds that directory to the user PATH when it is missing, and prints a one-line `$env:Path` command for terminals that were already open. `chatkeep uninstall` removes that user PATH entry. `--purge` also deletes `%USERPROFILE%\.chatkeep`.

### macOS app

Download `Chatkeep-VERSION.dmg` (for example `Chatkeep-2.1.0.dmg`) from the [latest release](https://github.com/SherinBloemendaal/chatkeep/releases/latest), open it, and drag Chatkeep to Applications. The app does everything the command line tool does, and carries its own copy of `chatkeep`, so it needs no separate install. It runs on macOS 15 or later, for Apple Silicon and Intel.

The app is not signed with an Apple developer certificate. The first time you open it, macOS says it cannot check it: open **System Settings → Privacy & Security** and click **Open Anyway** once.

The app checks for a new release once a day and installs it when you quit, or right away with **Chatkeep → Check for Updates…**. Every update is signed, and the app installs nothing that is not. Turn the daily check or the automatic install off in **Chatkeep → Settings**.

<details>
<summary><b>Published archives</b></summary>

<br>

Checked against `SHA256SUMS` on the GitHub release:

| Platform             | Asset                                       |
| -------------------- | ------------------------------------------- |
| macOS Apple Silicon  | `chatkeep-aarch64-apple-darwin.tar.gz`      |
| macOS Intel          | `chatkeep-x86_64-apple-darwin.tar.gz`       |
| Linux x86_64 (glibc) | `chatkeep-x86_64-unknown-linux-gnu.tar.gz`  |
| Linux arm64 (glibc)  | `chatkeep-aarch64-unknown-linux-gnu.tar.gz` |
| Windows x64          | `chatkeep-x86_64-pc-windows-msvc.zip`       |
| macOS app            | `Chatkeep-VERSION.dmg`                      |

</details>

## 🧭 How it works

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/how-it-works-dark.svg">
  <img alt="chatkeep mv rewrites workspaceStorage, workspace.json, state.vscdb, storage.json and ~/.cursor/projects so chats follow a moved folder" src="assets/how-it-works-light.svg" width="100%">
</picture>

Cursor stores chats against a workspace path. Rename or move that folder and the history stays behind. `chatkeep` rewrites the local references so the chats follow.

> [!NOTE]
> It is not affiliated with Anysphere. It only reads files already on your machine. See [DISCLAIMER.md](DISCLAIMER.md).

## ⏳ The tool is still open?

> [!WARNING]
> Close the tool before any command that writes. For Cursor, `chatkeep` reads the native process table, aborts if any Cursor instance of any profile is running (including windows started with `--user-data-dir`), and checks again between steps. For Claude Code it only needs the projects it changes to be free: no session may run in them, and the desktop app must be closed when the command rewrites chats it lists. If the process table cannot be read, writes are refused.

Exit code **75** (`EX_TEMPFAIL`) means a tool is still in the way; queue the command and retry after you close it. `ls`, `stats`, and `history` never wait on this check. `-n` previews without writing and is allowed while the tool is open. `-y` skips the single warning prompt.

Instead of a dead end, `chatkeep` prints a copy-paste hint and exits **75**. These stderr lines are stable:

- Cursor is open: `chatkeep: cursor-running; queue with: chatkeep queue add -- <args>`
- A Claude Code session or the desktop app is in the way: `chatkeep: claude-busy; queue with: chatkeep queue add -- <args>`
- `queue execute` blocked: `chatkeep: cursor-running; queued: <N> pending; run later: chatkeep queue execute` (or `claude-busy` in place of `cursor-running`)

```bash
chatkeep mv --replace /Machines/older/ /Machines/upgraded/ --profile workshop
# ✖ Cursor is running: workshop (pid …).
#   Queue it with: chatkeep queue add -- mv --replace /Machines/older/ /Machines/upgraded/ --profile workshop
# chatkeep: cursor-running; queue with: chatkeep queue add -- mv --replace /Machines/older/ /Machines/upgraded/ --profile workshop

chatkeep queue add -- mv --replace /Machines/older/ /Machines/upgraded/ --profile workshop
# quit Cursor
chatkeep queue execute
# if Cursor is still open:
# ✖ Cursor is running: default (pid …).
#   Close Cursor, then run: chatkeep queue execute
# chatkeep: cursor-running; queued: 1 pending; run later: chatkeep queue execute
```

A command for both tools runs Claude Code's half first. When Cursor is open, only Cursor's half waits: the hint queues it with `--tool cursor`.

<details>
<summary><b>Queue details</b></summary>

<br>

`queue list` (alias `ls`) shows pending, failed, skipped, and interrupted entries. Successful runs are removed from the queue (and already logged in `chatkeep history`). `queue rm` removes any status by id. `queue clear` empties the whole file. `queue retry [id...]` resets failed/skipped entries to pending (`queue retry` alone resets all of them). `queue execute` requires the tools its pending entries change to be closed (except `-n`, which replans only, asks nothing, and writes nothing): Cursor for entries that touch Cursor, and a free project for entries that touch Claude Code. It re-plans against live data under each entry's stored cwd (up to 8 plans at a time, each shown with a spinner and its time), confirms once, then runs pending entries one by one in order, since later entries build on earlier ones (stop on first failure unless `--continue-on-error`). Each finished entry leaves a `✔`/`✖` line with how long it took. A crash mid-entry leaves that row failed as interrupted so the next execute does not rerun it. `queue execute` exits **1** when any entry in that run failed or was skipped. At execute time relative paths (including a relative `--replace` result) resolve against that stored cwd, exactly as if you ran the command from there, and workspace or chat ids stay as typed (hints keep the original argv; `queue list` shortens long commands to fit the terminal, and `queue list --full` shows them exactly as stored). The queue file is `~/.chatkeep/queue.jsonl` (override with `CHATKEEP_HOME`).

</details>

## 🧰 Commands

Without `--tool`, a command that names a project runs for every tool that has it. A command with no arguments opens a picker; with both tools installed it first asks which one. `chatkeep` on its own prints the help.

| Command                                  | What it does                                                     |
| ---------------------------------------- | ---------------------------------------------------------------- |
| `chatkeep ls [ID]`                       | List projects, or the chats of one. Alias: `list`.               |
| `chatkeep mv [FROM] [TO]`                | Repath chats after a folder moved. Alias: `move`.                |
| `chatkeep cp [FROM] [TO]`                | Copy a project's chats to another folder. Alias: `copy`.         |
| `chatkeep split [SOURCE] [TARGETS...]`   | Copy chats from one project into separate projects.              |
| `chatkeep combine [TARGET] [SOURCES...]` | Pull chats from several projects or single chats into one.       |
| `chatkeep rm [TARGET]`                   | Remove a project's chats, or one chat. One confirmation.         |
| `chatkeep export [TARGET] [FILE]`        | Write a `.chatkeep` archive. One archive holds one tool.         |
| `chatkeep import [FILE] [TO]`            | Restore an archive, optionally into another folder.              |
| `chatkeep stats`                         | Projects, chats, disk, tokens, and models.                       |
| `chatkeep history`                       | The local command log of the last 30 days.                       |
| `chatkeep queue ACTION`                  | Queue write commands while a tool is open. Exit 75 when blocked. |

<details>
<summary><b>Cursor only:</b> <code>chatkeep cursor …</code></summary>

<br>

| Command                                    | What it does                                                                   |
| ------------------------------------------ | ------------------------------------------------------------------------------ |
| `chatkeep cursor save [ID] [TO]`           | Attach an unsaved `Workspaces/<ts>` session to a folder or `.code-workspace`.  |
| `chatkeep cursor rx [TARGET]`              | Rebuild registry refs, rewrite leftover paths, clear caches. Alias: `reindex`. |
| `chatkeep cursor cache clear\|scan\|stats` | Clear, rescan, or inspect the [index](#-index).                                |

</details>

<details>
<summary><b>Claude Code only:</b> <code>chatkeep claude …</code></summary>

<br>

| Command                                          | What it does                                                           |
| ------------------------------------------------ | ---------------------------------------------------------------------- |
| `chatkeep claude accounts ls`                    | The accounts of the desktop app and how many chats each one lists.     |
| `chatkeep claude accounts cp [FROM] [TO]`        | List the chats of one account under another, once.                     |
| `chatkeep claude accounts name [ACCOUNT] [NAME]` | Give an account a name to show and type instead of its id.             |
| `chatkeep claude accounts doctor`                | Show which account the desktop app, a session, and the last login use. |
| `chatkeep claude accounts prune`                 | Remove what `.claude.json` caches for accounts no longer in use.       |
| `chatkeep claude connectors [ls]`                | The connectors of every account, and the servers local on this Mac.    |
| `chatkeep claude connectors make-local [NAME]`   | Add a connector to Claude Code, for every account at once.             |
| `chatkeep claude connectors remove-local [NAME]` | Take such a local server out of Claude Code again.                     |
| `chatkeep claude connectors todo`                | What to add or remove in Claude itself, per account, with the page.    |
| `chatkeep claude gateway [ls]`                   | Your own connectors behind chatkeep, their sign-ins and tools.         |
| `chatkeep claude gateway add`                    | Add a service by name and address, once for every app.                 |
| `chatkeep claude gateway sign-in KEY`            | Sign chatkeep in to it, in the browser.                                |
| `chatkeep claude gateway tools KEY`              | Choose which of its tools the gateway hands on.                        |
| `chatkeep claude gateway address`                | The gateway as one address for Claude Code, Cursor and other clients.  |
| `chatkeep claude gateway address on`             | Keep that address answering in the background, from login on.          |
| `chatkeep claude gateway address new`            | Make a new address when the old one leaked.                            |
| `chatkeep claude gateway log`                    | Which app used which tool at the address, and whether it worked.       |
| `chatkeep claude gateway log clear`              | Empty that log.                                                        |
| `chatkeep claude plugins [ls]`                   | The plugins of every account, and the ones installed on this Mac.      |
| `chatkeep claude plugins make-local [NAME]`      | Install an account's plugin in Claude Code, for every account.         |
| `chatkeep claude plugins remove-local [NAME]`    | Uninstall such a plugin again.                                         |
| `chatkeep claude plugins todo`                   | What to add or remove in Claude itself, per account, with the page.    |
| `chatkeep claude sync [PROFILE]`                 | Bring the accounts of a sync profile in step, in both directions.      |
| `chatkeep claude sync set NAME [ACCOUNT...]`     | Create or replace a sync profile; without accounts, pick them.         |
| `chatkeep claude sync add NAME [ACCOUNT...]`     | Add accounts to a sync profile; without accounts, pick them.           |
| `chatkeep claude sync profiles`                  | Show the sync profiles and whether the background sync runs.           |
| `chatkeep claude sync rm NAME [ACCOUNT...]`      | Remove accounts from a sync profile, or the whole profile.             |
| `chatkeep claude sync watch [PROFILE]`           | Keep syncing whenever a list changes, until stopped.                   |
| `chatkeep claude sync auto on\|off\|status`      | Run that watcher in the background from login on.                      |
| `chatkeep claude sync log`                       | Show what the syncs changed: what, how, for which account.             |
| `chatkeep claude sync pending [PROFILE]`         | Show what was deleted in one account only, or differs between them.    |
| `chatkeep claude sync items [PROFILE]`           | Show every chat, task and environment, per account, and its state.     |
| `chatkeep claude sync decide NAME ...`           | Remove, keep or put back what waits; choose a version.                 |
| `chatkeep claude sync restore-environments`      | Put the newest backup of the app's whole page storage back.            |
| `chatkeep claude cache clear\|stats`             | Clear or inspect the index of the transcripts.                         |

See [Claude Code](#-claude-code) for what each of these does.

</details>

<details>
<summary><b>Chatkeep itself</b></summary>

<br>

| Command                   | What it does                                                |
| ------------------------- | ----------------------------------------------------------- |
| `chatkeep help [COMMAND]` | The help screen, or every option of one command.            |
| `chatkeep update`         | Download, verify, and install the latest release.           |
| `chatkeep uninstall`      | Remove the binary, its PATH entry, and the background sync. |
| `chatkeep github`         | Open the repository in the browser.                         |

</details>

<details>
<summary><b>Command notes</b></summary>

<br>

`chatkeep update` checks `SHA256SUMS`, then replaces the binary in `$CHATKEEP_INSTALL` or `~/.chatkeep/bin`.

`chatkeep github` opens https://github.com/SherinBloemendaal/chatkeep.

`mv` and `cp` change the tools' own records only, never your project folder. `--project` also moves or copies the real folder, and is refused when the destination parent is missing.

`split` copies by default. `--move` removes the chats from the source.

`combine` copies by default (`--copy`). `--move` removes the chats from the sources. The target can be an existing project, or a real folder (for Cursor also a `.code-workspace` path) that `chatkeep` creates a project for. Sources are whole projects or individual chat ids. With both tools installed, each tool gets the sources it knows.

`cursor rx` rebuilds the chat registry from the workspace's `workspace.json`: it fixes stale `workspaceIdentifier` entries, adopts chats that still point at this path from a workspace id that no longer exists, rewrites their old paths, and clears caches.

`ls` columns for Cursor: dest (present, missing, or none), workspace, kind (folder, code-workspace, unsaved, empty-window, remote), profile, chats, subagents, size, and the first 8 characters of the hash. Missing destinations come first, then the largest workspaces. `--unsaved` limits the table to unsaved sessions. The profile column names the Cursor installation (see [Profiles](#-profiles)), plus `/NAME` for a VS Code profile other than the default one.

For Cursor, `stats` only reports what Cursor records: usage cost and requests, the context size at the last turn, and message tokens, each with the number of conversations that carry it. Message tokens are partial: only counts stored inline in the chat are included, and newer chats store tokens per message. `ls` and `stats` open the databases read-only and never create files next to them.

A missing destination is a warning. That item is skipped.

</details>

### Shared flags

| Flag                | Effect                                                 |
| ------------------- | ------------------------------------------------------ |
| `-n`                | Dry-run. Show the plan and write nothing.              |
| `-y`                | Skip the single warning prompt.                        |
| `--profile NAME`    | Limit the run to one Cursor installation. Cursor only. |
| `--tool TOOL`       | Only `cursor` or `claude`. Default: every tool found.  |
| `--replace FROM TO` | Batch-rewrite a path prefix.                           |
| `--regex`           | Treat `--replace` FROM as a regular expression.        |
| `--unsaved`         | Only unsaved `Workspaces/<ts>` sessions. Cursor only.  |
| `--color WHEN`      | Color output: `auto` (default), `always`, or `never`.  |
| `--json`            | One JSON document on stdout; never asks. See below.    |

`auto` colors a terminal and honors `NO_COLOR`, `CLICOLOR_FORCE`, `FORCE_COLOR`, `CLICOLOR=0`, and `TERM=dumb`.

### Command flags

| Flag                   | Commands            | Effect                                                |
| ---------------------- | ------------------- | ----------------------------------------------------- |
| `--project`            | `mv`, `cp`          | Also move or copy the real project folder.            |
| `--move`               | `split`, `combine`  | Move the chats instead of copying them.               |
| `--assign CHAT=TARGET` | `split`             | Send one chat to TARGET instead of the suggestion.    |
| `--copy`               | `combine`           | Keep the chats in the sources (the default).          |
| `--overwrite`          | `import`            | Replace chats that already exist instead of skipping. |
| `--continue-on-error`  | `queue execute`     | Keep going after an entry fails.                      |
| `--full`               | `queue list`        | Show stored commands in full instead of shortened.    |
| `--fresh`              | `ls`, `stats`       | Read every file again, then refresh the index.        |
| `--full`               | `cursor cache scan` | Rebuild the index from scratch.                       |

### Examples

```bash
chatkeep mv --replace /Machines/older/ /Machines/upgraded/ -y
chatkeep cursor save 1700000000000 ~/projects/foo
chatkeep split 0123456789abcdef0123456789abcdef ~/projects/api ~/projects/frontend
chatkeep combine ~/projects/api aaaaaaaabbbbbbbbccccccccdddddddd 9f8e7d6c5b4a39281706f5e4d3c2b1a0 --move
chatkeep cp ~/projects/api ~/projects/api-v2 --tool claude
chatkeep claude accounts cp 1a2b3c4d
```

### JSON output

`--json` makes any command print exactly one JSON document on stdout, for apps and scripts:
`{"ok": true, "command": ..., "dry_run": ..., "results": [{"tool": ..., "data": ...}]}`, or
`{"ok": false, "error": {"kind": ..., "message": ..., "hint": ..., "queue_args": ...}}` with a
non-zero exit code. It never asks: a missing argument is an error, and a write command needs `-n`
or `-y`. `update`, `uninstall`, `github`, `help`, and `claude sync watch` have no JSON output.
[docs/json.md](docs/json.md) describes every command's output.

```bash
chatkeep ls --json
chatkeep mv -n --json ~/old/app ~/new/app
```

## 📇 Index

For Cursor, `ls`, `ls <id>`, `stats`, the pickers, and the split auto-suggest read from a persistent index in `~/.chatkeep/index.db`. The first `ls` or `stats` for an installation builds it in the foreground. Later runs render from the index at once, print a dim `as of HH:MM` note on stderr, and start `chatkeep __refresh-index` detached in the background, at most once a minute.

> [!TIP]
> Write commands never trust the index: they read live data before and while they write. After a successful write the installation is marked dirty, so the next read refreshes it first.

| Command                                        | What it does                                                                                    |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `chatkeep cursor cache stats`                  | Index size and schema, last scan and stale sources per installation, and the background status. |
| `chatkeep cursor cache scan [--profile NAME]`  | Refresh now with progress bars. `--full` rebuilds. `-n` only lists what is stale.               |
| `chatkeep cursor cache clear [--profile NAME]` | Delete the index, or only one installation's rows. One confirmation. Refused during a refresh.  |

`--fresh` bypasses the index for one `ls` or `stats` and refreshes it afterwards. `CHATKEEP_NO_INDEX=1` turns the index off completely, for both tools.

Claude Code has its own index in `~/.chatkeep/claude-index.db`: one row per transcript with the folder it runs in, its title, its tokens and models, keyed by the file's size and modification time. Every `ls` or `stats` reads only the transcripts that changed, drops the rows of transcripts that are gone, and so is always current; there is no background refresh and no `as of` note. `chatkeep claude cache stats` shows it, `chatkeep claude cache clear` deletes it. `CHATKEEP_HOME` moves chatkeep's state directory (history, backups, index) away from `~/.chatkeep`.

Chatkeep used to be called crepath. The first run with the default home moves the old `~/.crepath` state (history, queue, backups, index) into `~/.chatkeep`, and leaves `~/.crepath/bin` behind so `crepath uninstall` can still remove the old binary and its PATH line.

<details>
<summary><b>How the background refresh works</b></summary>

<br>

That refresh opens Cursor's databases read-only, re-reads only the files whose size or modification time changed (`state.vscdb` and its `-wal`, `storage.json`, and each workspace's `workspace.json` and `state.vscdb`), and reads chat data only for chats whose header changed. `~/.chatkeep/index.lock` lets one refresh run at a time, and `~/.chatkeep/refresh.log` keeps its output, trimmed to the newest 64 KB once it passes 256 KB.

</details>

## 🔀 Split assignment

`split` asks which chats go where. Three modes, in this order:

1. **Auto-suggest (default).** For each chat, touched file paths (for Claude Code: the files its tools read or wrote) are mapped to the longest matching target root. A table shows the title, date, and suggested targets. Space toggles targets. Chats with no evidence stay **unassigned** until you pick a target.
2. **All to all.** Every chat is copied to every target.
3. **Manual.** Pick chats per target, with no suggestions.

`--assign CHAT=TARGET` decides for one chat on the command line (repeat it as needed; `CHAT=` leaves a chat out). Chats without it keep the suggestion.

## 🧳 Export archive

For Cursor, `export` writes a `.chatkeep` gzip archive: the `workspaceStorage` directory, the projects directory, `composerHeaders` rows, composer-keyed `cursorDiskKV` rows, the `agentKv` blobs those chats reference, a `storage.json` excerpt, and a manifest with version and checksums. Rows keep their SQLite type, so `NULL` and binary values survive. `export` refuses to overwrite an existing file.

`import` verifies every checksum, rejects unsafe paths and ids, and writes in one transaction. Chats that already exist are skipped unless you pass `--overwrite`. With `TO`, the workspace id is recomputed for that path and the chats' paths are rewritten to it.

For Claude Code, the archive holds the project folder from `~/.claude/projects` (transcripts, subagents, tool output, memory), the rewind checkpoints in `file-history`, the project's entry in `~/.claude.json`, its lines of the prompt history, and the desktop app's entries. `import` restores each of those, keeps settings and memory files the folder already has, and rewrites the paths when `TO` names another folder.

## 🤖 Claude Code

Every shared command works on Claude Code. Without `--tool`, a command runs for every tool that has the project: `chatkeep mv ~/old ~/new` repaths the Cursor workspace and the Claude Code project in one go.

Claude Code keeps one folder per path in `~/.claude/projects/`, named after the path with every character outside `A-Z`, `a-z`, and `0-9` turned into `-` (paths longer than 200 characters are cut and get a hash, exactly as Claude Code does). `CLAUDE_CONFIG_DIR` is honored for both `~/.claude` and `.claude.json`.

| Command   | What it does for Claude Code                                                                                                                                                                                                                      |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mv`      | Moves the project folder, or merges it into the destination's, and rewrites the old path in transcripts, subagent transcripts, tool output, and memory. Moves the entry in `~/.claude.json`, and repoints the prompt history and the desktop app. |
| `cp`      | Gives the new folder its own copy of every chat, under a new session id, with the paths rewritten. Copies memory, settings, rewind checkpoints, and the desktop app's entries.                                                                    |
| `split`   | Hands chats to the projects of other folders, as copies or with `--move`. The paths a chat mentions stay as they are: the files it worked on did not move.                                                                                        |
| `combine` | The same, from several projects or single sessions into one.                                                                                                                                                                                      |
| `rm`      | `rm PATH` removes a project, `rm SESSION_ID` one session, with everything keyed to those sessions: `file-history`, `session-env`, `todos`, the prompts in `history.jsonl`, and the desktop app's entries.                                         |
| `export`  | Packs the project into a `.chatkeep` archive (see [Export archive](#-export-archive)).                                                                                                                                                            |
| `import`  | Restores it, optionally into another folder.                                                                                                                                                                                                      |
| `stats`   | Projects, sessions, subagents, tokens (each answer counted once), models, and sessions per month.                                                                                                                                                 |

A merge stops before it starts when both projects hold a different file with the same name. Identical files are kept once, and the two `memory/MEMORY.md` indexes are merged line by line.

A copied chat is a chat of its own. It does not keep the link to the remote session of its original, so the two never write to the same one.

### Desktop app accounts

The Claude desktop app keeps its chat list per account. The chats themselves live in `~/.claude/projects` and belong to no account, so after you sign in with another account the old chats are still on disk but no longer listed.

```bash
chatkeep claude accounts ls          # every account, and how many of its chats are still on disk
chatkeep claude accounts cp OLD      # list the chats of OLD under the account signed in now
```

`OLD` is an account: its name, its e-mail address, or its id or the start of it. Leave it out and chatkeep asks which account to copy from. `accounts cp` copies only the list entries, never a transcript: both accounts then open the same chat. It skips chats without a transcript on this machine and chats the account already lists, never overwrites an entry, and leaves out what belongs to the old account (its remote session and its connectors). Restart the desktop app to see them.

### Naming accounts

The desktop app lists an account only by its id. chatkeep shows a readable label instead wherever it can: the name you gave the account, or else its e-mail address. It finds an address in two places on this machine: where Claude Code writes one down (the last login in `.claude.json`, and the session chatkeep runs in when you start it from Claude Code), and in the data the desktop app keeps for the account it has open. From the app it also learns your own name and the names of your organizations, so an organization shows by its name instead of the start of its id.

The app keeps this only for the account that is open, so chatkeep remembers what it saw. It reads these few facts and nothing else from the app's data, and never changes it. An account that was not open in the app since you started using chatkeep shows the start of its id until you open it once in the app, or name it:

```bash
chatkeep claude accounts name             # pick an account from a list, then type its name
chatkeep claude accounts name 1a2b work   # or name it in one go
chatkeep claude accounts name work --clear
```

Every command that takes an account accepts its name or e-mail address too, in any case. Names are in `~/.chatkeep/accounts.json`.

### Which account is in use

```bash
chatkeep claude accounts doctor   # the account of the desktop app, this session, and the last login
chatkeep claude accounts prune    # remove the caches .claude.json keeps for other accounts
```

The desktop app passes the account it is signed in with to every Code session it starts. The `oauthAccount` in `.claude.json` is only the last account any Claude Code logged in with, the copy the desktop app runs included, so after switching accounts it can name another account without anything being wrong. `accounts doctor` shows all three side by side, says when a session still runs with the account from before a switch (start a new session), and tells you whether a `claude` command is on your `PATH`.

Claude Code also keeps a few caches per account or organization in `.claude.json` and never drops those of an account it no longer uses. `accounts prune` removes them for every account other than the desktop app's, the current session's, and the last login's. It shows what goes and asks first (`-n` previews, `-y` skips the question), reads the file again right before writing so nothing Claude Code saved in between is lost, and keeps a copy in `~/.chatkeep/backups/claude-json-*.json`. A running Claude Code may write the entries of its own account back, which is harmless. Keys chatkeep does not know are never touched.

### Syncing accounts

`accounts cp` is a one-off. A sync profile keeps accounts the same from then on:

```bash
chatkeep claude sync set work        # check the accounts that share chats, tasks and environments
chatkeep claude sync                 # sync every profile now
chatkeep claude sync auto on         # and keep doing it in the background
```

A profile is a named group of accounts, so work accounts sync with work accounts and private ones with private ones. An account belongs to one profile at most.

Change a profile one account at a time:

```bash
chatkeep claude sync add work                  # pick accounts to add from a list
chatkeep claude sync add work me@new.test      # or name them
chatkeep claude sync rm work old               # take an account out
chatkeep claude sync rm work                   # in a terminal: asks whether some accounts or the whole profile go
```

Without accounts, `sync set` and `sync add` show a checkbox list: space checks an account, enter saves. Each row shows who the account is, how many chats it lists, when one was last active, and that chat's title. `sync set` starts with the profile's current accounts checked, so unchecking one removes it; accounts that sync in another profile are left out of the list. Outside a terminal, name the accounts. `sync rm NAME` with `-y` or outside a terminal removes the whole profile, as before. A profile keeps at least two accounts, and an account that stays keeps what the profile remembers about its deletions.

Inside a profile the sync goes both ways:

- **Add.** A chat one account lists is listed by all of them.
- **Update.** When two accounts hold a different entry for the same chat (a new title, pinned, archived), the entry whose file changed last wins. The copy keeps that file time, and each account keeps what belongs to it (its remote session and its connectors).
- **Remove, only after you say yes.** A chat that an account listed at the last sync and no longer lists was deleted there. It is never added back. It leaves the other accounts only when you say so: run `chatkeep claude sync` in a terminal and confirm, or decide per chat. `chatkeep claude sync pending` lists the chats that wait, and `chatkeep claude sync decide NAME --remove ID --keep ID --restore ID` removes a chat from the other accounts, keeps it there and stops asking, or lists it again in the account that deleted it. The Chatkeep app asks the same with Decide… on its Chats screen. `-y` on a sync, the watcher, and the background runner never remove anything.

While the desktop app is open, changes to the lists it holds wait, because the app would write its own copy back; new chats are still added, and show after a restart of the app. The app holds one organization of one account at a time. chatkeep reads which one from the app's own log (`main.log`), so only that organization waits: the other organizations of the account, and the other accounts, get their changes at once. The waiting changes are made as soon as the app is quit or switched to another organization. When the log does not say beyond doubt which organization is open (no log, a switch that is still under way, lines from before the app started), every organization of the signed in account waits, as a safe fallback. A list the app has left is free, with one exception. With several accounts signed in, the app keeps a chat that is at work when it switches account or organization, and goes on saving that chat's entry in the list it left, also after the chat has finished. Such a chat waits in that list until the app is quit, or has gone back to that organization and away again. The app does not say which chats it kept, so chatkeep takes a chat for kept when it runs in a process that started before the switch (the app ends every other process when it switches, so a chat you work on afterwards is free), ran in such a process at an earlier look (one taken more than ten seconds after the switch, when the app has ended the processes it does not keep), or has an entry that was saved after the switch by something other than chatkeep. What chatkeep needs to remember for that (the chats it saw running, and the entries it wrote itself) is in `~/.chatkeep/sync-held.json`, and goes when the app quits. When the app's log no longer goes back to when the app started, chatkeep cannot tell which lists the app left: a chat that runs, or was saved since the app started by something other than chatkeep, then waits everywhere outside the open organization, and the sync says so; quitting the app once ends that. While the app's settings file cannot be read (the app may be writing it), every list counts as in use for that moment. `chatkeep claude sync pending` says how many changes wait for the app, for which account and organization. `chatkeep claude sync items` shows every chat, scheduled task and environment of a profile, which accounts list it, and whether it is in sync, waits for the app, or waits for your decision; it changes nothing.

`chatkeep claude sync watch` looks at the chat and task lists and the environments every few seconds (`--interval`) and syncs when one changed or the desktop app switched accounts or organizations. While changes wait for the app, it also looks at the app alone once a second (is it still running, did it switch), which costs next to nothing, and syncs at once when it quit or switched: so the changes are made even when the app is quit and opened again right away. `chatkeep claude sync auto on` runs that watcher from login on (a launch agent on macOS; on other systems start `sync watch` yourself), `auto off` stops and removes it, and `chatkeep uninstall` removes it too. The profiles are in `~/.chatkeep/sync.json`.

A sync also covers the scheduled tasks of the desktop app. Each account keeps its own list of them (`scheduled-tasks.json`, next to its chat list), so a task only runs while you are signed in with the account that made it. chatkeep lists every task for every account of the profile: the copy that changed since the last sync decides the schedule and the settings, and the newest run time goes to all, so a task that ran under one account is not run again by the next. A task with a new cron keeps its run times, as the app keeps them; a one-time task set to a new time only takes the run times that go with that time, as the app clears them then. What a run leaves in a task, and what the app keeps per account (the chat it reports to, approvals, its space and projects in the organization), stays with each account and is no change. As approvals stay with their account, a task copied to another account may ask for permission again the first time it runs there; a task that moves to another host loses its approvals in every account, as it does in the app. A task moved to the cloud in one organization stays switched off there, whatever other accounts do. A task the desktop app imported from another account of the profile (named `<id>-imported`) is left where it is: it is not copied, and the task it came from does not go to that account as well, so it does not run twice. A plan that waited for your yes leaves out a task whose list changed in the meantime; the next sync takes it up. A copy an account brings along when it joins the profile is no change: it takes the profile's copy. A task that reaches another account, or is switched on or rescheduled there, does not catch up there on runs it missed before. An account gets its task list from the desktop app the first time it is signed in; until then its tasks are left alone and the sync says so. A task keeps the permission mode it had. A task the desktop app would not read (one wrong field makes it empty the whole list) is not copied, and the sync says so. A list that already holds such a task is left alone, and nothing missing from it counts as deleted; once the app has saved that list again, the tasks it dropped come back to it. A task deleted in one account waits for the same decision as a chat (`task:ID` in `sync pending` and `sync decide`). The desktop app reads the task list of the organization it is open with once and writes its own copy back, so every task change for that organization waits until the app is quit or switched to another one (for every organization of the account when the app's log does not say which one is open). What a task does is a file in `~/.claude/scheduled-tasks`, which belongs to no account and is not copied. What chatkeep records about tasks is in `~/.chatkeep/sync-tasks.json`, apart from the profiles, so an older chatkeep that still runs does not lose it. When that file cannot be read, chats still sync, tasks are left alone with a warning, and the file is left as it is. A task list that cannot be written does not undo the chats of that sync.

A sync also covers the saved environments of the Code tab of the desktop app: a name, the folder a session starts in (on this computer or over SSH), its extra folders, and model, effort, worktree and fast mode. Cloud environments belong to an organization and are not synced.

- **Same name, same environment.** Accounts hold the same environment when they hold one of that name; outer spaces and upper or lower case make no difference for the match, but the spelling itself has to agree like everything else. Each account keeps its own id for it and its own "last used". The organizations of one account share its environments, so they count as one.
- **Add and update.** An environment one account has goes to the others. When one account changed it since the last sync, that version goes to the others. A rename in one account renames the unchanged copy in the others.
- **Model and effort belong to the folder.** The desktop app keeps one model, effort and fast mode per folder and account, not per environment. So a copy sets them for that folder in the account it goes to. For the same reason, picking another model or effort for a folder in the Claude app, also for a session you start there without any environment, counts as a change of every environment on that folder in that account, and goes to the other accounts as one. When another environment of an account starts in the same folder with another model or effort, a copy is not made on its own: you choose.
- **You choose when they differ.** When two accounts both changed an environment, or each made one of the same name, chatkeep never picks: not a sync you run, not the watcher. `chatkeep claude sync pending` shows the versions, who holds them, when each was last used and what differs. `chatkeep claude sync decide NAME --use env:NAME=ACCOUNT` gives every account that account's version; `--keep-apart env:NAME` lets each keep its own and stops asking until one of them changes. An ID or key may be the start of one; with `--exact`, only whole keys and accounts count, and one that matches nothing is an error that changes nothing. `--expect env:NAME=FINGERPRINT` (the fingerprint `sync pending --json` shows) makes the choice only while the environment still differs exactly as it was shown. `chatkeep claude sync` in a terminal asks the same, per environment: a version by its number, keep apart, or later. The Chatkeep app asks it with Compare… on its Environments screen.
- **A choice names what else it changes.** The version you choose brings its model and effort to its folder in each account that gets it, and so to any other environment of that account on the same folder. `sync pending` lists those beforehand ("choosing one also changes"), and the decision reports each one (`choosing Api also changes the model of environment Api tests in ...`) and logs it as an update. Such an environment was not edited by anyone, so it is not carried on to further accounts by itself: it waits for a choice of its own until every account holds one version of it.
- **Remove, only after you say yes.** A deleted environment waits for the same decision as a chat (`env:NAME` in `sync pending` and `sync decide`).

The desktop app keeps the environments in its own storage (the page storage of claude.ai inside the app: a LevelDB database in `Local Storage/leveldb` in the app's data folder, mirrored in `ccd-session-presets.json`), and holds it for as long as it runs. So chatkeep reads them at any time, from a copy, but **writes them only while the desktop app is quit**. Until then every environment change waits and the sync says so (`2 environment changes wait until the Claude app is quit; sync again then`); in `sync decide`, removing, putting back and choosing a version wait as well, while keeping and keeping apart work at once. On Windows chatkeep does not write the environments yet, and says so.

Before each write, chatkeep copies that database and the mirror file to `~/.chatkeep/backups/environments/`, one folder per write named after its time, and keeps the newest 10. After the write it reads back what it wrote, and puts the copy back itself when that does not match. A write that fails leaves the chats and scheduled tasks of that sync as they are and is reported in full, with the backup it put back or, when the app was started in the meantime, the backup it could not put back. A database file that is damaged, or caught half written, is "cannot be read right now": the environments are left alone and the rest of the sync goes on. The files chatkeep makes in the app's storage are readable by you only, as the app's own are, and the app's own log files there stay as the app left them.

To put the newest backup back yourself, quit the desktop app and run `chatkeep claude sync restore-environments`. **This is not only about environments.** That database is the whole page storage of the Claude app: the environments of every account, whether it syncs or not, and whatever else the app keeps there. All of it goes back to the moment of the backup, and what the app stored there since is replaced. The command shows when the backup was taken and how long ago that is before it asks, and after your yes it puts back that backup only. `--backup ID` (the id `-n --json` shows) does the same without asking: when a newer backup was made since, nothing changes. It first backs up what is there now, so running it once more undoes it, and it only removes the old storage after the backup is in place and reads back correctly; if chatkeep is stopped halfway, its next run moves the storage back and says so. An older backup is a folder you can copy back by hand (`leveldb` to `Local Storage/leveldb`, and `ccd-session-presets.json`). After a restore, chatkeep no longer assumes which version the accounts agreed on: what differs waits for your choice. In the Chatkeep app, Restore Backup on the Environments screen does the same.

This part follows how claude.ai stores environments today, which is not a public format. chatkeep writes only a store whose layout it knows and whose values are in the form it knows (version 4). When claude.ai changes that, chatkeep stops, changes nothing and says so (`environments left alone: ...`), until a newer chatkeep knows the new form. An account that never opened the Code tab has no environments in the store yet: it is left alone with a note until the app has made them.

What chatkeep records about environments is in `~/.chatkeep/sync-environments.json`, apart from the profiles. When that file cannot be read, chats and tasks still sync, environments are left alone with a warning, and the file is left as it is. When it cannot be written, the sync still succeeds and warns: until it can be, a sync may ask again about environments you already decided.

`chatkeep claude sync log` shows what every sync changed, newest last: when, whether a chat, a scheduled task or an environment was added, updated, or removed, its title (a task or an environment is marked as one), which fields differed, for which account, and whether you or the watcher did it. The app saves an open chat every few seconds, and rewrites a task list each time a task runs, so the same update repeated in a row is one line with a count. `--last ROWS` sets how many rows to show (30 by default). It also shows each connector or plugin that `chatkeep claude connectors make-local` or `remove-local` (or the same for `plugins`) added to or took out of Claude Code, by name only. The log is `~/.chatkeep/sync-log.jsonl` and keeps its newest part once it passes 512 KB.

> [!NOTE]
> This only covers chats that ran on this machine. Chats that ran in Anthropic's cloud (claude.ai/code) are stored with the account they were started under, and no local tool can move those.

> [!IMPORTANT]
> chatkeep refuses to touch a Claude Code project while a session runs in it (it reads `~/.claude/sessions/` and checks each process), and refuses to change entries the desktop app lists while the app is open, because the app would write its own copy back. Adding new entries is safe while it runs. Every change goes through the same undo journal in `~/.chatkeep/backups`, so a failure halfway puts every file back.

### Connectors and plugins across accounts

Two kinds of things give Claude tools, and they follow different rules.

- **Local** ones belong to this machine and work under every account: the servers of Claude Code (`mcpServers` in `~/.claude.json`), its plugins and the skills in `~/.claude/skills`, and the servers and extensions of the desktop app itself. The Code tab of the desktop app starts Claude Code with your user settings, so it has them under every account. Chat and Cowork do not read them.
- **Account** ones live on Anthropic's side, per account and organization: the claude.ai connectors and the account plugins. No file on this machine changes them.

```bash
chatkeep claude connectors            # every connector: which accounts have it, what is local
chatkeep claude plugins               # the same for plugins
chatkeep claude connectors make-local Plane   # add it to Claude Code, for every account at once
chatkeep claude plugins make-local spark      # install an account's plugin for every account
chatkeep claude connectors remove-local plane # take it out again
chatkeep claude connectors todo       # what to change in Claude itself, per account
```

The overview shows what the desktop app saved on this machine: the connectors in the chat records of each account, and the plugin lists it caches. One chat record only holds the connectors that chat was started with (the app leaves out the ones that were switched off or not connected then), so chatkeep takes the chats of the last 14 days of an account together. An account has a connector when one of those chats had it. It is called missing only when the account was active in the last 30 days and none of those chats had it; otherwise that is unknown. The footer says how recent the chats are.

`make-local` adds a connector as a server of Claude Code for your user (`http`, or `sse` for an address that ends in `/sse`; `--transport` decides otherwise), so it is ready under every account and you sign in once, with `/mcp` in Claude Code. Before it asks, it names the `claude` program it will run. A plugin is installed from its marketplace, or from the copy the desktop app keeps when it was uploaded (`--from upstream|cached` chooses). Before it writes, chatkeep lists the accounts it reaches and asks: a local server is used under every account on this machine, also accounts of another organization, whose rules may not allow it. An account that keeps its own connector for the same server gets it twice: Claude Code in a terminal then uses the local one only, the Code tab of the desktop app may list its tools twice. `todo` names those accounts.

chatkeep changes Claude Code's settings only through Claude Code's own command (`claude mcp add`, `claude mcp remove`, `claude plugin install`, `claude plugin uninstall`), because Claude Code rewrites `.claude.json` while it runs, and checks afterwards that the change is really there. It finds `claude` on your `PATH` (full folders only, and only a file that can run), or the copy the desktop app keeps when that sits where the app puts it and is yours alone to write; `CHATKEEP_CLAUDE_BIN` names another one. It never reads, copies or writes a token, a cookie or a Keychain entry of Claude, and never writes managed or policy settings.

Of an address chatkeep shows only what is certainly no secret: the name of the site, common words in front of it such as `api` or `staff-mcp`, and a few plain words such as `mcp`, `api` or `v1` behind it. Every other part shows as `...`. Such an address is never copied or put in a link, and is only made local when you type it yourself with `--url`; what you type has to be the address the connector really has, and is never repeated in the output, an error or the history; when Claude Code refuses it, its answer is not shown either. A plugin is only copied from the app's own cache, never through a link to somewhere else.

#### The gateway: your own connectors, once

`chatkeep claude gateway` makes chatkeep one MCP server at one address on this Mac. You add your services to it once, chatkeep signs in to each of them, and it hands on their tools to every app that uses the address (see below).

```bash
chatkeep claude gateway add --name Plane --url https://mcp.plane.so/http/mcp
chatkeep claude gateway sign-in plane   # opens the sign-in page of the service in your browser
chatkeep claude gateway tools plane --off delete_issue
chatkeep claude gateway address on      # once: the address, answering from login on
chatkeep claude gateway                 # what is there, signed in or not, and its tools
```

The tools are named `<connector>__<tool>`. A service that has no sign-in page takes a key instead: `chatkeep claude gateway set-key KEY` reads it from its input, never from the command line. `on`, `off`, `rename`, `remove`, `sign-out` and `refresh` do what they say. The address works on this Mac only; claude.ai in a browser and Claude on a phone do not see it, and a connector of Anthropic itself (it has no address) stays per account.

An older version of chatkeep put an entry "Chatkeep" in the Claude app's settings, so the app started the gateway itself. That is over: the gateway answers only at its address, and when the old entry starts it, it refuses. `chatkeep claude gateway uninstall` removes the old entry (it keeps a copy of the settings in chatkeep's backups first); quit the Claude app and open it again afterwards.

The sign-ins chatkeep gets this way, the keys you give it, and the key in the gateway's address (see below) are the only secrets chatkeep ever keeps. They are in your macOS login Keychain under the service `chatkeep-gateway`, never in a file, a log or an error, and chatkeep still never touches the Claude app's own tokens. chatkeep is not signed with a developer certificate, so it makes and reads these items through the system's `/usr/bin/security`; otherwise macOS would ask for your Keychain password again after every update. That means what runs as you on this Mac can read them the same way, as with other command line tools that keep their sign-in in the Keychain. The gateway signs in on macOS only.

##### One address for every MCP client

The gateway is one address on this Mac, for any MCP client: Claude Code in a terminal, Cursor, and others that speak MCP over HTTP. Add your connectors once to chatkeep, and every client that has the address gets their tools.

```bash
chatkeep claude gateway address on      # makes the address and keeps it answering, from login on
chatkeep claude gateway address         # shows it: http://127.0.0.1:47600/mcp/<key>
claude mcp add --transport http chatkeep http://127.0.0.1:47600/mcp/<key>
```

A client that takes a JSON config gets the same address, for example:

```json
{
  "mcpServers": {
    "chatkeep": { "url": "http://127.0.0.1:47600/mcp/<key>" }
  }
}
```

`address on` runs `chatkeep claude gateway serve --http` in the background (a login item, `dev.chatkeep.gateway`) and starts it again after an update of chatkeep; `address off` stops it and keeps the address. `address port PORT` picks another port when 47600 is taken. Without the background part, `chatkeep claude gateway serve --http` answers until you stop it. `serve` without `--http` does not serve: only the old Claude app entry starts it that way. The background part is for macOS only.

What to know about it:

- The address works on this Mac only. Nothing else on your network can reach it, and a web page cannot use it, not even one open on this Mac.
- The address holds a key. Anyone who has the whole address can use your connectors, with your sign-ins, so treat it like a password. When it leaked, `chatkeep claude gateway address new` makes a new one and the old one stops working at once; give the new one to your clients.
- The key is kept in `~/.chatkeep/gateway/address.json`, readable by you only, and is shown only by `chatkeep claude gateway address`, never in a log or an error.

`chatkeep claude gateway log` shows what used the address, newest first: when, which app (the name it gives itself, else its `User-Agent`), which connector and tool, whether it worked and why not, how long it took, and the answer's HTTP status. Requests the address turned away, such as one with a wrong key, are in it too. `--last N` (default 50), `--connector NAME` and `--failed` narrow it down, and `chatkeep claude gateway log clear` empties it without keeping a copy. The log is `~/.chatkeep/gateway/traffic.jsonl`, readable by you only, and holds at most the newest 5,000 requests. It never holds the key or any other part of the address, what a call sent, what came back, or any message a server wrote: only a short reason word such as `wrong_key` or `unreachable`.

What lives in an account, chatkeep cannot change. `chatkeep claude connectors todo` and `chatkeep claude plugins todo` list it per account: what to add or remove, the name and address to paste, where to click, and the page to open on claude.ai or in the desktop app. Those pages show the account that is signed in, so sign in with the account first.

## 💾 Where Cursor stores it

Workspace ids follow VS Code's formula. A folder hashes its path plus its birth time in milliseconds (rounded on macOS, floored on Windows) or, on Linux, its inode. A `.code-workspace` file or an unsaved `Workspaces/<ts>/workspace.json` hashes its config path, lowercased except on Linux. Paths are normalized first (absolute, no `.`/`..`, no trailing separator), and Windows paths use Cursor's `file:///c%3A/...` URI form.

| Platform | Workspace storage                                             |
| -------- | ------------------------------------------------------------- |
| macOS    | `~/Library/Application Support/Cursor/User/workspaceStorage/` |
| Linux    | `~/.config/Cursor/User/workspaceStorage/`                     |
| Windows  | `%APPDATA%\Cursor\User\workspaceStorage\`                     |

`chatkeep` also updates `workspace.json`, `globalStorage/storage.json`, the matching rows in `globalStorage/state.vscdb`, and `~/.cursor/projects/`.

> [!IMPORTANT]
> Every write command runs as one database transaction with an undo journal in `~/.chatkeep/backups`: the original image of each row it touches, plus copies of `storage.json` and the workspace files it changes. If a step fails, verification fails, or Cursor starts, everything is rolled back, including folder moves and transcripts. The journal is deleted after a verified run and kept only when a rollback could not finish. Free space is checked up front for the database log, the journal, and any copies.

## 👥 Profiles

Every Cursor installation on the machine is a profile: the default user data directory above, any sibling `Cursor*` directory next to it (`Cursor Nightly` becomes `nightly`), and every `~/.cursor-NAME` directory that Cursor was started on with `--user-data-dir ~/.cursor-NAME` (it becomes `NAME`). Each has its own `workspaceStorage`, `globalStorage/state.vscdb`, and `storage.json`. All of them write agent transcripts into the one shared `~/.cursor/projects/`, keyed by folder path.

`ls` and `stats` cover every profile. `stats` counts them and adds a table per profile with its workspaces, chats, subagents, and global database size. `--profile NAME` limits any command to one installation. `--profile NAME/PROFILE` narrows it to one VS Code profile (`userDataProfiles` in `storage.json`) inside it, and a bare VS Code profile name works when only one installation has it.

Write commands never mix installations. Without `--profile` they use the installation that holds the workspace or chat you name, ask in a terminal when several do, and otherwise stop and ask for `--profile`. Sources from different installations are refused, and so is a target that only exists in another installation. When a folder is open in more than one installation, `mv` moves only this installation's transcripts in `~/.cursor/projects/` and copies the rest of that directory, `export` leaves the other installations' transcripts out, and `mv --project` warns that the other installations will point at a missing folder.

## 🔨 Build from source

Requires Rust 1.88+.

```bash
git clone https://github.com/SherinBloemendaal/chatkeep
cd chatkeep
cargo install --path .
```

The README images in `assets/` are generated by `scripts/readme-images.py`.

## 📄 License

[MIT](LICENSE)
