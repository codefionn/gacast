//! A GlueSQL storage on redb that seals every schema and row.
//!
//! On disk, redb table names are hex HMACs of the SQL table names, row keys are HMACs of the
//! table name and the primary key, and every value is `nonce || XChaCha20-Poly1305(ciphertext)`.
//! The associated data binds a value to its kind, table name and stored key, so a sealed value
//! copied elsewhere fails to open.

use {
    crate::{
        error::{Result, StoreError},
        key::Key,
    },
    chacha20poly1305::{
        KeyInit, XChaCha20Poly1305, XNonce,
        aead::{Aead, Payload},
    },
    gluesql_core::{
        data::{Key as SqlKey, Schema, Value},
        error::Result as SqlResult,
        store::{
            AlterTable, CustomFunction, CustomFunctionMut, Index, IndexMut, Metadata, Planner,
            RowIter, Store, StoreMut, Transaction,
        },
    },
    hmac::{Hmac, Mac},
    redb::{Builder, Database, ReadableTable, TableDefinition, TableError, WriteTransaction},
    sha2::Sha256,
    std::{fmt::Write, path::Path},
    zeroize::Zeroizing,
};

const NONCE_LEN: usize = 24;
const SCHEMAS: TableDefinition<&'static [u8], Vec<u8>> = TableDefinition::new("schemas");
const META: TableDefinition<&'static [u8], Vec<u8>> = TableDefinition::new("sealed_meta");
const CHECK_KEY: &[u8] = b"check";
const CHECK_PLAINTEXT: &[u8] = b"gacast-store check value v1";

pub struct SealedStorage {
    db: Database,
    seal: Key,
    lookup: Key,
    active: Option<WriteTransaction>,
}

impl std::fmt::Debug for SealedStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedStorage").finish_non_exhaustive()
    }
}

fn frame(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend_from_slice(&(p.len() as u64).to_le_bytes());
        out.extend_from_slice(p);
    }
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

pub(crate) fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    // A directory that already existed keeps its old mode. Restrict it before any file is
    // created inside, so a new database file's umask-default mode is never reachable by
    // other users, not even until it is restricted itself.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub(crate) fn restrict_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

