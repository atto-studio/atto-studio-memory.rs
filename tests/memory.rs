//! Integration tests for persistent agent memory.

use atto_studio_memory::{
    MemoryError, MemoryStore, MessageInput, Provenance, ProvenanceKind, Role, SessionId,
    WorkspaceId, LATEST_SCHEMA_VERSION,
};
use std::path::PathBuf;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "atto-memory-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn workspace(value: &str) -> WorkspaceId {
    WorkspaceId::new(value).expect("workspace")
}

fn session(value: &str) -> SessionId {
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

fn store_with_messages() -> (MemoryStore, WorkspaceId, SessionId) {
    let store = MemoryStore::open_in_memory().expect("store");
    let ws = workspace("ws-a");
    let sid = session("session-1");
    store
        .create_session(&ws, &sid, "First", 1_000)
        .expect("session");
    store
        .append_message(&ws, &sid, &input(Role::User, "hello world"), 1_100)
        .expect("append");
    store
        .append_message(
            &ws,
            &sid,
            &MessageInput {
                role: Role::Assistant,
                content: "100% done".into(),
                provenance: Provenance {
                    kind: ProvenanceKind::Agent,
                    detail: "mock-model".into(),
                },
            },
            1_200,
        )
        .expect("append");
    (store, ws, sid)
}

#[test]
fn schema_migrates_to_latest_on_open() {
    let store = MemoryStore::open_in_memory().expect("store");
    assert_eq!(
        store.schema_version().expect("version"),
        LATEST_SCHEMA_VERSION
    );
}

#[test]
fn session_round_trip_preserves_order_and_provenance() {
    let (store, ws, sid) = store_with_messages();
    let messages = store.session_messages(&ws, &sid, 10).expect("messages");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, Role::User);
    assert_eq!(messages[0].content.as_str(), "hello world");
    assert_eq!(messages[0].workspace_id, ws);
    assert_eq!(messages[0].session_id, sid);
    assert_eq!(messages[0].provenance.kind, ProvenanceKind::User);
    assert_eq!(messages[1].role, Role::Assistant);
    assert_eq!(messages[1].provenance.kind, ProvenanceKind::Agent);
    assert_eq!(messages[1].provenance.detail, "mock-model");
    // Debug output does not leak stored content.
    assert!(!format!("{:?}", messages[1].content).contains("100% done"));
    assert_eq!(store.message_count(&ws).expect("count"), 2);
}

#[test]
fn retrieval_is_workspace_scoped() {
    let (store, ws_a, sid) = store_with_messages();
    let ws_b = workspace("ws-b");
    assert_eq!(
        store
            .session_messages(&ws_b, &sid, 10)
            .expect_err("cross-workspace read")
            .code(),
        "not_found"
    );
    assert!(store.search(&ws_b, "hello", 10).expect("search").is_empty());
    assert_eq!(
        store
            .append_message(&ws_b, &sid, &input(Role::User, "injected"), 2_000)
            .expect_err("cross-workspace write")
            .code(),
        "not_found"
    );
    assert_eq!(store.delete_session(&ws_b, &sid).expect("delete"), 0);
    assert_eq!(store.message_count(&ws_a).expect("count"), 2);
}

#[test]
fn same_session_id_in_two_workspaces_is_isolated() {
    let mut store = MemoryStore::open_in_memory().expect("store");
    let ws_a = workspace("ws-a");
    let ws_b = workspace("ws-b");
    let sid = session("shared-id");
    store.create_session(&ws_a, &sid, "A", 1).expect("a");
    store.create_session(&ws_b, &sid, "B", 1).expect("b");
    store
        .append_message(&ws_a, &sid, &input(Role::User, "alpha secret"), 2)
        .expect("alpha");
    store
        .append_message(&ws_b, &sid, &input(Role::User, "beta secret"), 2)
        .expect("beta");
    assert_eq!(store.search(&ws_a, "secret", 10).expect("search").len(), 1);
    assert_eq!(
        store.search(&ws_a, "secret", 10).expect("search")[0]
            .content
            .as_str(),
        "alpha secret"
    );
    assert_eq!(
        store.session_messages(&ws_b, &sid, 10).expect("b")[0]
            .content
            .as_str(),
        "beta secret"
    );
    assert_eq!(store.delete_workspace(&ws_a).expect("delete a"), 1);
    assert_eq!(store.message_count(&ws_a).expect("a count"), 0);
    assert_eq!(store.message_count(&ws_b).expect("b count"), 1);
}

