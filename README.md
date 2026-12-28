# atto-studio-memory.rs

Persistent agent memory for [Atto Studio](https://github.com/atto-studio).

> Status: local hardened scaffold of workspace-scoped persistent memory, verified against bundled SQLite in tests. Nothing is published; Linux CI passed on GitHub Actions; Windows and other non-host platforms are NOT_EXECUTED.

## Implementation status

- Bundled SQLite storage in WAL mode with foreign keys and versioned transactional migrations that can roll back.
- Workspace scoping enforced at the SQL boundary so cross-workspace reads/writes fail closed.
- Provenance metadata; retrieved content is returned as `UntrustedText` and never interpreted as instructions.
- Retention and deletion honoring `PRAGMA secure_delete`, with checkpoint/VACUUM compaction.

## Build and test

Use a current stable Rust toolchain (verified with rustc/cargo 1.98.0):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

## Verification record

- Date: 2026-12-20
- Platform: macOS 26.6.2 arm64 (Apple Silicon)
- Toolchain: rustc 1.98.0 (88d9e12ae 2026-08-18), cargo 1.98.0 (797e8a9bc 2026-08-05)
- Implementation revision: `a1f4b421ae4b9ccec29db5a43c9bfa97f0b7a3ea` (this README status update is the following documentation-only commit)
- Source audit: no `LICENSE` file added (licensing pending); `#![forbid(unsafe_code)]`; crate lints deny `clippy::all` and `missing_docs`; shell-interpolation greps clean; `src` has no `unwrap`/`expect` (test code uses `expect` only in tests).
- Evidence labels: `VERIFIED` = command executed locally with the stated outcome; `FAILED` = executed and failed (none at final verification); `NOT_EXECUTED` = not run or not available.

| Check | Outcome |
| --- | --- |
| Formatting: `cargo fmt --all -- --check` | VERIFIED (pass) |
| Lints: `cargo clippy --all-targets --all-features -- -D warnings` | VERIFIED (pass) |
| Tests: `cargo test --all-targets --all-features` | VERIFIED (11 passed, 0 failed) |
| GitHub Actions CI on `ubuntu-latest` | VERIFIED (run 50699897811 passed for revision `fb8fa3b056e6247a38a6fd61ad55e32d00cbabba`) |
| Windows builds/tests | NOT_EXECUTED (no Windows runner configured) |

## Known limitations and non-claims

- Backups, snapshots and copies made before deletion are not erased by this crate.
- No embedding generation, semantic search or authorization policy is implemented; authorization stays with the caller.
- Linux CI passed on GitHub Actions; Windows execution is NOT_EXECUTED.


## Scope and ownership

Owns storage and retrieval; authorization remains external.

## Planned capabilities

- SQLite sessions, migrations, provenance, retention and deletion.
- Scoped retrieval and crash recovery.

## Security and correctness requirements

Enforce workspace scope at query boundary; never treat retrieved text as instructions; document backup deletion limits. Fail closed on invalid input or missing authorization. Record actionable errors without secrets.

## Initial acceptance criteria

Restart recovery, migration rollback, cross-workspace denial and deletion tests. Record exact source revisions, commands, platform and actual outcomes; distinguish VERIFIED, FAILED and NOT_EXECUTED.

## Dependencies and integration

- [Desktop IDE](https://github.com/atto-studio/atto-studio.rs)
- [Harness](https://github.com/atto-studio/atto-harness.rs)
- [Agent runtime](https://github.com/atto-studio/atto-agent.rs)
- [Internal protocol](https://github.com/atto-studio/atto-studio-protocol.rs)
- [Atto language and tooling](https://github.com/atto-lang): canonical syntax and upstream compiler services.

Links identify integration boundaries, not released dependencies. Pin compatible revisions once interfaces exist.

## Roadmap

1. Define architecture, interfaces and threat model.
2. Create minimal buildable scaffolding and deterministic fixtures.
3. Implement acceptance criteria and negative tests.
4. Qualify applicable macOS, Linux and Windows targets, including ARM64 and x86-64, before claiming support.

## Contributing and licensing

Use focused pull requests with reproducible evidence. Do not commit secrets or private source. Report suspected vulnerabilities privately to maintainers rather than publishing exploit details. License selection and a dedicated disclosure channel remain pending; public visibility is not a license grant.