impl SealedStorage {
    /// Opens or creates the file. `master` is the master key; subkeys are derived here.
    pub fn open(path: &Path, master: &Key) -> Result<Self> {
        let mut create = std::fs::OpenOptions::new();
        create.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            create.mode(0o600);
        }
        let (db, is_new) = match create.open(path) {
            Ok(file) => (
                Builder::new()
                    .create_with_file_format_v3(true)
                    .create_file(file)?,
                true,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
                    return Err(StoreError::InvalidPath(path.display().to_string()));
                }
                (Database::open(path)?, false)
            }
            Err(e) => return Err(e.into()),
        };
        let mut this = Self {
            db,
            seal: master.seal(),
            lookup: master.lookup(),
            active: None,
        };
        this.verify_or_init_check(is_new)?;
        Ok(this)
    }

    fn verify_or_init_check(&mut self, is_new: bool) -> Result<()> {
        let existing = {
            let read = self.db.begin_read()?;
            match read.open_table(META) {
                Ok(t) => t.get(CHECK_KEY)?.map(|v| v.value()),
                Err(TableError::TableDoesNotExist(_)) => None,
                Err(e) => return Err(e.into()),
            }
        };
        let aad = frame(&[b"check"]);
        match existing {
            Some(sealed) => match self.unseal(&aad, &sealed) {
                Ok(pt) if pt.as_slice() == CHECK_PLAINTEXT => Ok(()),
                Ok(_) | Err(StoreError::Unseal) => Err(StoreError::WrongKey),
                Err(e) => Err(e),
            },
            None if !is_new => Err(StoreError::Corrupt(
                "missing sealed check value in existing database".to_owned(),
            )),
            None => {
                let sealed = self.seal_bytes(&aad, CHECK_PLAINTEXT)?;
                let txn = self.db.begin_write()?;
                {
                    let mut t = txn.open_table(META)?;
                    t.insert(CHECK_KEY, sealed)?;
                }
                txn.commit()?;
                Ok(())
            }
        }
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.seal.as_bytes().into())
    }

    fn seal_bytes(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).expect("OS random source unavailable");
        let ct = self
            .cipher()
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| StoreError::Seal)?;
        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    fn unseal(&self, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if sealed.len() < NONCE_LEN {
            return Err(StoreError::Unseal);
        }
        let (nonce, ct) = sealed.split_at(NONCE_LEN);
        let nonce = XNonce::try_from(nonce).map_err(|_| StoreError::Unseal)?;
        self.cipher()
            .decrypt(&nonce, Payload { msg: ct, aad })
            .map(Zeroizing::new)
            .map_err(|_| StoreError::Unseal)
    }

    fn mac(&self, parts: &[&[u8]]) -> [u8; 32] {
        let mut m = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(self.lookup.as_bytes())
            .expect("HMAC accepts any key length");
        m.update(&frame(parts));
        m.finalize().into_bytes().into()
    }

    /// Name of the redb table that holds the rows of `table`.
    pub(crate) fn stored_table_name(&self, table: &str) -> String {
        let mac = self.mac(&[b"table", table.as_bytes()]);
        let mut s = String::with_capacity(64);
        for b in mac {
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    fn schema_key(&self, table: &str) -> [u8; 32] {
        self.mac(&[b"schema", table.as_bytes()])
    }

    fn row_key(&self, table: &str, key: &SqlKey) -> Result<[u8; 32]> {
        let kb = key
            .to_cmp_be_bytes()
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        Ok(self.mac(&[b"row", table.as_bytes(), &kb]))
    }

    fn row_aad(table: &str, stored: &[u8]) -> Vec<u8> {
        frame(&[b"row", table.as_bytes(), stored])
    }

    fn txn(&self) -> Result<&WriteTransaction> {
        self.active
            .as_ref()
            .ok_or_else(|| StoreError::Redb("no active transaction".to_owned()))
    }

    fn raw_get(
        &self,
        def: TableDefinition<'_, &'static [u8], Vec<u8>>,
        key: &[u8],
    ) -> Result<Option<Vec<u8>>> {
        if let Some(txn) = &self.active {
            let t = txn.open_table(def)?;
            return Ok(t.get(key)?.map(|v| v.value()));
        }
        let read = self.db.begin_read()?;
        match read.open_table(def) {
            Ok(t) => Ok(t.get(key)?.map(|v| v.value())),
            Err(TableError::TableDoesNotExist(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn raw_scan(
        &self,
        def: TableDefinition<'_, &'static [u8], Vec<u8>>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        if let Some(txn) = &self.active {
            let t = txn.open_table(def)?;
            return collect(&t);
        }
        let read = self.db.begin_read()?;
        match read.open_table(def) {
            Ok(t) => collect(&t),
            Err(TableError::TableDoesNotExist(_)) => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn do_fetch_schema(&self, table: &str) -> Result<Option<Schema>> {
        let stored = self.schema_key(table);
        match self.raw_get(SCHEMAS, &stored)? {
            Some(sealed) => {
                let schema = self.open_schema_any(&stored, &sealed)?;
                if schema.table_name != table {
                    return Err(StoreError::Unseal);
                }
                Ok(Some(schema))
            }
            None => Ok(None),
        }
    }

    fn do_fetch_all_schemas(&self) -> Result<Vec<Schema>> {
        let mut out = Vec::new();
        for (stored, sealed) in self.raw_scan(SCHEMAS)? {
            out.push(self.open_schema_any(&stored, &sealed)?);
        }
        Ok(out)
    }

    fn open_schema_any(&self, stored: &[u8], sealed: &[u8]) -> Result<Schema> {
        // The AAD of a schema is its stored key, which is an HMAC of the table name, so the name
        // is bound without being needed to open it. The name inside is checked against the key.
        let pt = self.unseal(&frame(&[b"schema", stored]), sealed)?;
        let schema: Schema = bincode::deserialize(&pt)?;
        if !ct_eq(self.schema_key(&schema.table_name).as_slice(), stored) {
            return Err(StoreError::Unseal);
        }
        Ok(schema)
    }

    fn do_fetch_data(&self, table: &str, key: &SqlKey) -> Result<Option<Vec<Value>>> {
        let name = self.stored_table_name(table);
        let stored = self.row_key(table, key)?;
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        match self.raw_get(def, &stored)? {
            Some(sealed) => {
                let (_, row) = self.open_row(table, &stored, &sealed)?;
                Ok(Some(row))
            }
            None => Ok(None),
        }
    }

    fn open_row(&self, table: &str, stored: &[u8], sealed: &[u8]) -> Result<(SqlKey, Vec<Value>)> {
        let pt = self.unseal(&Self::row_aad(table, stored), sealed)?;
        let (key, row): (SqlKey, Vec<Value>) = bincode::deserialize(&pt)?;
        if !ct_eq(self.row_key(table, &key)?.as_slice(), stored) {
            return Err(StoreError::Unseal);
        }
        Ok((key, row))
    }

    fn do_scan(&self, table: &str) -> Result<Vec<(SqlKey, Vec<Value>)>> {
        let name = self.stored_table_name(table);
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        let mut rows = self
            .raw_scan(def)?
            .into_iter()
            .map(|(stored, sealed)| self.open_row(table, &stored, &sealed))
            .collect::<Result<Vec<_>>>()?;
        // Stored keys are HMACs, so redb order is random. Scans return primary key order,
        // as gluesql-redb-storage does.
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(rows)
    }

    fn put_rows(&mut self, table: &str, rows: Vec<(SqlKey, Vec<Value>)>) -> Result<()> {
        let name = self.stored_table_name(table);
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        let mut sealed_rows = Vec::with_capacity(rows.len());
        for (key, row) in rows {
            let stored = self.row_key(table, &key)?;
            let pt = Zeroizing::new(bincode::serialize(&(&key, &row))?);
            let sealed = self.seal_bytes(&Self::row_aad(table, &stored), &pt)?;
            sealed_rows.push((stored, sealed));
        }
        let txn = self.txn()?;
        let mut t = txn.open_table(def)?;
        for (stored, sealed) in sealed_rows {
            t.insert(stored.as_slice(), sealed)?;
        }
        Ok(())
    }

    fn do_insert_schema(&mut self, schema: &Schema) -> Result<()> {
        let stored = self.schema_key(&schema.table_name);
        let pt = Zeroizing::new(bincode::serialize(schema)?);
        let sealed = self.seal_bytes(&frame(&[b"schema", &stored]), &pt)?;
        let name = self.stored_table_name(&schema.table_name);
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        let txn = self.txn()?;
        {
            let mut t = txn.open_table(SCHEMAS)?;
            t.insert(stored.as_slice(), sealed)?;
        }
        txn.open_table(def)?;
        Ok(())
    }

    fn do_delete_schema(&mut self, table: &str) -> Result<()> {
        let stored = self.schema_key(table);
        let name = self.stored_table_name(table);
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        let txn = self.txn()?;
        {
            let mut t = txn.open_table(SCHEMAS)?;
            t.remove(stored.as_slice())?;
        }
        txn.delete_table(def)?;
        Ok(())
    }

    fn do_delete_data(&mut self, table: &str, keys: Vec<SqlKey>) -> Result<()> {
        let name = self.stored_table_name(table);
        let def: TableDefinition<'_, &'static [u8], Vec<u8>> = TableDefinition::new(&name);
        let stored: Vec<[u8; 32]> = keys
            .iter()
            .map(|k| self.row_key(table, k))
            .collect::<Result<_>>()?;
        let txn = self.txn()?;
        let mut t = txn.open_table(def)?;
        for s in stored {
            t.remove(s.as_slice())?;
        }
        Ok(())
    }

    fn do_begin(&mut self, autocommit: bool) -> Result<bool> {
        match (&self.active, autocommit) {
            (Some(_), true) => Ok(false),
            (Some(_), false) => Err(StoreError::Redb(
                "nested transaction is not supported".to_owned(),
            )),
            (None, _) => {
                let txn = self.db.begin_write()?;
                self.active = Some(txn);
                Ok(autocommit)
            }
        }
    }
}

fn collect<T: ReadableTable<&'static [u8], Vec<u8>>>(t: &T) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut out = Vec::new();
    for entry in t.iter()? {
        let (k, v) = entry?;
        out.push((k.value().to_vec(), v.value()));
    }
    Ok(out)
}

impl Store for SealedStorage {
    fn fetch_all_schemas(&self) -> SqlResult<Vec<Schema>> {
        self.do_fetch_all_schemas().map_err(Into::into)
    }

    fn fetch_schema(&self, table_name: &str) -> SqlResult<Option<Schema>> {
        self.do_fetch_schema(table_name).map_err(Into::into)
    }

    fn fetch_data(&self, table_name: &str, key: &SqlKey) -> SqlResult<Option<Vec<Value>>> {
        self.do_fetch_data(table_name, key).map_err(Into::into)
    }

    fn scan_data<'a>(&'a self, table_name: &str) -> SqlResult<RowIter<'a>> {
        let rows = self.do_scan(table_name)?;
        Ok(Box::new(rows.into_iter().map(Ok)))
    }
}

impl StoreMut for SealedStorage {
    fn insert_schema(&mut self, schema: &Schema) -> SqlResult<()> {
        self.do_insert_schema(schema).map_err(Into::into)
    }

    fn delete_schema(&mut self, table_name: &str) -> SqlResult<()> {
        self.do_delete_schema(table_name).map_err(Into::into)
    }

    fn append_data(&mut self, table_name: &str, rows: Vec<Vec<Value>>) -> SqlResult<()> {
        let rows = rows
            .into_iter()
            .map(|row| {
                let mut id = [0u8; 16];
                getrandom::fill(&mut id).expect("OS random source unavailable");
                (SqlKey::Uuid(u128::from_le_bytes(id)), row)
            })
            .collect();
        self.put_rows(table_name, rows).map_err(Into::into)
    }

    fn insert_data(&mut self, table_name: &str, rows: Vec<(SqlKey, Vec<Value>)>) -> SqlResult<()> {
        self.put_rows(table_name, rows).map_err(Into::into)
    }

    fn delete_data(&mut self, table_name: &str, keys: Vec<SqlKey>) -> SqlResult<()> {
        self.do_delete_data(table_name, keys).map_err(Into::into)
    }
}

impl Transaction for SealedStorage {
    fn begin(&mut self, autocommit: bool) -> SqlResult<bool> {
        self.do_begin(autocommit).map_err(Into::into)
    }

    fn rollback(&mut self) -> SqlResult<()> {
        if let Some(a) = self.active.take() {
            a.abort().map_err(StoreError::from)?;
        }
        Ok(())
    }

    fn commit(&mut self) -> SqlResult<()> {
        if let Some(a) = self.active.take() {
            a.commit().map_err(StoreError::from)?;
        }
        Ok(())
    }
}

impl AlterTable for SealedStorage {}
impl Index for SealedStorage {}
impl IndexMut for SealedStorage {}
impl Metadata for SealedStorage {}
impl CustomFunction for SealedStorage {}
impl CustomFunctionMut for SealedStorage {}
impl Planner for SealedStorage {}
