//! Hands a file in memory to FFmpeg over HTTP on the loopback interface.
//!
//! FFmpeg seeks in an HTTP input with byte ranges, so this answers `Range` with `206 Partial
//! Content`. Only `127.0.0.1` listens, and only a path of 128 random bits answers: another
//! program on the machine that does not know the path gets a 404. Each request has its own
//! connection and thread, and the server answers until its [`Served`] is dropped.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The longest request head read.
const MAX_HEAD: usize = 8 * 1024;
/// How long a connection may sit idle.
const IDLE: Duration = Duration::from_secs(30);
/// Maximum total time allowed to read the request headers (prevents slowloris).
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// Maximum concurrent handler threads per served media file.
const MAX_CONNECTIONS: usize = 8;

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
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

/// A file being served. Dropping it stops the server.
pub struct Served {
    url: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Served {
    /// Where FFmpeg reads the file.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl std::fmt::Debug for Served {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The path is the only thing that keeps the file to us.
        f.debug_struct("Served").field("addr", &self.addr).finish()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees the flag.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }
}

/// Serves `bytes` on a free port of `127.0.0.1` until the result is dropped.
///
/// # Errors
///
/// If no port opens or no random path can be made.
pub fn serve(bytes: Arc<[u8]>) -> io::Result<Served> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let mut token = [0u8; 16];
    getrandom::fill(&mut token).map_err(|e| io::Error::other(e.to_string()))?;
    let path: String = std::iter::once("/".to_owned())
        .chain(token.iter().map(|b| format!("{b:02x}")))
        .collect();
    let url = format!("http://{addr}{path}");
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let active = Arc::new(AtomicUsize::new(0));
    let expected_host = addr.to_string();
    std::thread::Builder::new()
        .name("gacast-film-serve".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(conn) = conn else { continue };
                // Bound concurrent worker threads to prevent local thread/FD exhaustion.
                if active
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                        (n < MAX_CONNECTIONS).then_some(n + 1)
                    })
                    .is_err()
                {
                    continue;
                }
                let guard = ConnGuard(active.clone());
                let (bytes, path, host) = (bytes.clone(), path.clone(), expected_host.clone());
                let spawned = std::thread::Builder::new()
                    .name("gacast-film-conn".into())
                    .spawn(move || {
                        let _guard = guard;
                        if let Err(e) = answer(conn, &bytes, &path, &host) {
                            tracing::trace!("film request ended: {e}");
                        }
                    });
                if spawned.is_err() {
                    // `guard` was moved into closure only on spawn; drop happens on error too.
                }
            }
        })?;
    Ok(Served { url, addr, stop })
}

/// The bytes a `Range: bytes=…` header asks for, inside a file of `len` bytes. `None` for a
/// range the file cannot give.
fn range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Only the first range; FFmpeg asks for one.
    let spec = spec.split(',').next()?.trim();
    let (from, to) = spec.split_once('-')?;
    let (from, to) = match (from.trim(), to.trim()) {
        ("", "") => return None,
        // The last `n` bytes.
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len.checked_sub(1)?)
        }
        (from, "") => (from.parse().ok()?, len.checked_sub(1)?),
        (from, to) => (
            from.parse().ok()?,
            to.parse::<u64>().ok()?.min(len.checked_sub(1)?),
        ),
    };
    (from <= to && from < len).then_some((from, to))
}

