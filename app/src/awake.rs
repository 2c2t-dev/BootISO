//! Keeps the computer from going to sleep while a key is being made. The screen may still turn off.
//! When the system refuses, the key is made all the same.

#[cfg(target_os = "linux")]
pub struct Awake(#[allow(dead_code)] Option<zbus::zvariant::OwnedFd>);

#[cfg(target_os = "linux")]
pub fn keep() -> Awake {
    let ask = || -> zbus::Result<zbus::zvariant::OwnedFd> {
        let manager = zbus::blocking::Proxy::new(
            &zbus::blocking::Connection::system()?,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )?;
        manager.call("Inhibit", &("sleep:idle", "BootISO", "A USB key is being made", "block"))
    };
    // Sleep is allowed again when this descriptor closes.
    Awake(ask().ok())
}

#[cfg(target_os = "macos")]
pub struct Awake(Option<std::process::Child>);

#[cfg(target_os = "macos")]
pub fn keep() -> Awake {
    let pid = std::process::id().to_string();
    Awake(std::process::Command::new("/usr/bin/caffeinate").args(["-i", "-w", &pid]).spawn().ok())
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The request belongs to the thread that makes it, so this must be dropped on the same one.
#[cfg(windows)]
pub struct Awake(std::marker::PhantomData<*const ()>);

#[cfg(windows)]
pub fn keep() -> Awake {
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
    Awake(std::marker::PhantomData)
}

#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}