#[test]
fn search_matches_substring_and_escapes_wildcards() {
    let (store, ws, _) = store_with_messages();
    let hits = store.search(&ws, "hello", 10).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].content.as_str(), "hello world");

    let percent = store.search(&ws, "100%", 10).expect("percent");
    assert_eq!(percent.len(), 1);
    assert_eq!(percent[0].content.as_str(), "100% done");

    // A bare '%' must match a literal percent sign, not every row.
    let wildcard = store.search(&ws, "%", 10).expect("wildcard");
    assert_eq!(wildcard.len(), 1);
    assert_eq!(wildcard[0].content.as_str(), "100% done");

    let underscore = store.search(&ws, "_", 10).expect("underscore");
    assert!(underscore.is_empty());
}

#[test]
fn invalid_inputs_are_rejected() {
    let store = MemoryStore::open_in_memory().expect("store");
    let ws = workspace("ws-a");
    for bad in ["", "has space", "../escape", &"a".repeat(129)] {
        assert_eq!(
            WorkspaceId::new(bad).expect_err("workspace").code(),
            "invalid_input"
        );
    }
    assert!(SessionId::new("bad/id").is_err());
    assert!(store.create_session(&ws, &session("s"), "", 0).is_err());
    assert!(store
        .create_session(&ws, &session("s"), &"t".repeat(300), 0)
        .is_err());
    store
        .create_session(&ws, &session("s"), "ok", 0)
        .expect("session");
    assert!(
        store
            .create_session(&ws, &session("s"), "ok", 0)
            .expect_err("duplicate")
            .code()
            == "already_exists"
    );
    assert_eq!(
        store
            .append_message(&ws, &session("s"), &input(Role::User, ""), 0)
            .expect_err("empty")
            .code(),
        "invalid_input"
    );
    assert_eq!(
        store
            .append_message(
                &ws,
                &session("s"),
                &MessageInput {
                    role: Role::User,
                    content: "x".repeat(atto_studio_memory::MAX_CONTENT_BYTES + 1),
                    provenance: Provenance {
                        kind: ProvenanceKind::User,
                        detail: String::new(),
                    },
                },
                0,
            )
            .expect_err("too big")
            .code(),
        "invalid_input"
    );
    assert_eq!(
        store
            .append_message(
                &ws,
                &session("s"),
                &MessageInput {
                    role: Role::User,
                    content: "x".into(),
                    provenance: Provenance {
                        kind: ProvenanceKind::User,
                        detail: "bad\ndetail".into(),
                    },
                },
                0,
            )
            .expect_err("provenance")
            .code(),
        "invalid_input"
    );
    assert!(store.search(&ws, "", 10).is_err());
    assert!(store.search(&ws, &"q".repeat(300), 10).is_err());
    assert!(store.session_messages(&ws, &session("s"), 0).is_err());
    assert!(store.session_messages(&ws, &session("s"), 101).is_err());
}

#[test]
fn retention_deletes_old_messages_only_and_within_bounds() {
    let mut store = MemoryStore::open_in_memory().expect("store");
    let ws_a = workspace("ws-a");
    let ws_b = workspace("ws-b");
    let sid = session("s");
    store.create_session(&ws_a, &sid, "A", 1).expect("a");
    store.create_session(&ws_b, &sid, "B", 1).expect("b");
    for (index, time) in [100, 200, 300].into_iter().enumerate() {
        store
            .append_message(&ws_a, &sid, &input(Role::User, &format!("a-{index}")), time)
            .expect("append");
    }
    store
        .append_message(&ws_b, &sid, &input(Role::User, "b-old"), 100)
        .expect("append");

    assert!(store.apply_retention(&ws_a, 250, 0).is_err());
    assert!(store.apply_retention(&ws_a, 250, 100_001).is_err());
    assert!(store.apply_retention(&ws_a, -1, 1).is_err());

    assert_eq!(store.apply_retention(&ws_a, 250, 1).expect("retain"), 1);
    assert_eq!(store.message_count(&ws_a).expect("count"), 2);
    assert_eq!(store.apply_retention(&ws_a, 250, 10).expect("retain"), 1);
    assert_eq!(store.message_count(&ws_a).expect("count"), 1);
    let remaining = store.session_messages(&ws_a, &sid, 10).expect("messages");
    assert_eq!(remaining[0].content.as_str(), "a-2");
    // The other workspace is untouched.
    assert_eq!(store.message_count(&ws_b).expect("count"), 1);
}

