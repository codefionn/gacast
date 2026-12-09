//! The recovery key and the sign-out password stay out of logs and out of
//! anything the adapter writes.

use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn log_lines_never_mention_keys_or_passwords() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        // A log call can span lines: join until the statement ends.
        let mut stmt = String::new();
        for line in text.lines() {
            if stmt.is_empty() && !line.contains("tracing::") {
                continue;
            }
            stmt.push_str(line);
            if line.trim_end().ends_with(';') {
                let low = stmt.to_lowercase();
                assert!(
                    !low.contains("recovery_key")
                        && !low.contains("password")
                        && !low.contains("key)"),
                    "{} logs a secret: {stmt}",
                    f.display()
                );
                stmt.clear();
            }
        }
    }
}

#[test]
fn recovery_keys_are_zeroizing_in_the_adapter() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/trust.rs"))
        .unwrap();
    assert!(src.contains("Zeroizing::new(enc.recovery().enable().await?)"));
    assert!(src.contains("r => Zeroizing::new(r?)"));
    assert!(src.contains("Zeroizing::new(client.encryption().recovery().reset_key().await?)"));
    assert!(src.contains("key: &Zeroizing<String>"));
    assert!(src.contains("password: &Zeroizing<String>"));
}
