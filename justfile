# Representative lathe commands. Run `just` to list the recipes.

set shell := ["pwsh", "-NoLogo", "-NoProfile", "-Command"]
set windows-shell := ["pwsh.exe", "-NoLogo", "-NoProfile", "-Command"]

# List the recipes.
default:
    @just --list --unsorted

# The characters PowerShell reads as a single quote; each is doubled inside a single-quoted string.
ps_quotes := "['‘’‚‛]"

# ---- Running tasks -----------------------------------------------------------

# Long task runs use a recorded build, not `cargo run` (docs/workflow.md): set SBXM_TASK_BIN to it (an
# .exe or a wrapper script); without it, the `lathe` on PATH runs. PowerShell reads the variable
# itself, so a path with a quote or a space in it is never pasted into the command.

# Run `lathe task loop` over the ready-for-worker issues, from this checkout; extra flags pass through.
task-loop *flags:
    & $(if ($env:SBXM_TASK_BIN) { $env:SBXM_TASK_BIN } else { 'lathe' }) task loop {{flags}}

# Show every task at once, e.g. `just status --watch`.
status *flags:
    & $(if ($env:SBXM_TASK_BIN) { $env:SBXM_TASK_BIN } else { 'lathe' }) status {{flags}}

# Print one task's run.log, e.g. `just logs --issue 574` (also `--pr N`, `--spec FILE`).
logs *flags:
    & $(if ($env:SBXM_TASK_BIN) { $env:SBXM_TASK_BIN } else { 'lathe' }) task logs {{flags}}

# Queue a job for the loop, e.g. `just queue run --issue 594` or `just queue spec --file NAME`.
queue *args:
    & $(if ($env:SBXM_TASK_BIN) { $env:SBXM_TASK_BIN } else { 'lathe' }) task queue {{args}}

# Run the loop at logon (replaces an earlier registration): the loop's own checkout, the script that runs your lathe.
loop-register checkout wrapper:
    ./scripts/loop-trigger.ps1 -Register -Checkout '{{replace_regex(checkout, ps_quotes, "$0$0")}}' -Sbxm '{{replace_regex(wrapper, ps_quotes, "$0$0")}}'

# Start the registered loop now, outside any terminal.
loop-start:
    Start-ScheduledTask -TaskName 'sbxm task loop'

# Stop the loop: after its current task, or within 5 minutes while it waits.
loop-stop:
    & $(if ($env:SBXM_TASK_BIN) { $env:SBXM_TASK_BIN } else { 'lathe' }) task loop --stop

# ---- Developing lathe --------------------------------------------------------

# Build the debug binary.
build:
    cargo build

# Run the tests (no Docker needed).
test:
    cargo test

# Pester tests for the scripts in scripts/ (needs Pester 5: `Install-Module Pester -MinimumVersion 5 -Scope CurrentUser`).
script-test:
    Import-Module Pester -MinimumVersion 5.0.0; Invoke-Pester scripts/tests -Output Minimal -CI

# Everything that must pass before a commit.
check:
    cargo fmt --all --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
    just script-test

# Run the tests against the real sbx (needs `sbx login` and a base dir not on C:).
real-test base_dir='H:\sbxm-it':
    $env:SBXM_REAL_BASE_DIR = '{{base_dir}}'; cargo test --no-fail-fast --test real_sbx -- --ignored

# Run the tests against the real Docker Cloud Sandboxes. Costs money; needs `sbx` logged in to the cloud (see tests/real_sbx_cloud.rs).
real-test-cloud base_dir='H:\sbxm-it':
    $env:SBXM_REAL_CLOUD = '1'; $env:SBXM_REAL_BASE_DIR = '{{base_dir}}'; cargo test --no-fail-fast --test real_sbx_cloud -- --ignored

# Copy profiles/* into the profiles_dir sbxm reads (needs `sbxm` on PATH). Adds and overwrites files, removes none.
deploy-profiles:
    $ErrorActionPreference = 'Stop'; $dir = sbxm config profiles-dir; if ($LASTEXITCODE -ne 0 -or -not $dir) { throw 'sbxm config profiles-dir failed; nothing was copied' }; New-Item -ItemType Directory -Force $dir | Out-Null; Copy-Item -Path profiles/* -Destination $dir -Recurse -Force; Write-Host "Copied profiles to $dir"

# Install `lathe` on your PATH from this checkout.
install:
    cargo install --path . --locked