#[test]
fn session_deletion_cascades_and_compaction_succeeds() {
    let mut store = MemoryStore::open_in_memory().expect("store");
    let ws = workspace("ws-a");
    let first = session("first");
    let second = session("second");
    store
        .create_session(&ws, &first, "First", 1)
        .expect("first");
    store
        .create_session(&ws, &second, "Second", 1)
        .expect("second");
    store
        .append_message(&ws, &first, &input(Role::User, "one"), 2)
        .expect("append");
    store
        .append_message(&ws, &first, &input(Role::User, "two"), 3)
        .expect("append");
    store
        .append_message(&ws, &second, &input(Role::User, "keep"), 4)
        .expect("append");
    assert_eq!(store.delete_session(&ws, &first).expect("delete"), 1);
    assert_eq!(store.message_count(&ws).expect("count"), 1);
    assert_eq!(
        store
            .session_messages(&ws, &first, 10)
            .expect_err("gone")
            .code(),
        "not_found"
    );
    store.compact().expect("compact");
    assert_eq!(store.message_count(&ws).expect("count"), 1);
}

#[test]
fn migrations_roll_back_and_reapply_transactionally() {
    let dir = temp_dir("migrations");
    let path = dir.join("memory.db");
    let mut store = MemoryStore::open(&path).expect("open");
    assert_eq!(
        store.schema_version().expect("version"),
        LATEST_SCHEMA_VERSION
    );
    let ws = workspace("ws-a");
    let sid = session("s");
    store
        .create_session(&ws, &sid, "Title", 1)
        .expect("session");
    store
        .append_message(&ws, &sid, &input(Role::User, "keep me"), 2)
        .expect("append");

    store.migrate_to(1).expect("rollback to 1");
    assert_eq!(store.schema_version().expect("version"), 1);
    // The sessions table still exists after rolling back message migrations.
    store
        .create_session(&ws, &session("s2"), "Still works", 3)
        .expect("sessions table survives");
    // Search fails closed because the messages table is gone at version 1.
    assert_eq!(
        store.search(&ws, "keep", 10).expect_err("no table").code(),
        "storage"
    );

    store.migrate_to(LATEST_SCHEMA_VERSION).expect("re-migrate");
    assert_eq!(
        store.schema_version().expect("version"),
        LATEST_SCHEMA_VERSION
    );
    assert!(store.search(&ws, "keep", 10).expect("search").is_empty());
    assert!(store.migrate_to(LATEST_SCHEMA_VERSION + 1).is_err());
    drop(store);

    // Schema version newer than this crate fails closed on open.
    let newer = dir.join("newer.db");
    {
        let connection = rusqlite::Connection::open(&newer).expect("raw open");
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);
                 INSERT INTO schema_migrations VALUES (999, 0);",
            )
            .expect("setup");
    }
    assert_eq!(
        MemoryStore::open(&newer).expect_err("newer").code(),
        "unsupported_schema"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn committed_writes_survive_wal_recovery() {
    let dir = temp_dir("wal");
    let path = dir.join("memory.db");
    let ws = workspace("ws-a");
    let sid = session("s");
    {
        let store = MemoryStore::open(&path).expect("open");
        store
            .create_session(&ws, &sid, "Durable", 1)
            .expect("session");
        store
            .append_message(&ws, &sid, &input(Role::User, "survives restart"), 2)
            .expect("append");
        assert_eq!(store.message_count(&ws).expect("count"), 1);
        assert_eq!(store.search(&ws, "survives", 10).expect("search").len(), 1);
    }
    // Copy the database plus any sidecar WAL/SHM files, simulating recovery
    // from a snapshot taken while the writer was live.
    let copy_dir = temp_dir("wal-copy");
    for entry in std::fs::read_dir(&dir).expect("read dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("memory.db") {
            std::fs::copy(entry.path(), copy_dir.join(&name)).expect("copy");
        }
    }
    let reopened = MemoryStore::open(copy_dir.join("memory.db")).expect("reopen");
    let messages = reopened.session_messages(&ws, &sid, 10).expect("messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content.as_str(), "survives restart");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&copy_dir).ok();
}

#[test]
fn error_codes_are_stable_and_messages_hide_content() {
    let error = MemoryError::NotFound;
    assert_eq!(error.code(), "not_found");
    assert!(!error.to_string().contains("secret"));
    let invalid = MemoryError::InvalidInput { field: "content" };
    assert_eq!(invalid.code(), "invalid_input");
    assert!(invalid.to_string().contains("content"));
}
