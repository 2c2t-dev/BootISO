//! Fetches an ISO, tries the next server when one fails, and picks up where it stopped.

use crate::job::{Failure, Progress, Step};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// A server that sends nothing for this long is given up.
const SILENCE: Duration = Duration::from_secs(30);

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
    let mut response = first;
    if have > 0 {
        let next = agent.get(&address).header("Range", format!("bytes={have}-")).call().map_err(network)?;
        if next.status() == 206 {
            response = next;
        } else {
            have = 0;
        }
    }
    let mut hasher = if have > 0 { hash(&part, have, cancel, progress)?.0 } else { Sha256::new() };
    let mut file = OpenOptions::new().create(true).write(true).truncate(have == 0).append(have > 0).open(&part);
    if file.is_err() {
        file = OpenOptions::new().create(true).append(true).open(&part);
    }
    let mut file = file.map_err(local)?;

    // Read in another thread, so that a silent server neither blocks "Stop" nor lasts for ever.
    let (send, receive) = sync_channel::<std::io::Result<Vec<u8>>>(8);
    std::thread::spawn(move || {
        let mut body = response.into_body().into_reader();
        loop {
            let mut chunk = vec![0u8; 1 << 20];
            let mut filled = 0;
            let result = loop {
                match body.read(&mut chunk[filled..]) {
                    Ok(0) => break Ok(()),
                    Ok(n) => filled += n,
                    Err(e) => break Err(e),
                }
                if filled == chunk.len() {
                    break Ok(());
                }
            };
            chunk.truncate(filled);
            let end = filled == 0;
            if send.send(result.map(|_| chunk)).is_err() || end {
                return;
            }
        }
    });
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
    use super::name_in;

    #[test]
    fn names_are_safe() {
        assert_eq!(name_in("https://a.test/x/Win11%20fr.iso?t=1/2").as_deref(), Some("Win1120fr.iso"));
        assert_eq!(name_in("https://a.test/..iso"), None);
        assert_eq!(name_in("https://a.test/download"), None);
        assert_eq!(name_in("https://a.test/a/..%2F..%2Fx.iso").as_deref(), None);
    }
}
