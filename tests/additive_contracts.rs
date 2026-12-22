//! Additive contract tests: boundaries and negative cases not covered by
//! `tests/memory.rs`. Public API only.

use atto_studio_memory::{
    MemoryError, MemoryStore, MessageInput, Provenance, ProvenanceKind, Role, SessionId,
    WorkspaceId, MAX_CONTENT_BYTES, MAX_LIMIT, MAX_PROVENANCE_BYTES, MAX_QUERY_BYTES,
    MAX_RETENTION_DELETE, MAX_TITLE_BYTES,
};

fn ws(value: &str) -> WorkspaceId {
    WorkspaceId::new(value).expect("workspace")
}

fn sid(value: &str) -> SessionId {
    SessionId::new(value).expect("session")
}

fn input(role: Role, content: &str) -> MessageInput {
    MessageInput {
        role,
        content: content.into(),
        provenance: Provenance {
            kind: ProvenanceKind::User,
            detail: "atto-test".into(),
        },
    }
}

fn code(err: MemoryError) -> &'static str {
    err.code()
}

#[test]
fn identifier_length_boundaries_are_exact() {
    // WorkspaceId: 128 accepted, 129 rejected (existing tests only cover 129).
    assert!(WorkspaceId::new("a".repeat(128)).is_ok());
    assert_eq!(
        code(WorkspaceId::new("a".repeat(129)).expect_err("129")),
        "invalid_input"
    );
    // SessionId: 64 accepted, 65 rejected (existing tests never probe 64/65).
    assert!(SessionId::new("s".repeat(64)).is_ok());
    assert_eq!(
        code(SessionId::new("s".repeat(65)).expect_err("65")),
        "invalid_input"
    );
    // Single-character and punctuation-only ids are valid.
    assert!(WorkspaceId::new("x").is_ok());
    assert!(SessionId::new("a.b_c:d-e").is_ok());
    // Non-ASCII and control characters are rejected.
    assert!(WorkspaceId::new("café").is_err());
    assert!(SessionId::new("a\tb").is_err());
    // TryFrom<String> validates the same way deserialization does.
    let round = WorkspaceId::try_from("ws-1".to_string()).expect("try_from ok");
    assert_eq!(round.as_str(), "ws-1");
    assert!(WorkspaceId::try_from("bad id".to_string()).is_err());
    assert!(SessionId::try_from(String::new()).is_err());
    // From<Id> for String round-trips the validated value.
    let as_string: String = round.into();
    assert_eq!(as_string, "ws-1");
}

#[test]
fn title_and_provenance_boundaries_are_exact() {
    let store = MemoryStore::open_in_memory().expect("store");
    let w = ws("ws-a");
    // Exactly MAX_TITLE_BYTES is accepted; one byte over is not.
    store
        .create_session(&w, &sid("t256"), &"t".repeat(MAX_TITLE_BYTES), 0)
        .expect("256-byte title");
    assert_eq!(
        code(
            store
                .create_session(&w, &sid("t257"), &"t".repeat(MAX_TITLE_BYTES + 1), 0)
                .expect_err("257")
        ),
        "invalid_input"
    );
    // Whitespace-only and control-character titles are rejected.
    assert!(store.create_session(&w, &sid("ws"), "   ", 0).is_err());
    assert!(store.create_session(&w, &sid("ctl"), "a\u{1}b", 0).is_err());
    // Provenance detail: exactly MAX_PROVENANCE_BYTES accepted, +1 rejected.
    store
        .append_message(
            &w,
            &sid("t256"),
            &MessageInput {
                role: Role::User,
                content: "ok".into(),
                provenance: Provenance {
                    kind: ProvenanceKind::Tool,
                    detail: "d".repeat(MAX_PROVENANCE_BYTES),
                },
            },
            1,
        )
        .expect("512-byte provenance");
    assert_eq!(
        code(
            store
                .append_message(
                    &w,
                    &sid("t256"),
                    &MessageInput {
                        role: Role::User,
                        content: "ok".into(),
                        provenance: Provenance {
                            kind: ProvenanceKind::Tool,
                            detail: "d".repeat(MAX_PROVENANCE_BYTES + 1),
                        },
                    },
                    2,
                )
                .expect_err("513")
        ),
        "invalid_input"
    );
    // Empty provenance detail is allowed (only length/control are bounded).
    assert!(Provenance {
        kind: ProvenanceKind::Import,
        detail: String::new(),
    }
    .validate()
    .is_ok());
}

#[test]
fn content_and_query_boundaries_and_search_ordering() {
    let store = MemoryStore::open_in_memory().expect("store");
    let w = ws("ws-a");
    let s = sid("s");
    store.create_session(&w, &s, "T", 0).expect("session");
    // Exactly MAX_CONTENT_BYTES is accepted.
    let record = store
        .append_message(
            &w,
            &s,
            &input(Role::User, &"x".repeat(MAX_CONTENT_BYTES)),
            10,
        )
        .expect("max content");
    assert_eq!(record.content.len(), MAX_CONTENT_BYTES);
    assert!(!record.content.is_empty());
    assert_eq!(record.created_at_ms, 10);
    assert!(record.id > 0);
    // Query exactly MAX_QUERY_BYTES is accepted; +1 is rejected.
    assert!(store.search(&w, &"q".repeat(MAX_QUERY_BYTES), 10).is_ok());
    assert_eq!(
        code(
            store
                .search(&w, &"q".repeat(MAX_QUERY_BYTES + 1), 10)
                .expect_err("query too long")
        ),
        "invalid_input"
    );
    // Whitespace-only query is rejected (existing tests cover empty only).
    assert!(store.search(&w, "   ", 10).is_err());
    // Search returns newest first (created_at DESC, id DESC).
    store
        .append_message(&w, &s, &input(Role::Assistant, "needle old"), 20)
        .expect("old");
    store
        .append_message(&w, &s, &input(Role::System, "needle new"), 30)
        .expect("new");
    let hits = store.search(&w, "needle", 10).expect("search");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].content.as_str(), "needle new");
    assert_eq!(hits[1].content.as_str(), "needle old");
    // A literal backslash in the query matches a literal backslash, not an escape.
    store
        .append_message(&w, &s, &input(Role::Tool, r"a\b"), 40)
        .expect("backslash");
    let hits = store.search(&w, r"\b", 10).expect("backslash search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].content.as_str(), r"a\b");
}

