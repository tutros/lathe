# AGENTS.md

This file provides guidance to coding agents (Claude Code reads it through `CLAUDE.md`) when working with code in this repository.

## Status

lathe is the software factory split out of `tutros/sbxm` (its milestone 7, sbxm's decisions 345 and 375-387). `README.md` is the user-facing documentation: keep it in step with behavior changes. Until the move is done, the backlog is sbxm's issue 405, and `docs/workflow.md` and the skills still name some of sbxm's files.
- `sdlc/decisions/`: numbered design decisions, one file each (`NNNN-<slug>.md`). lathe's start at 1001; a lower number is sbxm's, in `sdlc/decisions/` of `tutros/sbxm`. **Read them before designing anything**, and add a new decision instead of silently departing from one: a new file with the next free number (one above the highest file, or the one its issue reserved).

## Workflow

The repo is `tutros/lathe` on GitHub (public, `MIT OR Apache-2.0`, branch `main`). Every change, docs included, goes to a branch and a PR, an independent reviewer runs on it, and the user merges; never push to `main`. The exception is auto-merge: GitHub merges a low-risk PR whose latest review covered its head commit with 0 must-fix, armed with `--match-head-commit` and disarmed before any later push (sbxm's decisions 266 and 280); the loop's trial for medium-risk PRs is in `docs/workflow.md`. A commit pushed after a PR's last review gets a narrow re-review or is named in the PR as unreviewed (sbxm's decisions 251 and 289). Close issues from fix commits with `Fixes #n`.

Each SDLC phase has a project skill in `.claude/skills/`: `sdlc-planning`, `sdlc-implementation` (test first, smallest change, commit after every green step), `sdlc-code-review`, `sdlc-issue-flow` and `sdlc-retro`.

## Working rules

- **No open questions go to a worker.** Answer every "to decide" point of an issue or spec with the user first, and write the answers into its body: a worker in a sandbox can't ask.
- **Every issue gets a size** (`size:S`, `size:M` or `size:L`, with a `**Size:**` line giving the reason), confirmed once its open points are answered.
- **Dependencies:** `Cargo.toml` and `Cargo.lock` change only with the user's OK. The one exception is the pinned sbxm commit (`rev`), when the issue names the exact new commit; the review then lists the `Cargo.lock` changes it caused.
- **Public repo:** config names secrets and never holds their values. Secret-shaped strings in tests are obviously fake.

## Commands

```
cargo run -- --help                           # run lathe
cargo test                                    # every test
cargo test --test main task_finish::          # one test file's tests (`tests/main/`)
just script-test                              # Pester 5 tests for scripts/
just check                                    # fmt, clippy, tests and script tests
$env:SBXM_REAL_BASE_DIR='H:\sbxm-it'; cargo test --test real_sbx -- --ignored   # real sbx; dir not on C:
```

Before a commit: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

## Code layout

One crate, lib and bin, edition 2024. `main.rs` parses the arguments and hands over to the library; one file per subcommand in `src/commands/`, the clap types and their handling in `src/factory/`. `src/task/` is `lathe task` (config, `task.json`, pipeline phases, review, finish, resume, lock, cloud lifetimes), `src/run/` and `src/eval/` are `lathe run` (comparisons, judge, Jev, cosine), `src/status/` is `lathe status`, and `src/settings.rs` is lathe's own config file. `run`, `eval` and `github` never name `crate::task` (`tests/main/task_boundary.rs`). All `gh` calls go through `GitHubBackend` (`src/github/`, `FakeGitHub` in tests).

**sbxm is a library here**, a git dependency pinned to a commit: `src/lib.rs` re-exports the modules lathe uses, so its files name them with `crate::`. All `sbx` calls go through sbxm's `SandboxBackend` trait (`FakeBackend` in tests). Sandboxes, kits, profiles, slots, the git wrapper and the locks are sbxm's: a change there is a PR in `tutros/sbxm` first, then the pin moves.

The prompts in `prompts/` are compiled into the binary. Read a module's `//!` comment before changing it.

Tests: one file per command in `tests/main/`, each a module of the one test binary `tests/main/main.rs`; helpers in `tests/common/`. The few files directly in `tests/` are binaries of their own (`tests/main/test_layout.rs` lists them). `real_sbx.rs`, `real_sbx_cloud.rs` and `real_jev.rs` are ignored tests against the real tools. Never touch the real config.

## Constraints

- **Timeouts are enforced inside the sandbox** (`sbx exec … timeout …`): killing `sbx exec` on the host leaves the agent running.
- **The base folder must not be on `C:`** on the user's Windows machine; `sbx` can't mount it there.
- **Workers have no GitHub login.** They commit locally; lathe takes the commits through a verified bundle and is the only one that pushes. The `lathe-dev` profile allows `github.com` so cargo can fetch sbxm; no other profile does.
- Primary platform is Windows (PowerShell) with Docker Desktop. Keep path handling cross-platform.
- A `PreToolUse` hook (`.claude/hooks/block-double-backslash.py`) blocks Bash commands holding two backslashes in a row: write such files with the Write or Edit tools.
