# Additive notes — atto-studio-memory

Branch: `additive-tests-docs-2026-12-20` (from `main`).

## What was added

- `tests/additive_contracts.rs` — 6 integration tests using only the public
  API, covering cases not exercised by `tests/memory.rs`:
  - Exact identifier length boundaries (workspace 128/129, session 64/65),
    non-ASCII/control rejection, and `TryFrom<String>` validation.
  - Exact title (256/257) and provenance-detail (512/513) boundaries,
    whitespace-only and control-character titles, empty provenance detail.
  - Exact content (256 KiB) and query (256-byte) boundaries, newest-first
    search ordering, and literal-backslash search escaping.
  - Limit boundaries (1 and `MAX_LIMIT` accepted, `MAX_LIMIT + 1` rejected),
    empty-session reads returning an empty vec, and all four roles
    round-tripping through storage.
  - Retention strictness (`created_at == cutoff` is kept), cutoff 0,
    `MAX_RETENTION_DELETE` accepted, `+1` rejected, deleting a missing
    session returns 0, empty-workspace deletion, and compacting an empty store.
  - `migrate_to(0)` rollback and re-migration, migrating to the current
    version as a no-op, and stable `Display`/`code()` for every `MemoryError`
    variant.
- This document.

No existing file was modified and no dependency was added. The crate has no
`serde_json` dependency, so the new tests avoid JSON deserialization and use
`TryFrom<String>` / direct construction instead.

## Remaining gaps

- Windows builds/tests: **NOT_EXECUTED** — no Windows runner is configured;
  only Linux CI has passed. Do not claim Windows support.
- Licensing: **pending** — no `LICENSE` file exists; public visibility is not
  a license grant.
- Publishing: `publish = false` in `Cargo.toml`; nothing is published.
- Deletion is not absolute: backups, snapshots, and copies made before
  deletion are not erased by this crate (documented in `src/lib.rs`).
- No `.atto` fixture was added: this repo has no `.atto` files and no Atto
  syntax to exercise, so `fixtures/additive/` was skipped. The crate is a
  Rust/SQLite library, not an Atto-language consumer.

## Future work

1. Add a Windows CI runner (x86-64 and ARM64) and record VERIFIED /
   NOT_EXECUTED evidence per platform before claiming Windows support.
2. Decide and add a license (`LICENSE` file plus `license` metadata) and a
   private vulnerability-disclosure channel.
3. Add a file-backed persistence test that reopens a database after
   `delete_workspace` and asserts the other workspace's rows survive, and
   consider a `MAX_LIMIT`-sized `session_messages` pagination test.