#[test]
fn limit_boundaries_and_empty_session() {
    let store = MemoryStore::open_in_memory().expect("store");
    let w = ws("ws-a");
    let s = sid("empty");
    store.create_session(&w, &s, "Empty", 0).expect("session");
    // An existing session with no messages yields an empty vec, not NotFound.
    assert!(store
        .session_messages(&w, &s, 1)
        .expect("limit 1")
        .is_empty());
    assert!(store
        .session_messages(&w, &s, MAX_LIMIT)
        .expect("limit MAX")
        .is_empty());
    assert_eq!(
        code(
            store
                .session_messages(&w, &s, MAX_LIMIT + 1)
                .expect_err("limit 101")
        ),
        "invalid_input"
    );
    assert_eq!(
        code(
            store
                .search(&w, "x", MAX_LIMIT + 1)
                .expect_err("search limit")
        ),
        "invalid_input"
    );
    assert!(store.search(&w, "x", MAX_LIMIT).is_ok());
    // All four roles round-trip through storage.
    for (i, role) in [Role::User, Role::Assistant, Role::System, Role::Tool]
        .into_iter()
        .enumerate()
    {
        store
            .append_message(&w, &s, &input(role, &format!("role-{i}")), i as i64)
            .expect("append role");
    }
    let messages = store.session_messages(&w, &s, 10).expect("messages");
    assert_eq!(
        messages.iter().map(|m| m.role).collect::<Vec<_>>(),
        vec![Role::User, Role::Assistant, Role::System, Role::Tool]
    );
}

#[test]
fn retention_cutoff_is_strict_and_bound_is_exact() {
    let mut store = MemoryStore::open_in_memory().expect("store");
    let w = ws("ws-a");
    let s = sid("s");
    store.create_session(&w, &s, "T", 0).expect("session");
    store
        .append_message(&w, &s, &input(Role::User, "at-cutoff"), 100)
        .expect("at cutoff");
    store
        .append_message(&w, &s, &input(Role::User, "before"), 99)
        .expect("before");
    // created_at == cutoff is kept (strictly older than cutoff is deleted).
    assert_eq!(store.apply_retention(&w, 100, 10).expect("retain"), 1);
    assert_eq!(store.message_count(&w).expect("count"), 1);
    assert_eq!(
        store.session_messages(&w, &s, 10).expect("messages")[0]
            .content
            .as_str(),
        "at-cutoff"
    );
    // Cutoff 0 is valid and deletes nothing; MAX_RETENTION_DELETE is valid.
    assert_eq!(
        store
            .apply_retention(&w, 0, MAX_RETENTION_DELETE)
            .expect("zero"),
        0
    );
    assert_eq!(
        code(
            store
                .apply_retention(&w, 100, MAX_RETENTION_DELETE + 1)
                .expect_err("bound +1")
        ),
        "invalid_input"
    );
    // Deleting a nonexistent session returns 0, not an error.
    assert_eq!(store.delete_session(&w, &sid("nope")).expect("delete"), 0);
    // delete_workspace on an empty workspace returns 0 messages.
    assert_eq!(
        store.delete_workspace(&ws("ws-empty")).expect("empty ws"),
        0
    );
    // compact() on an empty store succeeds.
    let mut empty = MemoryStore::open_in_memory().expect("empty store");
    empty.compact().expect("compact empty");
}

#[test]
fn migrate_to_zero_and_noop() {
    let mut store = MemoryStore::open_in_memory().expect("store");
    // Migrating to the current version is a no-op.
    store
        .migrate_to(atto_studio_memory::LATEST_SCHEMA_VERSION)
        .expect("noop");
    // Roll back to 0 drops every table; re-migrating restores the schema.
    store.migrate_to(0).expect("rollback to 0");
    assert_eq!(store.schema_version().expect("version"), 0);
    store
        .migrate_to(atto_studio_memory::LATEST_SCHEMA_VERSION)
        .expect("re-migrate");
    assert_eq!(
        store.schema_version().expect("version"),
        atto_studio_memory::LATEST_SCHEMA_VERSION
    );
    // Error Display for every variant is stable and carries no stored content.
    for err in [
        MemoryError::NotFound,
        MemoryError::AlreadyExists,
        MemoryError::Migration,
        MemoryError::Storage,
        MemoryError::UnsupportedSchema { found: 99 },
        MemoryError::InvalidInput { field: "title" },
    ] {
        assert!(!err.to_string().contains("secret"));
        assert!(!err.code().is_empty());
    }
    assert_eq!(
        MemoryError::UnsupportedSchema { found: 99 }.to_string(),
        "database schema version 99 is newer than supported"
    );
}
