//! Fetches an ISO, tries the next server when one fails, and picks up where it stopped.

use crate::job::{Failure, Progress, Step};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// A server that sends nothing for this long is given up.
const SILENCE: Duration = Duration::from_secs(30);

/// Connections opened at once, each reading one block in eight. At most a block and a half waits in memory for each.
const CONNECTIONS: u64 = 8;
const BLOCK: u64 = 8 << 20;
const CHUNK: usize = 256 << 10;
/// A connection is replaced after this long, sooner than `SILENCE`: a dead one goes unnoticed.
const RENEW: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

fn network(e: impl ToString) -> Failure {
    Failure::Network { detail: e.to_string() }
}
fn local(e: std::io::Error) -> Failure {
    Failure::Other { detail: e.to_string() }
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(SILENCE))
        .user_agent(concat!("BootISO/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The file name in an address, if it is a safe one.
fn name_in(address: &str) -> Option<String> {
    let path = address.split(['?', '#']).next()?;
    let name: String = path.rsplit('/').next()?.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.+".contains(*c)).collect();
    let lower = name.to_ascii_lowercase();
    (!name.starts_with('.') && (lower.ends_with(".iso") || lower.ends_with(".img"))).then_some(name)
}

pub fn fetch(
    urls: &[String],
    sha256: Option<&str>,
    fallback_name: &str,
    folder: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<PathBuf, Failure> {
    let mut last = network("no address");
    for url in urls {
        match one(url, sha256, fallback_name, folder, cancel, &mut progress) {
            Err(e @ Failure::Network { .. }) => last = e,
            // A damaged copy on one server says nothing about the others.
            Err(e @ Failure::BadImage { .. }) => last = e,
            other => return other,
        }
    }
    Err(last)
}

fn one(
    url: &str,
    sha256: Option<&str>,
    fallback_name: &str,
    folder: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(Progress),
) -> Result<PathBuf, Failure> {
    let agent = agent();
    let first = agent.get(url).call().map_err(network)?;
    let address = ureq::ResponseExt::get_uri(&first).to_string();
    let name = name_in(&address).unwrap_or_else(|| fallback_name.to_string());
    let total = first.body().content_length().ok_or_else(|| network("unknown size"))?;
    let target = folder.join(&name);
    let part = folder.join(format!("{name}.part"));
    fs::create_dir_all(folder).map_err(local)?;

    // Already there, from another time.
    if fs::metadata(&target).is_ok_and(|m| m.len() == total) {
        match sha256 {
            None => return Ok(target),
            Some(sum) if hash(&target, total, cancel, progress)?.1 == sum => return Ok(target),
            Some(_) => {}
        }
    }

    let mut have = fs::metadata(&part).map_or(0, |m| m.len());
    if have > total {
        have = 0;
    }
    let ranges = first.headers().get("accept-ranges").is_some_and(|v| v == "bytes");
    let receive = if several(&address) && ranges && total - have > BLOCK {
        drop(first);
        read_blocks(&agent, &address, have, total)
    } else {
        let mut response = first;
        if have > 0 {
            let next = agent.get(&address).header("Range", format!("bytes={have}-")).call().map_err(network)?;
            if next.status() == 206 {
                response = next;
            } else {
                have = 0;
            }
        }
        read_all(response)
    };
    let mut hasher = if have > 0 { hash(&part, have, cancel, progress)?.0 } else { Sha256::new() };
    let mut file = OpenOptions::new().create(true).write(true).truncate(have == 0).append(have > 0).open(&part);
    if file.is_err() {
        file = OpenOptions::new().create(true).append(true).open(&part);
    }
    let mut file = file.map_err(local)?;

    let mut done = have;
    let mut heard = Instant::now();
    progress(Progress { step: Step::Download, done, total });
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let chunk = match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(chunk) => chunk.map_err(network)?,
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => continue,
            Err(_) => return Err(network("the server stopped answering")),
        };
        if chunk.is_empty() || done + chunk.len() as u64 > total {
            return Err(network("the server closed the connection"));
        }
        heard = Instant::now();
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(local)?;
        done += chunk.len() as u64;
        progress(Progress { step: Step::Download, done, total });
    }
    drop(file);
    let sum = format!("{:x}", hasher.finalize());
    if sha256.is_some_and(|expected| !expected.eq_ignore_ascii_case(&sum)) {
        let _ = fs::remove_file(&part);
        return Err(Failure::BadImage { detail: "checksum".into() });
    }
    fs::rename(&part, &target).map_err(local)?;
    Ok(target)
}

/// Whether to open several connections. Microsoft sends a file nobody asked for lately at about 15 MB/s per
/// connection, whatever the line. The other servers are lent by volunteers: one connection each.
fn several(address: &str) -> bool {
    let host = address.split("://").nth(1).and_then(|rest| rest.split(['/', ':', '?']).next());
    host.is_some_and(|h| h.to_ascii_lowercase().ends_with(".microsoft.com"))
}

type Chunks = Receiver<io::Result<Vec<u8>>>;

/// Fills a chunk, or as much of it as comes. An error is given with what was read before it.
fn read_chunk(body: &mut impl Read, size: usize) -> (Vec<u8>, io::Result<()>) {
    let mut chunk = vec![0u8; size];
    let mut filled = 0;
    let result = loop {
        match body.read(&mut chunk[filled..]) {
            Ok(0) => break Ok(()),
            Ok(n) => filled += n,
            Err(e) => break Err(e),
        }
        if filled == size {
            break Ok(());
        }
    };
    chunk.truncate(filled);
    (chunk, result)
}

/// Reads in another thread, so that a silent server neither blocks "Stop" nor lasts for ever.
fn read_all(response: ureq::http::Response<ureq::Body>) -> Chunks {
    let (send, receive) = sync_channel(8);
    std::thread::spawn(move || {
        let mut body = response.into_body().into_reader();
        loop {
            let (chunk, result) = read_chunk(&mut body, 1 << 20);
            let end = chunk.is_empty() || result.is_err();
            if send.send(result.map(|_| chunk)).is_err() || end {
                return;
            }
        }
    });
    receive
}

/// Reads from several connections, and gives the chunks in the order of the file: what is written is always its
/// beginning, so that a stopped download goes on like any other.
fn read_blocks(agent: &ureq::Agent, address: &str, from: u64, total: u64) -> Chunks {
    let readers: Vec<Chunks> = (0..CONNECTIONS)
        .map(|first| {
            let (send, receive) = sync_channel((BLOCK as usize / CHUNK) * 3 / 2);
            let (agent, address) = (agent.clone(), address.to_string());
            std::thread::spawn(move || {
                let mut start = from + first * BLOCK;
                while start < total && read_block(&agent, &address, start, total.min(start + BLOCK), &send) {
                    start += CONNECTIONS * BLOCK;
                }
            });
            receive
        })
        .collect();

    let (send, receive) = sync_channel(0);
    std::thread::spawn(move || {
        let mut at = from;
        while at < total {
            let block = (at - from) / BLOCK;
            let Ok(chunk) = readers[(block % CONNECTIONS) as usize].recv() else { return };
            let length = chunk.as_ref().map_or(0, |c| c.len() as u64);
            if send.send(chunk).is_err() || length == 0 {
                return;
            }
            at += length;
        }
    });
    receive
}

/// Sends one block, asking again for what is missing when the connection breaks. False when there is no going on.
fn read_block(agent: &ureq::Agent, address: &str, mut at: u64, end: u64, send: &SyncSender<io::Result<Vec<u8>>>) -> bool {
    let mut failures = 0;
    while at < end {
        let start = at;
        let asked = agent.get(address).config().timeout_recv_body(Some(RENEW)).build();
        let error = match asked.header("Range", format!("bytes={at}-{}", end - 1)).call() {
            Ok(response) if response.status() == 206 && response.body().content_length() == Some(end - at) => {
                let mut body = response.into_body().into_reader();
                loop {
                    let (chunk, result) = read_chunk(&mut body, CHUNK.min((end - at) as usize));
                    at += chunk.len() as u64;
                    let empty = chunk.is_empty();
                    if !empty && send.send(Ok(chunk)).is_err() {
                        return false;
                    }
                    match result {
                        Err(e) => break e.to_string(),
                        Ok(()) if at == end => return true,
                        Ok(()) if empty => break "the server closed the connection".into(),
                        Ok(()) => {}
                    }
                }
            }
            Ok(response) => format!("unexpected answer {}", response.status()),
            Err(e) => e.to_string(),
        };
        failures = if at > start { 0 } else { failures + 1 };
        if failures == 3 {
            let _ = send.send(Err(io::Error::other(error)));
            return false;
        }
    }
    true
}

/// Hash of the first `len` bytes: to go on with, and as text.
fn hash(path: &Path, len: u64, cancel: &AtomicBool, progress: &mut impl FnMut(Progress)) -> Result<(Sha256, String), Failure> {
    let mut file = File::open(path).map_err(local)?.take(len);
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; 4 << 20];
    let mut done = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let n = file.read(&mut chunk).map_err(local)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
        done += n as u64;
        progress(Progress { step: Step::Download, done, total: len });
    }
    let sum = format!("{:x}", hasher.clone().finalize());
    Ok((hasher, sum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn names_are_safe() {
        assert_eq!(name_in("https://a.test/x/Win11%20fr.iso?t=1/2").as_deref(), Some("Win1120fr.iso"));
        assert_eq!(name_in("https://a.test/..iso"), None);
        assert_eq!(name_in("https://a.test/download"), None);
        assert_eq!(name_in("https://a.test/a/..%2F..%2Fx.iso").as_deref(), None);
    }

    #[test]
    fn only_microsoft_gets_several_connections() {
        assert!(several("https://software-static.download.prss.microsoft.com/x/a.iso"));
        assert!(several("http://care.dlservice.microsoft.com/a.iso"));
        assert!(!several("https://cdimage.debian.org/microsoft.com/a.iso"));
        assert!(!several("https://notmicrosoft.com/a.iso"));
        assert!(!several("https://a.test/?x=.microsoft.com"));
    }

    /// What a byte of the file is, from its place: a block out of order would show.
    fn byte(at: u64) -> u8 {
        (at.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8
    }

    /// Serves `total` bytes. One answer in three stops half-way, one in five freezes there, and everything after `dead` requests is refused.
    fn server(total: u64, dead: usize) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/a.iso", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let asked = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let n = asked.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                    let range = lines
                        .take_while(|l| !l.is_empty())
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(String::from));
                    if n >= dead {
                        let _ = stream.write_all(b"HTTP/1.1 503 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let range = range.expect("a range");
                    let (from, to) = range.split_once('-').unwrap();
                    let (from, to): (u64, u64) = (from.parse().unwrap(), to.parse().unwrap());
                    let length = to + 1 - from;
                    let _ = write!(stream, "HTTP/1.1 206 Partial\r\nContent-Length: {length}\r\nContent-Range: bytes {from}-{to}/{total}\r\nConnection: close\r\n\r\n");
                    let sent = if n % 3 == 1 || n % 5 == 2 { length / 2 } else { length };
                    let body: Vec<u8> = (from..from + sent).map(byte).collect();
                    let _ = stream.write_all(&body);
                    if n % 5 == 2 {
                        std::thread::sleep(Duration::from_secs(60));
                    }
                });
            }
        });
        (address, count)
    }

    #[test]
    fn blocks_come_in_order_even_when_connections_break() {
        let (from, total) = (12_345, 20 * BLOCK + 678);
        let (address, count) = server(total, usize::MAX);
        let mut at = from;
        for chunk in read_blocks(&agent(), &address, from, total) {
            for b in chunk.unwrap() {
                assert!(b == byte(at), "wrong byte at {at}");
                at += 1;
            }
        }
        assert_eq!(at, total);
        assert!(count.load(Ordering::SeqCst) > 20);
    }

    #[test]
    fn a_server_that_refuses_is_given_up() {
        let (address, _) = server(20 * BLOCK, 2);
        let last = read_blocks(&agent(), &address, 0, 20 * BLOCK).into_iter().last().unwrap();
        assert!(last.is_err());
    }
}
