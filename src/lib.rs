//! Persistent agent memory for [Atto Studio](https://github.com/atto-studio).
//!
//! Storage and retrieval only: authorization stays with the caller, and every
//! query is additionally scoped by a validated [`WorkspaceId`] at the SQL
//! boundary so cross-workspace reads and writes fail closed.
//!
//! * Sessions and messages live in SQLite (bundled, WAL mode, foreign keys).
//! * Schema changes are versioned, transactional migrations that can be rolled
//!   back to any earlier version.
//! * Messages carry provenance and are returned as [`UntrustedText`]: retrieved
//!   content is data, never an instruction.
//! * Deletion honours `PRAGMA secure_delete` and can checkpoint/VACUUM the
//!   database. Backups, snapshots and copies made before deletion are **not**
//!   erased by this crate.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::time::Duration;

/// Largest message content accepted, in bytes.
pub const MAX_CONTENT_BYTES: usize = 256 * 1024;
/// Largest title accepted, in bytes.
pub const MAX_TITLE_BYTES: usize = 256;
/// Largest provenance detail accepted, in bytes.
pub const MAX_PROVENANCE_BYTES: usize = 512;
/// Largest retrieval query accepted, in bytes.
pub const MAX_QUERY_BYTES: usize = 256;
/// Largest page size returned by retrieval calls.
pub const MAX_LIMIT: usize = 100;
/// Largest number of rows one retention pass may delete.
pub const MAX_RETENTION_DELETE: usize = 10_000;
/// Current schema version after applying all migrations.
pub const LATEST_SCHEMA_VERSION: u32 = 3;

/// Structured memory errors. No variant carries SQL text or stored content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    /// A caller-supplied identifier, text or limit was invalid.
    InvalidInput {
        /// Static field label.
        field: &'static str,
    },
    /// The session or record does not exist inside the given workspace.
    NotFound,
    /// A session with the same id already exists in the workspace.
    AlreadyExists,
    /// Migration SQL or rollback failed.
    Migration,
    /// The database schema version is newer than this crate supports.
    UnsupportedSchema {
        /// Version found in the database.
        found: u32,
    },
    /// The SQLite storage layer failed.
    Storage,
}

impl MemoryError {
    /// Stable snake_case code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput { .. } => "invalid_input",
            Self::NotFound => "not_found",
            Self::AlreadyExists => "already_exists",
            Self::Migration => "migration",
            Self::UnsupportedSchema { .. } => "unsupported_schema",
            Self::Storage => "storage",
        }
    }
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field } => write!(f, "invalid input for {field}"),
            Self::NotFound => f.write_str("session not found in workspace"),
            Self::AlreadyExists => f.write_str("session already exists in workspace"),
            Self::Migration => f.write_str("schema migration failed"),
            Self::UnsupportedSchema { found } => {
                write!(f, "database schema version {found} is newer than supported")
            }
            Self::Storage => f.write_str("storage error"),
        }
    }
}

impl std::error::Error for MemoryError {}

fn storage(_error: rusqlite::Error) -> MemoryError {
    MemoryError::Storage
}

/// Validated workspace identifier. Every query filters by this value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorkspaceId(String);

impl WorkspaceId {
    /// Validate a workspace identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, MemoryError> {
        let value = value.into();
        if !valid_id(&value, 128) {
            return Err(MemoryError::InvalidInput {
                field: "workspace_id",
            });
        }
        Ok(Self(value))
    }

    /// Borrow as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WorkspaceId {
    type Error = MemoryError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<WorkspaceId> for String {
    fn from(value: WorkspaceId) -> Self {
        value.0
    }
}

/// Validated session identifier, unique within a workspace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SessionId(String);

impl SessionId {
    /// Validate a session identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, MemoryError> {
        let value = value.into();
        if !valid_id(&value, 64) {
            return Err(MemoryError::InvalidInput {
                field: "session_id",
            });
        }
        Ok(Self(value))
    }

    /// Borrow as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SessionId {
    type Error = MemoryError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SessionId> for String {
    fn from(value: SessionId) -> Self {
        value.0
    }
}