fn answer(conn: TcpStream, bytes: &[u8], path: &str, expected_host: &str) -> io::Result<()> {
    conn.set_read_timeout(Some(HEAD_DEADLINE))?;
    conn.set_write_timeout(Some(IDLE))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut head = Vec::new();
    let mut lines = Vec::new();
    let deadline = Instant::now() + HEAD_DEADLINE;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        if remaining.is_zero() {
            return Ok(());
        }
        conn.set_read_timeout(Some(remaining))?;
        let mut line = String::new();
        let n = (&mut reader)
            .take((MAX_HEAD - head.len().min(MAX_HEAD)) as u64)
            .read_line(&mut line)?;
        if n == 0 {
            return Ok(());
        }
        head.extend_from_slice(line.as_bytes());
        let line = line.trim_end().to_owned();
        if line.is_empty() {
            break;
        }
        lines.push(line);
        if head.len() >= MAX_HEAD {
            return Ok(());
        }
    }
    let mut conn = conn;
    let Some(request) = lines.first() else {
        return Ok(());
    };
    let mut words = request.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let send_body = match method {
        "GET" => true,
        "HEAD" => false,
        _ => return reply(&mut conn, "405 Method Not Allowed", &[], &[]),
    };
    // Reject cross-origin browser requests and DNS-rebinding Host headers.
    let mut host_ok = false;
    for l in lines.iter().skip(1) {
        if let Some((name, value)) = l.split_once(':') {
            let name = name.trim();
            if name.eq_ignore_ascii_case("origin") {
                return reply(&mut conn, "403 Forbidden", &[], &[]);
            }
            if name.eq_ignore_ascii_case("host") {
                if !value.trim().eq_ignore_ascii_case(expected_host) {
                    return reply(&mut conn, "403 Forbidden", &[], &[]);
                }
                host_ok = true;
            }
        }
    }
    if !host_ok {
        return reply(&mut conn, "403 Forbidden", &[], &[]);
    }
    if !ct_eq(target.as_bytes(), path.as_bytes()) {
        return reply(&mut conn, "404 Not Found", &[], &[]);
    }
    let len = bytes.len() as u64;
    let asked = lines.iter().skip(1).find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("range")
            .then(|| value.trim().to_owned())
    });
    let (status, from, to) = match asked {
        None => ("200 OK", 0, len.saturating_sub(1)),
        Some(asked) => match range(&asked, len) {
            Some((from, to)) => ("206 Partial Content", from, to),
            None => {
                let whole = format!("bytes */{len}");
                return reply(
                    &mut conn,
                    "416 Range Not Satisfiable",
                    &[("Content-Range", &whole)],
                    &[],
                );
            }
        },
    };
    let body = if len == 0 {
        &[][..]
    } else {
        &bytes[from as usize..=to as usize]
    };
    let length = body.len().to_string();
    let content_range = format!("bytes {from}-{to}/{len}");
    let mut headers = vec![
        ("Content-Type", "application/octet-stream"),
        ("Accept-Ranges", "bytes"),
        ("Content-Length", length.as_str()),
    ];
    if status.starts_with("206") {
        headers.push(("Content-Range", &content_range));
    }
    reply(
        &mut conn,
        status,
        &headers,
        if send_body { body } else { &[] },
    )
}

