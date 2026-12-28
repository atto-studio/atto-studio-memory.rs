# Local-first portable knowledge vault

Status: PROPOSED / NOT_EXECUTED. Documentation only; no implementation or new Atto syntax.

## Design

Markdown and typed metadata are authoritative user-owned files; SQLite is a rebuildable scoped index. Stable IDs survive rename; backlinks distinguish unresolved links. Atomic manifest commits, checksums, schema versions and bounded import sizes. Reject symlink escapes, path traversal, cross-workspace queries and untrusted instructions. Sync is opt-in; concurrent edits surface conflicts rather than silently overwrite. Test rename, index rebuild, interrupted write, deletion/backup limits and malicious imports.

## Qualification

Require deterministic positive and negative fixtures, exact-head executable evidence and review before claiming support. Preserve local-first operation, explicit capabilities, bounded resources and model-independent interfaces. Inspiration: https://www.halos.sh/ and https://obsidian.md/; no dependency on either service.

## Keep workspace memory finite

User files remain editable offline. Treat changes as proposed revisions and expose them to agents only after validation and manifest publication. Keep private session journals separate from disposable search indexes. Index rebuild must never erase the sole session receipt.

Set per-workspace and aggregate caps for decoded input, watchers, open files, chunks, embeddings, pending writes, result pages and retained versions. Coalesce file notifications by identity. If the queue fills, set a dirty flag and rescan incrementally with a bounded cursor. Recheck scope before every page and release database transactions before waiting on a model.

Delete removes active retrieval rights immediately. Cancel pending reads and invalidate derived entries, summaries and embeddings. Reclaim storage only after active readers retire. Report separate backup retention deadlines. Exercise repeated imports, workspace switching, interrupted rebuild, stale page access and deletion while a reader is paused. Measure outstanding pins after each close.
