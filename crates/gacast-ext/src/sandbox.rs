//! The only way Lua code reaches a file: sources inside the extension directory.

use std::{
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

/// The biggest Lua source the loader reads.
pub const MAX_SOURCE: u64 = 1024 * 1024;

/// A module's source and its chunk name.
pub type Module = (Vec<u8>, Vec<u8>);

/// Reads Lua sources from one extension directory and nowhere else.
#[derive(Debug, Clone)]
pub struct Sources {
    root: PathBuf,
}

impl Sources {
    /// `root` must exist. It is resolved once, so a later swap of the directory for a link
    /// cannot widen it.
    pub fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    /// Reads the file at the relative `path` (as `loadfile`, `dofile` and `require` pass it).
    ///
    /// Refused with `PermissionDenied`: absolute paths, `..`, anything not ending in `.lua`,
    /// and a path whose canonical form leaves the extension directory (a link). Reading stdin
    /// (`None`) is refused too.
    pub fn read(&self, path: Option<&[u8]>) -> io::Result<Vec<u8>> {
        let denied = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, why.to_owned());
        let raw = path.ok_or_else(|| denied("standard input is not available"))?;
        let text = std::str::from_utf8(raw).map_err(|_| denied("path is not UTF-8"))?;
        let rel = Path::new(text);
        if text.is_empty() || rel.is_absolute() {
            return Err(denied("only relative paths are available"));
        }
        let mut clean = PathBuf::new();
        for part in rel.components() {
            match part {
                Component::Normal(p) => clean.push(p),
                Component::CurDir => {}
                _ => return Err(denied("path leaves the extension directory")),
            }
        }
        if clean.extension().is_none_or(|e| e != "lua") {
            return Err(denied("only .lua files are available"));
        }
        let full = self.root.join(&clean).canonicalize()?;
        if !full.starts_with(&self.root) {
            return Err(denied("path leaves the extension directory"));
        }
        if full.extension().is_none_or(|e| e != "lua") {
            return Err(denied("only .lua files are available"));
        }
        let file = std::fs::File::open(&full)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "not a file"));
        }
        if meta.len() > MAX_SOURCE {
            return Err(denied("source file is too large"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_SOURCE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SOURCE {
            return Err(denied("source file is too large"));
        }
        // Mirror oximond's file loader prefix normalization (UTF-8 BOM + optional `#` shebang
        // line) before rejecting binary chunks, so a prefixed binary chunk cannot bypass the check.
        let mut check = bytes.as_slice();
        if let Some(rest) = check.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            check = rest;
        }
        if check.starts_with(b"#") {
            check = match check.iter().position(|&b| b == b'\n') {
                Some(nl) => &check[nl + 1..],
                None => &[],
            };
        }
        if bytes.first() == Some(&0x1b) || check.first() == Some(&0x1b) {
            return Err(denied("binary chunks are not available"));
        }
        Ok(bytes)
    }

    /// Resolves `require(name)`: `a.b` is `a/b.lua` or `a/b/init.lua`. Returns the source and
    /// its chunk name, or `None` when there is no such module. A name that is not a plain
    /// dotted identifier is an error, so `require("../x")` fails.
    pub fn module(&self, name: &[u8]) -> Result<Option<Module>, String> {
        let name = std::str::from_utf8(name).map_err(|_| "module name is not UTF-8".to_owned())?;
        let plain = !name.is_empty()
            && name.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            });
        if !plain {
            return Err(format!("invalid module name {name:?}"));
        }
        let base = name.replace('.', "/");
        for candidate in [format!("{base}.lua"), format!("{base}/init.lua")] {
            match self.read(Some(candidate.as_bytes())) {
                Ok(bytes) => return Ok(Some((bytes, format!("@{candidate}").into_bytes()))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(None)
    }
}
