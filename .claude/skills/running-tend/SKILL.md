---
name: running-tend
description:
  PRQL-specific guidance for tend CI workflows. Adds a standing exception for
  filing issues in other repos, PR title conventions, CI structure, weekly
  maintenance tasks, and issue-closing policy on top of the bundled
  tend-ci-runner skills. Use when operating in CI.
---

# Running Tend in PRQL

Tend-specific guidance for this repo. Project build commands, test strategy,
error conventions, etc. are in `AGENTS.md` — don't duplicate them here.

## Filing issues in other repos

Standing exception granted: file directly in agent-equipped targets (per
**Filing issues** in the bundled `/tend-ci-runner:act-in-other-repos` skill)
without asking permission here first. The default rule (open an issue here
asking permission first) still applies when the target shows no agent signals.

## PR conventions

- PR titles use conventional commits: `feat:`, `fix:`, `docs:`, `chore:`,
  `refactor:`, `test:`, `ci:`, `internal:`, `devops:`, `web:`, `refine:`
- No scope required (e.g., `fix: resolve date parsing` not `fix(parser): ...`)
- Dependabot PRs use `chore:` prefix

## CI structure

- Main CI workflow: `tests` (watched by tend-ci-failures, which files a report
  issue on a failed run on `main`; opening it starts tend-triage to work it)
- Dependency management: Dependabot opens dependency PRs; tend-weekly reviews
  them and runs the tasks under Weekly maintenance below.
- **tend's own action is excluded from Dependabot** (`max-sixty/tend` is in the
  github-actions `ignore` list in `.github/dependabot.yaml`). Tend updates flow
  through the nightly `tend/update-workflows` regen (`uvx tend init`), which
  follows structural changes a version-only bump can't — e.g. the 0.1.7 move
  that split the action into `claude/`/`codex/` subdirectories broke the naive
  Dependabot bump #6031. Don't re-add `max-sixty/tend` to Dependabot.
- Automerge: not configured — `pull-request-target.yaml` only validates PR
  titles and handles `pr-backport-web` backports. The automerge job was removed
  in #5753, so bot PRs must be merged manually by a maintainer (or via repo
  branch-protection auto-merge if a maintainer enables it on the PR).

## Verifying a `rust-toolchain.toml` bump

The `update-rust-toolchain` action opens `build: Update rust toolchain version`
with nobody owning it, so tend usually pushes the mechanical lint fixes a new
clippy demands (the repo compiles with `-D warnings`). **Verify with the
matrix's full feature set, not `--features=default`.** The `tests` matrix runs
clippy as
`--all-targets --no-default-features --features=default,test-dbs-external,lsp`,
and code behind `test-dbs-external` — `prqlc/prqlc/tests/integration/dbs/` — is
invisible to a `default`-only run.

On #6219 (1.96.1 → 1.97.1) a session fixed the 7 `useless_borrows_in_formatting`
sites `--features=default` exposed and posted "clean across the workspace", but
an 8th in `dbs/runner.rs` was still red — so the posted claim was wrong, not
just the branch.

A whole-workspace `--all-targets` clippy on a cold cache exceeds the session
budget. Scope it to the failing compilation unit instead (~9 minutes):

```sh
cargo clippy -p prqlc --test integration --target=x86_64-unknown-linux-gnu \
  --no-default-features --features=default,test-dbs-external,lsp -- -D warnings
```

Then scope the resulting claim to match the command: a clean run there clears
that one compilation unit, not the workspace — other crates and targets stay
unchecked. Name the unit that was verified rather than repeating #6219's "clean
across the workspace".

The bump also invalidates the `sha256` that `flake.nix` passes to fenix's
`fromToolchainFile`: it is the flat hash of that channel's manifest, so each
version needs its own. Push the new hash to the bump PR alongside any lint
fixes; nothing in CI builds the flake, so a stale hash fails only in
`nix develop`:

```sh
V=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
F=$(mktemp) &&
  curl -sfL "https://static.rust-lang.org/dist/channel-rust-$V.toml" -o "$F" &&
  echo "sha256-$(openssl dgst -sha256 -binary "$F" | base64)"
rm -f "$F"
```

## Verifying a change to the .NET binding

`prqlc/bindings/dotnet/` builds and tests from a session, but one sandbox
constraint blocks it and doesn't name its own cause.

