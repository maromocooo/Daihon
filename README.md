<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/daihon-logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/daihon-logo-light.svg">
    <img alt="Daihon" src="assets/daihon-logo-light.svg" width="320">
  </picture>
</p>

<p align="center">
  <strong>English</strong> | <a href="README.ja.md">日本語</a>
</p>

# Daihon — the script format for scenario-driven development

[![CI](https://github.com/maromocooo/Daihon/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/maromocooo/Daihon/actions/workflows/ci.yml)

**Daihon** (台本, *"script"*) is the format of the script that drives development with coding agents—the product spec, every scenario you expect, their requirements, step-by-step checks and personas—and the tool that tracks **how far the spec, the scenarios and the implementation have come**.

Daihon does only that. It is one part of the [Gekidan](https://github.com/maromocooo/Gekidan) ecosystem:

| | Role | Writes to the script |
| :--- | :--- | :--- |
| **Daihon** | The format, and progress tracking (`validate`, `status`, `context`, `check`, `diff`, TUI) | — |
| **Sakka** | Writes the script with you in a dialogue (`sakka write`, `sakka add "…"`) | contents (spec, scenarios, requirements, steps, personas) |
| **Kantoku** | Watching, the daemon, fix loops, notices (`kantoku watch`, `kantoku daemon`, `kantoku notify`) | state (check results) |
| coding agents | Implementation | nothing |

People record what they verified on a real device with `daihon check` (or the TUI).
The format itself is specified in [docs/scenario-format.md](docs/scenario-format.md) (v1 and v2; Japanese). The crate that reads, validates and derives it, [`daihon-core`](crates/daihon-core/README.md), is shared by Kantoku and Sakka so that nobody keeps a second parser.

## Install

Requires Rust / Cargo 1.89 or later (`rust-version = "1.89"`, edition 2024):

```bash
git clone git@github.com:maromocooo/Daihon.git
cd Daihon
cargo install --path .
```

## Quick start (v2)

```bash
cd /path/to/your-project
daihon init --v2                     # .daihon.toml + daihon/spec.md + daihon/scenarios.md
daihon init-integration claude       # or agy / codex: a skill and an always-on rule for coding agents
sakka write                          # write the script with Sakka (a dialogue)
daihon validate                      # format check
daihon status                        # progress: one line per scenario, who passed each check
daihon context                       # steps and checks of the next scenario, for a coding agent
kantoku watch --root .               # watching is Kantoku's job
daihon check <scenario> <check> --pass --device "built-in keyboard"   # what a person verified
daihon approve persona <id>          # approve a persona (owner only)
daihon diff --since HEAD~1           # what changed in the scenario list
daihon view --serve                  # your to-dos and progress as a page on 127.0.0.1:8787, with approve / pass / fail buttons (from another Mac: ssh -N -L)
daihon tui                           # browse progress and record manual checks
```

v1 scripts (`scenarios/*.md`) keep working without migration: `validate`, `status`, `context`, `check` (written back into the Markdown) and the TUI read them as before. `daihon migrate` creates a v2 script from them when you decide to move.

## Commands

| Command | Description |
| :--- | :--- |
| `daihon init [--v2 [--project <id>] [--title <name>]]` | Create `.daihon.toml` and the script directory (v1 `scenarios/`, or v2 `daihon/`), add `.daihon/` to `.gitignore` |
| `daihon validate [path] [--json]` | Check the format and state consistency (v1 and v2) |
| `daihon status [--json]` | Scenario list and progress (v2: personas, one line per scenario, evidence, spikes, human checks, untriaged findings) |
| `daihon context [--scenario <id>] [--for worker\|yakusha] [--json]` | What a coding agent (or Yakusha) needs for the next scenario |
| `daihon check <scenario> <check> --pass\|--fail\|--reset` | Record a check verified by a person (v2: `by: human` in `state/`; v1: written back into the Markdown). `daihon check spike <id> --go\|--conditional <c>\|--no-go --reason <r> [--unmet p1,p2]` records a spike result (`--unmet` lists the criteria that were not met) |
| `daihon ci record --run <url> --workflow <file> --commit <sha> --conclusion <c> [--tests <passed>,<failed>]` | Append a record of a CI run to `state/ci-runs.json` (v2, `by: ci`; see "CI records") |
| `daihon ci list [--all] [--json]` | Read the CI records (by default the latest one for each repository and workflow; `--all` lists all of them, oldest first) |
| `daihon approve persona <id>` | Approve a persona (v2). Like `daihon check`, it refuses and leaves the state as it is when the environment carries an agent mark (a non-empty `DAIHON_AGENT`, which Kantoku puts on its fix-loop developer); so do the page's record buttons under `daihon view --serve`. After writing a human record, the hash of the written file is noted in `daihon/human-records.log` inside the git directory (so Kantoku does not count a human's record made during a developer's attempt against it) |
| `daihon diff [--since <ref>] [--json]` | Compare the scenario list at two points in git (v2) |
| `daihon view [--out <file>\|--serve [--port 8787]] [--since <ref>] [--visit-gap 30m]` | Render one self-contained HTML page (v2): "what you need to do" (approvals, manual checks, decisions) on top, then changes since you last viewed the page (scenarios added, changed or declined, failed checks and spike results, uncommitted ones included), progress, scenarios and personas. By default it compares with the end of your previous visit (a new visit starts after `--visit-gap`, default 30 minutes; the time is kept only in the local `.daihon/`); `--since <ref>` compares with that revision instead. `--out` pages have no buttons and show the record commands; `--serve` listens on 127.0.0.1 only, re-reads the script on every load, and lets you approve personas and record manual checks with buttons, accepted only with the per-server passphrase embedded in the page (state only; the script contents are never rewritten). The page and the record endpoint live in `daihon-core` (`page`, `viewserve`, `visit`) |
| `daihon spec` | Print the format specification |
| `daihon migrate [--dry-run]` | Create a v2 script from a v1 one (v1 files are kept) |
| `daihon tui` | Browse the script and progress; record `[manual]` checks (v1 and v2) |
| `daihon init-integration <agy\|codex\|claude> [--no-rules]` | Install the skill and always-on rule for coding agents (no lifecycle hooks) |
| `daihon build-info [--json]` | The commit and source hash the binary was built from, compared with the source now (see "Build information"; `DAIHON_BUILD_SOURCE` points it at another folder) |

## CI records

What someone learned by reading a CI run is kept as a CI record (`by: ci`), never as a human record, together with the run URL and the commit, so it cannot be mistaken for a check a person made on a real machine.

- `daihon ci record --run https://github.com/<owner>/<name>/actions/runs/<number> --workflow ci.yml --commit <7 to 40 hex digits> --conclusion success --tests 96,0` appends one record to `state/ci-runs.json` (earlier records are kept). A spike result read from CI is recorded with `daihon check spike <id> --go|--conditional <c>|--no-go --reason <r> --ci-run <url> --commit <sha> [--tests <passed>,<failed>]`; the previous result moves to the history.
- The tool does not check the run: it never looks at GitHub, and every record carries `run_checked: false`. Whoever records it reads the `test result:` lines in the run's log and passes the counts with `--tests`. A conclusion of `success` does not prove the tests passed (a CI can succeed while tests fail), so a record without counts is shown as having no test counts read, and `success` with one or more failed tests is refused.
- A malformed run URL, a commit that is not 7 to 40 hex digits or counts not in the `<passed>,<failed>` form are refused, and nothing is written.
- People and agents carrying the mark `DAIHON_AGENT` may both record CI results (`actor` is the mark, or `owner` without one). With `GEKIDAN_INSIDE_RUN` set (a process started inside a Kantoku run) it refuses and writes nothing. CI records are not added to `human-records.log`, and `daihon check` without `--ci-run` is still refused under the agent mark.
- `daihon status`, `daihon ci list` and the page of `daihon view` show these records as CI records whose run the tool did not check, with the run URL and the first 7 characters of the commit (the text output is in Japanese).
- The record format, reading, writing and validation live in `daihon-core` (`ci`). A `by: ci` record without `evidence.run_url`, `evidence.commit` or `evidence.run_checked` is a `V2-STATE-RECORD` error.

## Build information

`daihon build-info [--json]` prints the commit the binary was built from (unknown without git), the source folder it was built from (the whole repository, with `daihon-core` in it), the source hash then, the source hash now, and whether the source now is the same, different or cannot be compared (the text output is in Japanese). It has the same shape as `kantoku build-info`, so Kantoku's fix loop can tell a stale binary before its verdict.

- `--json` prints one object with exactly `name` (`daihon`), `version` (the same as `daihon --version`, which stays one line `daihon <version>`), `commit` (40 hex digits or `null`), `source`, `source_hash` (`sha256:` and 64 hex digits), `source_hash_now` (same form or `null`) and `source_check` (`same` / `different` / `unknown`); the exit code is 0.
- The source hash covers the path (relative to the source folder) and the contents of every file in the source folder except `.git`, `target/` and what git ignores (outside git: every file except `.git` and `target/`), `.rs` or not — never file times or permissions — so a merge, a branch switch or a stash that only changes times keeps it `same`. Every rebuild puts the hash of the source it was built from into the binary, also when only non-`.rs` files changed.
- `DAIHON_BUILD_SOURCE=<folder>` makes `daihon build-info` compare that folder as the source now; `source` shows it. When the folder does not exist, `source_check` is `unknown`, `source_hash_now` is `null` and the exit code stays 0.

## The lock held while writing state files

`daihon check`, `daihon approve persona` and the record buttons of `daihon view --serve` take an OS file lock (an exclusive `flock`, `LOCK_EX`) on `.daihon/state.lock` at the repository root only for the moment they write state files. If someone else holds it they wait a little and then write; if it is still held after 5 seconds they refuse and leave the state as it is (the page's buttons get a 503 and a JSON reason). It is separate from Kantoku's watch lock, so recording is not refused while a watch runs.

To take the same lock from another tool, take an exclusive `flock` on the same file (for example `perl -MFcntl=:flock -e 'open my $f, ">>", ".daihon/state.lock" or die; flock($f, LOCK_EX) or die; sleep 2'`).

When a human record (a manual check result or a persona approval) is made while Kantoku's watch or fix loop is running in the same repository, it is noted in `daihon/agent-time-records.jsonl` inside the git directory, and `daihon view` marks that record in "changes since you last looked" (a running watch holds `.kantoku/watch/watch.lock`; a running fix loop holds `.kantoku/fix/running.lock`).

## Committing approvals right away

A project that is run only by the daemon may set this in `.daihon.toml`, so that the approval file is committed on the approver's machine as soon as it is written:

```toml
[commit]
approvals = true
```

With it, `daihon approve persona <id>` records the approval and then commits only the script's `state/approvals.json` (also the first time, when git does not know the file yet) to the branch checked out now, under the git identity of that machine. The subject contains `daihon approve persona <id>`; nothing is pushed. The output shows the commit id and the path of the approval file. Other files in the index and other uncommitted changes stay as they are: the commit is made through a temporary index, and only the approval file's entry in your index is updated after the branch has moved. Commit hooks are not run.

When the setting is absent (the default), `false` or not a boolean, nothing is committed and every other command works as before. When it does not or cannot commit (setting off, not inside a git repository, the approval file is matched by `.gitignore`, HEAD does not point at a branch, the commit failed because git has no identity, or a Kantoku fix loop is running: `.kantoku/auto-fix-running.json` names a live `pid`, or another process holds `.kantoku/fix/running.lock`; a mark whose `pid` is gone counts as not running), the approval is still recorded, the exit code is 0, and it prints why it did not commit together with a command to commit it yourself (`git add -- <path> && git commit -m "daihon approve persona <id>" -- <path>`). A failed attempt leaves your index and working tree as they were. With the agent mark (`DAIHON_AGENT`) it still refuses and changes neither the approval file nor git.

## Commands that moved

Older versions of Daihon also registered scenarios, watched, ran fix loops and sent notifications. Those moved; the old names still run and print the replacement:

| Old | New |
| :--- | :--- |
| `daihon register "…"`, `daihon togaki …`, TUI `t` / `n` | `sakka add "…"`, `sakka write` |
| `daihon watch`, `--background`, `--interval`, `--stop` | `kantoku watch --root .` (`--interval 15m`, `--stop`), `kantoku daemon start` |
| `daihon hook install` (git post-commit) | `kantoku watch --root . --interval 15m` or the Kantoku daemon |
| `daihon fix` | `kantoku fix` |
| `daihon notify test` | `kantoku notify --root . --test`, `kantoku manual --root . --notify` |
| `daihon hook-event …` (agent hooks) | nothing: it does nothing and exits with 0 |

Typed by a person they exit with 2. The forms used by hooks that older versions installed (`daihon watch --background --if-changed` from git `post-commit`, `daihon hook-event …` from agent settings) exit with 0, so existing projects never fail a commit or an agent session. Old keys in `.daihon.toml` (`[agents]`, `[watcher]`, `[drift]`, `[environment]`, `[loop_policy]`, `[notify]`) are ignored.

## Documentation

- **Japanese README**: [README.ja.md](README.ja.md)
- **Getting started (JA)**: [docs/getting-started.md](docs/getting-started.md)
- **Script format specification (JA)**: [docs/scenario-format.md](docs/scenario-format.md)
- **daihon-core for implementers (JA)**: [crates/daihon-core/README.md](crates/daihon-core/README.md)

## Development & tests

```bash
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

## License

You may use this project under either of the following licenses, at your option:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
