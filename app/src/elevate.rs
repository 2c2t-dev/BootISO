//! Windows only lets an administrator write to a drive. The window keeps its normal rights:
//! a second copy of the application, allowed by the user, writes the key and nothing else.
//! Both talk through a pipe: one job goes in, progress comes out. Closing the pipe stops the copy.

use crate::job::{self, Failure, Job, Outcome, Progress};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

#[derive(Serialize, Deserialize)]
enum Message {
    Progress(Progress),
    End(Outcome),
}

fn other(e: impl ToString) -> Failure {
    Failure::Other { detail: e.to_string() }
}

/// In the window: asks for the rights, sends the job, passes the progress on.
pub fn run(job: &Job, cancel: &AtomicBool, progress: &mut impl FnMut(Progress)) -> Outcome {
    progress(Progress { step: job::Step::Open, done: 0, total: 0 });
    let name = format!(r"\\.\pipe\bootiso-{}-{:x}", std::process::id(), std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos()));
    // SAFETY: the name lives through the call, and the handle becomes ours alone.
    let pipe = unsafe {
        let handle = CreateNamedPipeW(
            &HSTRING::from(&name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            1 << 16,
            1 << 16,
            0,
            None,
        );
        if handle.is_invalid() {
            return Err(other(windows::core::Error::from_thread()));
        }
        File::from(OwnedHandle::from_raw_handle(handle.0))
    };
    let writer = start(&name)?;

    let (send, receive) = channel();
    let job = serde_json::to_string(job).map_err(other)?;
    let process = HANDLE(writer.as_raw_handle());
    // SAFETY: the process handle is open.
    let expected = unsafe { GetProcessId(process) };
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut client = 0;
        // SAFETY: the pipe is open for as long as `pipe` lives.
        unsafe {
            let handle = HANDLE(pipe.as_raw_handle());
            // An error here also means "already connected": the check below decides.
            let _ = ConnectNamedPipe(handle, None);
            if GetNamedPipeClientProcessId(handle, &mut client).is_err() || client != expected {
                return;
            }
        }
        if writeln!(pipe, "{job}").is_err() {
            return;
        }
        for line in BufReader::new(pipe).lines() {
            let Some(message) = line.ok().and_then(|l| serde_json::from_str::<Message>(&l).ok()) else { return };
            // Nobody listens any more after "Stop": leaving closes the pipe, which stops the copy.
            if send.send(message).is_err() {
                return;
            }
        }
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(Message::Progress(p)) => progress(p),
            Ok(Message::End(outcome)) => return outcome,
            // SAFETY: the process handle is open.
            Err(RecvTimeoutError::Timeout) if unsafe { WaitForSingleObject(process, 0) } != WAIT_OBJECT_0 => {}
            Err(RecvTimeoutError::Timeout) => {
                // It has ended: its last words may still be on the way.
                return match receive.recv_timeout(Duration::from_secs(1)) {
                    Ok(Message::End(outcome)) => outcome,
                    _ => Err(other("the writer stopped")),
                };
            }
            Err(RecvTimeoutError::Disconnected) => return Err(other("the writer stopped")),
        }
    }
}

fn start(pipe: &str) -> Result<OwnedHandle, Failure> {
    let exe = HSTRING::from(std::env::current_exe().map_err(other)?.as_os_str());
    let arguments = HSTRING::from(format!("--writer {pipe}"));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: every string lives until the end of this function.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| if e.code() == ERROR_CANCELLED.to_hresult() { Failure::Denied } else { other(e) })?;
        Ok(OwnedHandle::from_raw_handle(info.hProcess.0))
    }
}

/// In the elevated copy: one job, then the end.
pub fn writer(pipe: &str) -> i32 {
    if !pipe.starts_with(r"\\.\pipe\bootiso-") {
        return 2;
    }
    let Ok(pipe) = OpenOptions::new().read(true).write(true).open(pipe) else { return 2 };
    let mut line = String::new();
    if BufReader::new(&pipe).read_line(&mut line).is_err() {
        return 2;
    }
    let Ok(job) = serde_json::from_str::<Job>(&line) else { return 2 };
    let stop = Arc::new(AtomicBool::new(false));
    let say = |message: &Message| {
        let mut text = serde_json::to_string(message).expect("plain data");
        text.push('\n');
        if (&pipe).write_all(text.as_bytes()).is_err() {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let mut last = None;
    let outcome = job::run(&job, &stop, |p| {
        let now = std::time::Instant::now();
        if last.is_none_or(|(step, at)| step != p.step || now.duration_since(at) > Duration::from_millis(100)) || p.done == p.total {
            last = Some((p.step, now));
            say(&Message::Progress(p));
        }
    });
    let code = outcome.is_err() as i32;
    say(&Message::End(outcome));
    code
}
