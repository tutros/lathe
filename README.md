# lathe

`lathe` is a software factory: it hands GitHub issues, spec files and reviews to coding agents, one sandbox per task,
checks and reviews what they made, and opens the pull request. It also compares agents, models and profiles on the same
task (`lathe run`).

It is built on [sbxm](https://github.com/tutros/sbxm), which makes and manages the Docker Sandboxes (`sbx`) the agents
work in. lathe uses sbxm as a library and reads its config (`~/.config/sbxm/config.toml`: base folder, profiles, CPUs,
memory); its own settings are in `~/.config/lathe/config.toml`.

**State:** split out of `tutros/sbxm` on 2026-12-27, and still moving in. The reference for every command is
[`docs/reference.md`](docs/reference.md). Until the move is done,
[issue 31](https://github.com/tutros/lathe/issues/31) of this repo is the backlog.

## Commands

| Command | What it does |
|---|---|
| `lathe config init` | write a starter `config.toml` for lathe |
| `lathe doctor` | check `sbx`, both configs, the profiles, the cloud account and the task setup |
| `lathe task run --issue N` | worker, gates, review and fix rounds for one issue; stops when it is ready |
| `lathe task finish --issue N` | push the branch and open the PR, with the review |
| `lathe task loop` | take the issues labelled `ready-for-worker` one after another |
| `lathe status` | every task, sandbox, run and queued job |
| `lathe run` | run contestants on one task and score them |
| `lathe template` | build, list and remove prebuilt sandbox templates |

`lathe <command> --help` lists the flags. How the commands fit together: [`docs/workflow.md`](docs/workflow.md). The reference:
[`docs/reference.md`](docs/reference.md).

`lathe task` reads `lathe.toml` at the target repo's root (`lathe task init` writes one). A repo coming from
`sbxm task` renames its `sbxm-task.toml`: lathe never reads the old file, and refuses a repo that holds only it
(decision 1002). The commit statuses are `lathe/review` and `lathe/real-check`, so change the branch rules that require
`sbxm/review` or `sbxm/real-check`; a review posted under the old header or status does not count.

## Trust boundary

The sandbox has no GitHub login, and the host never runs git inside an agent's folder. `lathe` collects a worker's
commits through a verified `git bundle` into its own repo, onto a separate ref; before gates, review or finish see
them, `lathe` rewrites every one of those commits onto the delivered branch with any closing reference or mention
neutralised, rebuilding them unsigned; a commit over 1 MiB (header plus message) is refused instead. Only `lathe`
pushes.

## Requirements

- What sbxm needs: Docker Desktop, `sbx` 0.55.2 or newer logged in, and the agents' secrets stored in `sbx`.
- `git`, and `gh` logged in to GitHub.
- [Rust](https://rustup.rs/) to build it.

## Install

```
cargo install --path . --locked
```

Then write both configs (`sbxm config init`, `lathe config init`), copy this repo's profiles into the folder sbxm
reads with `just deploy-profiles` (needs `sbxm` on your PATH), and run `lathe doctor`.

## Numbers in the code

lathe's decisions start at 1001 (`sdlc/decisions/`). A lower decision number is one of
[sbxm's](https://github.com/tutros/sbxm/tree/main/sdlc/decisions). In the same way, an issue or PR number in code, tests
or docs that came from sbxm is sbxm's; commit messages from before the split name them as `tutros/sbxm#N`.

## Development

`just check` runs the formatter, the lints, the Rust tests and the script (Pester) tests, with no Docker needed.
`AGENTS.md` has the code layout and the rules for coding agents.

sbxm is a git dependency pinned to a commit in `Cargo.toml`. Its library has no stability promise, so a change that
spans both repos goes into sbxm first, and then the pin moves here.

## License

Licensed under either of Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)) or MIT license
([LICENSE-MIT](LICENSE-MIT)), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