**MSBuild's worker nodes can't start, and say nothing.** Creating an `AF_UNIX`
socket is refused sandbox-wide — `socketpair` still works, so ordinary
parent/child pipes are unaffected and only cross-process Unix-socket IPC is
lost. A multi-node build dies in the node handshake and reports `Build FAILED.`
with `0 Error(s)` and no diagnostic at all. **Pass `-m:1` to every `dotnet`
command that drives MSBuild** — `build`, `test`, `restore`; `dotnet new` rejects
it as an unknown option and doesn't need it. Without it a real failure is
indistinguishable from this one, and a single-project build succeeds either way,
which is why a quick probe misses it.

With that, the whole `test-dotnet` job runs from the repo root:

```sh
cargo build -p prqlc-c
dotnet build prqlc/bindings/dotnet -m:1
cp target/debug/libprqlc_c.* prqlc/bindings/dotnet/PrqlCompiler/bin/Debug/net*/
cp target/debug/libprqlc_c.* prqlc/bindings/dotnet/PrqlCompiler.Tests/bin/Debug/net*/
dotnet test prqlc/bindings/dotnet -m:1
```

Restore prints `NU1903` for `Newtonsoft.Json` 9.0.1, pulled in transitively by
`Microsoft.NET.Test.Sdk`. It predates any change under review — don't chase it.

## Verifying a change to a syntax grammar

A grammar under `grammars/` whose tool isn't on `PATH` still has a way to be
checked; find it before reporting the change as unverified.

- **lezer and Raku** run in CI: the `test-grammars` job in
  `.github/workflows/tests.yaml` builds and tests `grammars/prql-lezer/` and
  runs `prove6 --lib t/` in `grammars/raku/` on any PR touching `grammars/`. Add
  the cases to the grammar's tests and let that job be the check.
- **Kate (`grammars/KSyntaxHighlighting/prql.xml`)** has no CI job, but
  `kate-syntax-highlighter` installs without root. `apt-get download` the
  `libkf5syntaxhighlighting-tools`, `libkf5syntaxhighlighting5` and
  `libkf5syntaxhighlighting-data` packages plus whatever Qt5 libraries `ldd`
  reports missing, unpack each with `dpkg -x <deb> root`, then run it with
  `LD_LIBRARY_PATH=root/usr/lib/x86_64-linux-gnu`, `QT_QPA_PLATFORM=offscreen`,
  and `XDG_DATA_HOME` pointing at a directory whose
  `org.kde.syntax-highlighting/syntax/` holds the `prql.xml` under test. Run it
  on the cases before and after the change.

## Verifying a change to compiler semantics

A change to how `prqlc` resolves or lowers a query can return wrong rows while
its SQL stays valid, and the suite rarely holds the query that breaks. The
evidence for "no regression" is the SQL `main` produces for the same query — not
that the new SQL is valid, runs, or passes the suite. This holds when writing
the change, when reviewing it before the push, and in `tend-review`.

- Build `main`'s compiler in a worktree with its own `CARGO_TARGET_DIR`, compile
  each probe with both binaries, and diff the SQL. A difference stays a
  candidate until its mechanism shows every row comes out the same.
- Probe every position the changed code reaches, not only the one the change
  targets: a whole column in `select`, `derive`, `sort` or a group key; nested
  in arithmetic, `filter`, a `take` range or a join condition; inside
  `aggregate`; and after a transform that changes what an earlier column holds
  (`group`, `append`, `loop`, `join side:right`).

## Weekly maintenance

These tasks run as Step 3 of the bundled weekly skill (only when
`workflows.weekly` is enabled in `.config/tend.yaml`).

- **Bump pinned `go-task/setup-task` version.** The action is invoked with a
  concrete `version:` input to avoid the intermittent
  `unable to get latest version` failure from `version: 3.x` (see #5836).
  Dependabot does not update `with:` inputs, so this needs a manual weekly bump.
  Find the latest release at <https://github.com/go-task/task/releases/latest>;
  if the current pin is older, update `version: X.Y.Z` in:
  - `.github/actions/tend-setup/action.yaml`
  - `.github/workflows/build-web.yaml`
  - `.github/workflows/test-php.yaml`
  - `.github/workflows/test-prqlc-c.yaml`

  Open a single `chore:` PR with the bump. Skip if already at the latest.

## Issue management

- Close bot-opened issues once the underlying cause is resolved — don't leave
  them open for a maintainer. If you (prql-bot) filed an issue (e.g., a nightly
  "tests failed" issue, a code-quality issue, an infra/upstream bug report) and
  the fix has merged or the upstream problem has been addressed, close the issue
  with a short comment citing the resolution (e.g., "Resolved by #NNNN —
  closing"). Applies to any issue where `author.login == prql-bot`.