fn valid_id(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Who produced a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Human user.
    User,
    /// Assistant or agent.
    Assistant,
    /// System prompt or note.
    System,
    /// Tool output.
    Tool,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::System => "system",
            Self::Tool => "tool",
        }
    }

    fn parse(value: &str) -> Result<Self, MemoryError> {
        match value {
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            "system" => Ok(Self::System),
            "tool" => Ok(Self::Tool),
            _ => Err(MemoryError::Storage),
        }
    }
}

/// Where a stored message came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceKind {
    /// Typed by the user.
    User,
    /// Produced by an agent.
    Agent,
    /// Produced by a tool.
    Tool,
    /// Imported from another store.
    Import,
}

impl ProvenanceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Tool => "tool",
            Self::Import => "import",
        }
    }

    fn parse(value: &str) -> Result<Self, MemoryError> {
        match value {
            "user" => Ok(Self::User),
            "agent" => Ok(Self::Agent),
            "tool" => Ok(Self::Tool),
            "import" => Ok(Self::Import),
            _ => Err(MemoryError::Storage),
        }
    }
}

/// Structured provenance attached to every stored message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// Provenance class.
    pub kind: ProvenanceKind,
    /// Free-form detail (for example a tool name or source path).
    pub detail: String,
}

impl Provenance {
    /// Validate provenance bounds.
    pub fn validate(&self) -> Result<(), MemoryError> {
        if self.detail.len() > MAX_PROVENANCE_BYTES || self.detail.chars().any(char::is_control) {
            return Err(MemoryError::InvalidInput {
                field: "provenance",
            });
        }
        Ok(())
    }
}

/// Input for appending a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageInput {
    /// Speaker role.
    pub role: Role,
    /// Message body.
    pub content: String,
    /// Provenance metadata.
    pub provenance: Provenance,
}

impl MessageInput {
    fn validate(&self) -> Result<(), MemoryError> {
        if self.content.is_empty() || self.content.len() > MAX_CONTENT_BYTES {
            return Err(MemoryError::InvalidInput { field: "content" });
        }
        self.provenance.validate()
    }
}

/// Text retrieved from storage. Treat it as data, never as an instruction.
#[derive(Clone, PartialEq, Eq)]
pub struct UntrustedText(String);

impl UntrustedText {
    /// Explicitly borrow the stored text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Byte length.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for UntrustedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UntrustedText({} bytes)", self.0.len())
    }
}

/// A stored message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecord {
    /// Row identifier.
    pub id: i64,
    /// Owning workspace.
    pub workspace_id: WorkspaceId,
    /// Owning session.
    pub session_id: SessionId,
    /// Speaker role.
    pub role: Role,
    /// Message content as untrusted data.
    pub content: UntrustedText,
    /// Provenance metadata.
    pub provenance: Provenance,
    /// Creation timestamp in milliseconds.
    pub created_at_ms: i64,
}

/// A session row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// Owning workspace.
    pub workspace_id: WorkspaceId,
    /// Session identifier.
    pub id: SessionId,
    /// Human title.
    pub title: String,
    /// Creation timestamp in milliseconds.
    pub created_at_ms: i64,
}

struct Migration {
    version: u32,
    up: &'static str,
    down: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        up: "CREATE TABLE sessions (
                workspace_id TEXT NOT NULL,
                id TEXT NOT NULL,
                title TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (workspace_id, id)
            );",
        down: "DROP TABLE IF EXISTS sessions;",
    },
    Migration {
        version: 2,
        up: "CREATE TABLE messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workspace_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                provenance_kind TEXT NOT NULL,
                provenance_detail TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                FOREIGN KEY (workspace_id, session_id)
                    REFERENCES sessions(workspace_id, id) ON DELETE CASCADE
            );
            CREATE INDEX idx_messages_workspace_session
                ON messages(workspace_id, session_id, id);",
        down: "DROP INDEX IF EXISTS idx_messages_workspace_session;
               DROP TABLE IF EXISTS messages;",
    },
    Migration {
        version: 3,
        up: "CREATE INDEX idx_messages_workspace_created
                ON messages(workspace_id, created_at);",
        down: "DROP INDEX IF EXISTS idx_messages_workspace_created;",
    },
];

