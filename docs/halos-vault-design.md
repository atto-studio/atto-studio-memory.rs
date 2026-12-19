# Local-first portable knowledge vault

Status: PROPOSED / NOT_EXECUTED. Documentation only; no implementation or new Atto syntax.

## Design

Markdown and typed metadata are authoritative user-owned files; SQLite is a rebuildable scoped index. Stable IDs survive rename; backlinks distinguish unresolved links. Atomic manifest commits, checksums, schema versions and bounded import sizes. Reject symlink escapes, path traversal, cross-workspace queries and untrusted instructions. Sync is opt-in; concurrent edits surface conflicts rather than silently overwrite. Test rename, index rebuild, interrupted write, deletion/backup limits and malicious imports.

## Qualification

Require deterministic positive and negative fixtures, exact-head executable evidence and review before claiming support. Preserve local-first operation, explicit capabilities, bounded resources and model-independent interfaces. Inspiration: https://www.halos.sh/ and https://obsidian.md/; no dependency on either service.