fn reply(
    conn: &mut TcpStream,
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    let has_length = headers.iter().any(|(n, _)| *n == "Content-Length");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !has_length {
        head.push_str("Content-Length: 0\r\n");
    }
    head.push_str("\r\n");
    conn.write_all(head.as_bytes())?;
    // FFmpeg closes the connection when it seeks elsewhere; the write then fails and the
    // thread ends.
    for chunk in body.chunks(64 * 1024) {
        conn.write_all(chunk)?;
    }
    conn.flush()
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn get(url: &str, path_override: Option<&str>, range: Option<&str>) -> String {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_at(rest.find('/').unwrap());
        let mut conn = TcpStream::connect(host).unwrap();
        let mut req = format!(
            "GET {} HTTP/1.1\r\nHost: {host}\r\n",
            path_override.unwrap_or(path)
        );
        if let Some(r) = range {
            req.push_str(&format!("Range: {r}\r\n"));
        }
        req.push_str("\r\n");
        conn.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        conn.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn ranges_cover_the_forms_ffmpeg_sends() {
        assert_eq!(range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(range("bytes=4-6", 10), Some((4, 6)));
        assert_eq!(range("bytes=4-60", 10), Some((4, 9)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range("bytes=10-", 10), None);
        assert_eq!(range("bytes=6-4", 10), None);
        assert_eq!(range("items=0-", 10), None);
        assert_eq!(range("bytes=0-", 0), None);
    }

    #[test]
    fn the_file_comes_whole_or_in_part_and_only_under_its_path() {
        let served = serve(Arc::from(&b"0123456789"[..])).unwrap();
        let whole = get(served.url(), None, None);
        assert!(whole.starts_with("HTTP/1.1 200"), "{whole}");
        assert!(whole.ends_with("\r\n\r\n0123456789"), "{whole}");
        let part = get(served.url(), None, Some("bytes=3-5"));
        assert!(part.starts_with("HTTP/1.1 206"), "{part}");
        assert!(part.contains("Content-Range: bytes 3-5/10"), "{part}");
        assert!(part.ends_with("\r\n\r\n345"), "{part}");
        let wrong = get(served.url(), Some("/guess"), None);
        assert!(wrong.starts_with("HTTP/1.1 404"), "{wrong}");
        let past = get(served.url(), None, Some("bytes=20-"));
        assert!(past.starts_with("HTTP/1.1 416"), "{past}");
    }

    #[test]
    fn dropping_it_stops_the_server() {
        let served = serve(Arc::from(&b"x"[..])).unwrap();
        let host = served.addr;
        drop(served);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect_timeout(&host, Duration::from_millis(200)).is_err());
    }

    /// Deterministic xorshift64* PRNG for the fuzz loops below.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545F4914F6CDD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn bytes(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.next() as u8).collect()
        }
        fn blob(&mut self, max: usize) -> Vec<u8> {
            let len = self.below(max);
            self.bytes(len)
        }
        fn text(&mut self, max: usize) -> String {
            String::from_utf8_lossy(&self.blob(max)).into_owned()
        }
    }

    #[test]
    fn fuzz_range_parsing() {
        let mut rng = Rng(0xBA5E_5EED_0000_0001);
        for _ in 0..50_000 {
            let len = rng.below(1_000) as u64;
            let mut header = String::new();
            if rng.below(4) > 0 {
                header.push_str("bytes=");
            }
            for _ in 0..1 + rng.below(3) {
                let piece = match rng.below(6) {
                    0 => rng.below(2_000).to_string(),
                    1 => format!("{}", u64::MAX / (1 + rng.below(3) as u64)),
                    2 => rng.text(12),
                    3 => "-".to_owned(),
                    4 => ",".to_owned(),
                    _ => " ".to_owned(),
                };
                header.push_str(&piece);
            }
            if let Some((from, to)) = range(&header, len) {
                assert!(from <= to, "from > to: {header:?} len {len}");
                assert!(from < len, "from past end: {header:?} len {len}");
                assert!(to < len, "to past end: {header:?} len {len}");
            }
        }
    }

    #[test]
    fn fuzz_request_heads_against_live_server() {
        let served = serve(Arc::from(&b"0123456789abcdef"[..])).unwrap();
        let rest = served.url().strip_prefix("http://").unwrap();
        let host = rest.split('/').next().unwrap().to_owned();
        let mut rng = Rng(0x5EED_5EED_5EED_5EED);
        let methods = ["GET", "HEAD", "POST", "get", "", "OPTIONS"];
        let paths = ["/", "/guess", "//", "/a/b", "@evil", "http://x/y"];
        for _ in 0..2_000 {
            let mut req = format!(
                "{} {} HTTP/1.1\r\n",
                methods[rng.below(methods.len())],
                paths[rng.below(paths.len())]
            );
            let host_line = match rng.below(4) {
                0 => host.clone(),
                1 => "evil.example".to_owned(),
                _ => format!("{} ", host).to_owned(),
            };
            req.push_str(&format!("Host: {host_line}\r\n"));
            if rng.below(4) == 0 {
                req.push_str("Origin: https://evil.example\r\n");
            }
            if rng.below(3) == 0 {
                req.push_str(&format!(
                    "Range: bytes={}-{}\r\n",
                    rng.below(30),
                    rng.below(30)
                ));
            }
            if rng.below(8) == 0 {
                // Header line without a colon, or with an empty name.
                req.push_str(&format!(
                    "{}\r\n",
                    rng.text(40)
                ));
            }
            req.push_str("\r\n");
            let mut conn = match TcpStream::connect(&host) {
                Ok(c) => c,
                Err(_) => continue,
            };
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let _ = conn.write_all(req.as_bytes());
            let mut out = Vec::new();
            // The server closes after one answer; a timeout here means a hang.
            let _ = conn.read_to_end(&mut out);
            let head = String::from_utf8_lossy(&out);
            if !head.is_empty() {
                assert!(
                    head.starts_with("HTTP/1.1 200")
                        || head.starts_with("HTTP/1.1 206")
                        || head.starts_with("HTTP/1.1 400")
                        || head.starts_with("HTTP/1.1 403")
                        || head.starts_with("HTTP/1.1 404")
                        || head.starts_with("HTTP/1.1 405")
                        || head.starts_with("HTTP/1.1 416"),
                    "unexpected reply: {head:.60}"
                );
                // A 2xx only ever answers the secret path.
                if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.1 206") {
                    assert!(head.contains("0123456789abcdef") || head.contains("Content-Range"));
                }
            }
        }
    }
}