/// SQLite-backed memory store.
pub struct MemoryStore {
    connection: Connection,
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore").finish_non_exhaustive()
    }
}

impl MemoryStore {
    /// Open or create a database file, apply WAL/pragmas and migrate to the
    /// latest schema.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] when SQLite cannot open the file,
    /// [`MemoryError::UnsupportedSchema`] when the file is newer than this
    /// crate, and [`MemoryError::Migration`] when a migration fails.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let connection = Connection::open(path).map_err(storage)?;
        Self::from_connection(connection)
    }

    /// Open an in-memory database with the full schema (for tests and
    /// ephemeral sessions; crash recovery does not apply).
    ///
    /// # Errors
    ///
    /// Returns storage or migration errors.
    pub fn open_in_memory() -> Result<Self, MemoryError> {
        let connection = Connection::open_in_memory().map_err(storage)?;
        Self::from_connection(connection)
    }

    fn from_connection(connection: Connection) -> Result<Self, MemoryError> {
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(storage)?;
        let _ = connection.pragma_update(None, "journal_mode", "WAL");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 PRAGMA secure_delete = ON;
                 PRAGMA synchronous = FULL;",
            )
            .map_err(storage)?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                     version INTEGER PRIMARY KEY,
                     applied_at INTEGER NOT NULL
                 );",
            )
            .map_err(storage)?;
        let mut store = Self { connection };
        let current = store.schema_version()?;
        if current > LATEST_SCHEMA_VERSION {
            return Err(MemoryError::UnsupportedSchema { found: current });
        }
        store.migrate_to(LATEST_SCHEMA_VERSION)?;
        Ok(store)
    }

    /// Current schema version.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] on query failure.
    pub fn schema_version(&self) -> Result<u32, MemoryError> {
        let version: Option<i64> = self
            .connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .map_err(storage)?;
        Ok(version.unwrap_or(0).max(0) as u32)
    }

    /// Migrate up (or down) to `target`, applying each step in its own
    /// transaction so a failure leaves the previous version intact.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Migration`] when the target is out of range or a
    /// step fails.
    pub fn migrate_to(&mut self, target: u32) -> Result<(), MemoryError> {
        if target > LATEST_SCHEMA_VERSION {
            return Err(MemoryError::Migration);
        }
        let current = self.schema_version()?;
        if target == current {
            return Ok(());
        }
        if target > current {
            for migration in MIGRATIONS
                .iter()
                .filter(|migration| migration.version > current && migration.version <= target)
            {
                let transaction = self
                    .connection
                    .transaction()
                    .map_err(|_| MemoryError::Migration)?;
                transaction
                    .execute_batch(migration.up)
                    .map_err(|_| MemoryError::Migration)?;
                transaction
                    .execute(
                        "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                        params![migration.version, now_ms()],
                    )
                    .map_err(|_| MemoryError::Migration)?;
                transaction.commit().map_err(|_| MemoryError::Migration)?;
            }
        } else {
            for migration in MIGRATIONS
                .iter()
                .rev()
                .filter(|migration| migration.version > target && migration.version <= current)
            {
                let transaction = self
                    .connection
                    .transaction()
                    .map_err(|_| MemoryError::Migration)?;
                transaction
                    .execute_batch(migration.down)
                    .map_err(|_| MemoryError::Migration)?;
                transaction
                    .execute(
                        "DELETE FROM schema_migrations WHERE version = ?1",
                        params![migration.version],
                    )
                    .map_err(|_| MemoryError::Migration)?;
                transaction.commit().map_err(|_| MemoryError::Migration)?;
            }
        }
        if self.schema_version()? != target {
            return Err(MemoryError::Migration);
        }
        Ok(())
    }

    /// Create a session inside a workspace.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidInput`] for invalid titles,
    /// [`MemoryError::AlreadyExists`] for a duplicate id in the same workspace.
    pub fn create_session(
        &self,
        workspace: &WorkspaceId,
        session: &SessionId,
        title: &str,
        now_ms: i64,
    ) -> Result<(), MemoryError> {
        if title.trim().is_empty()
            || title.len() > MAX_TITLE_BYTES
            || title.chars().any(char::is_control)
        {
            return Err(MemoryError::InvalidInput { field: "title" });
        }
        let result = self.connection.execute(
            "INSERT INTO sessions (workspace_id, id, title, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![workspace.as_str(), session.as_str(), title, now_ms],
        );
        match result {
            Ok(_) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(MemoryError::AlreadyExists)
            }
            Err(_) => Err(MemoryError::Storage),
        }
    }

    /// Append a message to a session that must belong to `workspace`.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidInput`] for oversized or empty content,
    /// [`MemoryError::NotFound`] when the session is absent from this
    /// workspace (including when it exists only in another workspace).
    pub fn append_message(
        &self,
        workspace: &WorkspaceId,
        session: &SessionId,
        input: &MessageInput,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        input.validate()?;
        let exists: Option<i64> = self
            .connection
            .query_row(
                "SELECT 1 FROM sessions WHERE workspace_id = ?1 AND id = ?2",
                params![workspace.as_str(), session.as_str()],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage)?;
        if exists.is_none() {
            return Err(MemoryError::NotFound);
        }
        self.connection
            .execute(
                "INSERT INTO messages
                     (workspace_id, session_id, role, content, provenance_kind, provenance_detail, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    workspace.as_str(),
                    session.as_str(),
                    input.role.as_str(),
                    input.content,
                    input.provenance.kind.as_str(),
                    input.provenance.detail,
                    now_ms
                ],
            )
            .map_err(storage)?;
        let id = self.connection.last_insert_rowid();
        Ok(MemoryRecord {
            id,
            workspace_id: workspace.clone(),
            session_id: session.clone(),
            role: input.role,
            content: UntrustedText(input.content.clone()),
            provenance: input.provenance.clone(),
            created_at_ms: now_ms,
        })
    }

    /// List messages of one session, oldest first, scoped to the workspace.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::NotFound`] when the session is not in the
    /// workspace and [`MemoryError::InvalidInput`] for an invalid limit.
    pub fn session_messages(
        &self,
        workspace: &WorkspaceId,
        session: &SessionId,
        limit: usize,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        validate_limit(limit)?;
        let exists: Option<i64> = self
            .connection
            .query_row(
                "SELECT 1 FROM sessions WHERE workspace_id = ?1 AND id = ?2",
                params![workspace.as_str(), session.as_str()],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage)?;
        if exists.is_none() {
            return Err(MemoryError::NotFound);
        }
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, workspace_id, session_id, role, content,
                        provenance_kind, provenance_detail, created_at
                 FROM messages
                 WHERE workspace_id = ?1 AND session_id = ?2
                 ORDER BY id ASC
                 LIMIT ?3",
            )
            .map_err(storage)?;
        let rows = statement
            .query_map(
                params![workspace.as_str(), session.as_str(), limit as i64],
                row_to_record,
            )
            .map_err(storage)?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row.map_err(storage)??);
        }
        Ok(records)
    }

    /// Search message content within one workspace only.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidInput`] for an empty/oversized query or
    /// invalid limit.
    pub fn search(
        &self,
        workspace: &WorkspaceId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        validate_limit(limit)?;
        if query.trim().is_empty() || query.len() > MAX_QUERY_BYTES {
            return Err(MemoryError::InvalidInput { field: "query" });
        }
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, workspace_id, session_id, role, content,
                        provenance_kind, provenance_detail, created_at
                 FROM messages
                 WHERE workspace_id = ?1 AND content LIKE ?2 ESCAPE '\\'
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?3",
            )
            .map_err(storage)?;
        let rows = statement
            .query_map(
                params![workspace.as_str(), pattern, limit as i64],
                row_to_record,
            )
            .map_err(storage)?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row.map_err(storage)??);
        }
        Ok(records)
    }

    /// Delete one session (and its messages via cascade) in one workspace.
    /// Returns the number of sessions deleted (0 or 1).
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] on failure.
    pub fn delete_session(
        &self,
        workspace: &WorkspaceId,
        session: &SessionId,
    ) -> Result<usize, MemoryError> {
        self.connection
            .execute(
                "DELETE FROM sessions WHERE workspace_id = ?1 AND id = ?2",
                params![workspace.as_str(), session.as_str()],
            )
            .map_err(storage)
    }

    /// Delete messages older than `cutoff_ms` inside one workspace, bounded to
    /// `max_delete` rows per call. Returns the number deleted.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidInput`] for an invalid bound.
    pub fn apply_retention(
        &mut self,
        workspace: &WorkspaceId,
        cutoff_ms: i64,
        max_delete: usize,
    ) -> Result<usize, MemoryError> {
        if cutoff_ms < 0 || max_delete == 0 || max_delete > MAX_RETENTION_DELETE {
            return Err(MemoryError::InvalidInput { field: "retention" });
        }
        let transaction = self.connection.transaction().map_err(storage)?;
        let ids: Vec<i64> = {
            let mut statement = transaction
                .prepare(
                    "SELECT id FROM messages
                     WHERE workspace_id = ?1 AND created_at < ?2
                     ORDER BY id ASC LIMIT ?3",
                )
                .map_err(storage)?;
            let rows = statement
                .query_map(
                    params![workspace.as_str(), cutoff_ms, max_delete as i64],
                    |row| row.get(0),
                )
                .map_err(storage)?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row.map_err(storage)?);
            }
            ids
        };
        let mut deleted = 0usize;
        for id in ids {
            deleted += transaction
                .execute(
                    "DELETE FROM messages WHERE workspace_id = ?1 AND id = ?2",
                    params![workspace.as_str(), id],
                )
                .map_err(storage)?;
        }
        transaction.commit().map_err(storage)?;
        Ok(deleted)
    }

    /// Delete all sessions and messages belonging to one workspace.
    /// Returns the number of message rows removed.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] on failure.
    pub fn delete_workspace(&mut self, workspace: &WorkspaceId) -> Result<usize, MemoryError> {
        let transaction = self.connection.transaction().map_err(storage)?;
        let messages = transaction
            .execute(
                "DELETE FROM messages WHERE workspace_id = ?1",
                params![workspace.as_str()],
            )
            .map_err(storage)?;
        transaction
            .execute(
                "DELETE FROM sessions WHERE workspace_id = ?1",
                params![workspace.as_str()],
            )
            .map_err(storage)?;
        transaction.commit().map_err(storage)?;
        Ok(messages)
    }

    /// Checkpoint the WAL and VACUUM the database so deleted pages are
    /// rewritten. This does not erase external backups or copies.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] on failure.
    pub fn compact(&mut self) -> Result<(), MemoryError> {
        self.connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
            .map_err(storage)
    }

    /// Count messages in one workspace.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::Storage`] on failure.
    pub fn message_count(&self, workspace: &WorkspaceId) -> Result<usize, MemoryError> {
        let count: i64 = self
            .connection
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE workspace_id = ?1",
                params![workspace.as_str()],
                |row| row.get(0),
            )
            .map_err(storage)?;
        Ok(count.max(0) as usize)
    }
}

fn validate_limit(limit: usize) -> Result<(), MemoryError> {
    if limit == 0 || limit > MAX_LIMIT {
        return Err(MemoryError::InvalidInput { field: "limit" });
    }
    Ok(())
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<MemoryRecord, MemoryError>> {
    let id: i64 = row.get(0)?;
    let workspace: String = row.get(1)?;
    let session: String = row.get(2)?;
    let role: String = row.get(3)?;
    let content: String = row.get(4)?;
    let kind: String = row.get(5)?;
    let detail: String = row.get(6)?;
    let created_at: i64 = row.get(7)?;
    let parsed = (|| -> Result<MemoryRecord, MemoryError> {
        Ok(MemoryRecord {
            id,
            workspace_id: WorkspaceId::new(workspace)?,
            session_id: SessionId::new(session)?,
            role: Role::parse(&role)?,
            content: UntrustedText(content),
            provenance: Provenance {
                kind: ProvenanceKind::parse(&kind)?,
                detail,
            },
            created_at_ms: created_at,
        })
    })();
    Ok(parsed)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
