use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    /// The key does not open the sealed check value of this file.
    #[error("wrong key for this database")]
    WrongKey,
    /// The file was written by a newer version of the code.
    #[error("database schema version {stored} is newer than the {known} this build knows")]
    NewerVersion { stored: i64, known: i64 },
    /// A sealed value failed to open. The file is damaged or a value was moved.
    #[error("sealed value could not be opened")]
    Unseal,
    #[error("sealing failed")]
    Seal,
    #[error("corrupt database: {0}")]
    Corrupt(String),
    #[error("storage: {0}")]
    Redb(String),
    #[error("sql: {0}")]
    Sql(#[from] gluesql_core::error::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization: {0}")]
    Serde(#[from] bincode::Error),
    #[error("invalid account directory: {0}")]
    InvalidPath(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

macro_rules! from_redb {
    ($($t:ty),+) => {
        $(impl From<$t> for StoreError {
            fn from(e: $t) -> Self {
                StoreError::Redb(e.to_string())
            }
        })+
    };
}

from_redb!(
    redb::DatabaseError,
    redb::StorageError,
    redb::TableError,
    redb::TransactionError,
    redb::CommitError
);

impl From<StoreError> for gluesql_core::error::Error {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Sql(inner) => inner,
            other => gluesql_core::error::Error::StorageMsg(other.to_string()),
        }
    }
}
