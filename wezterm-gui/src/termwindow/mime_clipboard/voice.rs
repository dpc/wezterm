//! One local, foreground recording gesture per GUI process.
use super::*;
use promise::{Future, Promise};
use std::time::Duration;
use window::clipboard::ClipboardData;
#[cfg(target_os = "linux")]
use window::clipboard_files::FILE_BUNDLE_MIME;

// The slot holds a unique finish flag until the Recording lease is dropped.
static ACTIVE: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

fn notify(message: &str) {
    wezterm_toast_notification::ToastNotification {
        title: "WezTerm voice note".into(),
        message: message.into(),
        url: None,
        timeout: Some(Duration::from_secs(3)),
    }
    .show();
}

/// Holds exclusive access through GUI admission, including while the
/// recorder result is queued. A second shortcut asks the helper to finish.
pub(super) struct Recording {
    /// The recording got a grant; the application may still decline it.
    pub(super) offered: bool,
}

impl Drop for Recording {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().take();
        notify(if self.offered {
            "Voice note offered"
        } else {
            "Voice note unavailable or discarded"
        });
    }
}

impl TermWindow {
    /// Start recording in the focused pane or finish the active recording.
    pub(in crate::termwindow) fn record_voice(&self, pane: &Arc<dyn Pane>) {
        {
            let mut active = ACTIVE.lock().unwrap();
            if let Some(finish) = active.as_ref() {
                finish.store(true, Ordering::Release);
                return;
            }
            *active = Some(Arc::new(AtomicBool::new(false)));
        }
        let recording = Recording { offered: false };
        if self.config.enable_osc5522_file_paste {
            if let Some(handler) = self.mime_clipboards.get(&pane.pane_id()) {
                handler.paste(self, Clipboard::Clipboard, Some(recording));
            }
        }
    }
}

impl Recording {
    #[cfg(not(target_os = "linux"))]
    /// Start acquisition bound to the original gesture generation.
    pub(super) fn start(
        &self,
        _: usize,
        _: Arc<AtomicU64>,
        _: u64,
    ) -> Future<Arc<dyn ClipboardOffer>> {
        Future::err(ClipboardError::Unsupported.into())
    }

    #[cfg(target_os = "linux")]
    /// Start acquisition bound to the original gesture generation.
    pub(super) fn start(
        &self,
        limit: usize,
        generation: Arc<AtomicU64>,
        epoch: u64,
    ) -> Future<Arc<dyn ClipboardOffer>> {
        let mut promise = Promise::new();
        let result = promise.get_future().unwrap();
        let deadline = Instant::now() + Duration::from_secs(65);
        let finish = Arc::downgrade(ACTIVE.lock().unwrap().as_ref().unwrap());
        let worker = std::thread::Builder::new()
            .name("voice-note".into())
            .spawn(move || {
                let command =
                    std::process::Command::new("/run/current-system/sw/bin/wezterm-record-voice");
                promise.result(capture(
                    command,
                    limit,
                    deadline,
                    || generation.load(Ordering::Acquire) == epoch && finish.strong_count() != 0,
                    || {
                        finish
                            .upgrade()
                            .is_some_and(|request| request.load(Ordering::Acquire))
                    },
                ));
            });
        if let Err(err) = worker {
            return Future::err(err.into());
        }
        notify("Recording… Press again to finish");
        result
    }
}

#[cfg(target_os = "linux")]
struct VoiceOffer {
    /// Only the private file format is available.
    types: [String; 1],
    /// Exact framed bytes, shared with the admitted read.
    bundle: Arc<Vec<u8>>,
}

#[cfg(target_os = "linux")]
impl ClipboardOffer for VoiceOffer {
    fn mime_types(&self) -> &[String] {
        &self.types
    }

    fn valid(&self) -> bool {
        // No desktop owner. The session checks the gesture epoch separately.
        true
    }

    fn validity_check(&self) -> Option<Arc<dyn Fn() -> bool + Send + Sync>> {
        // Inventory replies must not retain the recording.
        Some(Arc::new(|| true))
    }

    fn read(
        &self,
        types: Vec<String>,
        limit: usize,
        valid: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Future<ClipboardData> {
        if !valid() {
            return Future::err(ClipboardError::Stale.into());
        }
        let mut data = ClipboardData::new();
        if types.iter().any(|t| t == FILE_BUNDLE_MIME) {
            if self.bundle.len() > limit {
                return Future::err(ClipboardError::Limit.into());
            }
            data.insert(FILE_BUNDLE_MIME.into(), self.bundle.clone());
        }
        Future::ok(data)
    }
}

#[cfg(target_os = "linux")]
fn capture(
    mut command: std::process::Command,
    limit: usize,
    deadline: Instant,
    valid: impl Fn() -> bool,
    finish_requested: impl Fn() -> bool,
) -> anyhow::Result<Arc<dyn ClipboardOffer>> {
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use window::clipboard_files::FILE_BUNDLE_LIMIT;

    const NAME: &[u8] = b"voice.ogg";
    const MIME: &[u8] = b"audio/ogg";
    const MAX_BODY: usize = 8 * 1024 * 1024;
    let mut bundle = b"TAUFILES\0".to_vec();
    bundle.extend(1u32.to_be_bytes());
    bundle.extend((NAME.len() as u16).to_be_bytes());
    bundle.extend((MIME.len() as u16).to_be_bytes());
    let length = bundle.len();
    bundle.extend(0u64.to_be_bytes());
    bundle.extend(NAME);
    bundle.extend(MIME);
    let header = bundle.len();
    let limit = limit.min(FILE_BUNDLE_LIMIT).min(header + MAX_BODY);
    anyhow::ensure!(limit > header, ClipboardError::Limit);
    let check = || {
        anyhow::ensure!(valid() && Instant::now() < deadline, ClipboardError::Stale);
        Ok::<_, anyhow::Error>(())
    };
    check()?;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    // Keep the leader unreaped until stdout EOF (even if a descendant
    // holds the pipe). This pins the process group ID for cancellation.
    let pid = child.id() as libc::pid_t;
    let result = (|| {
        let mut pipe = filedescriptor::FileDescriptor::new(child.stdout.take().unwrap());
        pipe.set_non_blocking(true)?;
        let mut buf = [0; 8192];
        let mut eof = false;
        let mut stdin = child.stdin.take();
        loop {
            check()?;
            if let Some(mut input) = stdin.take_if(|_| finish_requested()) {
                // Only this worker writes to the pipe, and only this one byte.
                // Auto-finish may have closed the read end already.
                if let Err(err) = input.write_all(b"F") {
                    if err.kind() != ErrorKind::BrokenPipe {
                        return Err(err.into());
                    }
                }
            }
            if eof {
                // Observe exit without releasing the group ID: descendants
                // may have redirected stdout and outlived the helper.
                // SAFETY: info is initialized and writable. WEXITED returns
                // child status (or zero si_pid when nothing has exited).
                unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    if libc::waitid(
                        libc::P_PID,
                        pid as libc::id_t,
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    ) == -1
                    {
                        let err = std::io::Error::last_os_error();
                        if err.kind() != ErrorKind::Interrupted {
                            return Err(err.into());
                        }
                    } else if info.si_pid() == pid {
                        return Ok::<_, anyhow::Error>(());
                    }
                }
            } else {
                match pipe.read(&mut buf) {
                    Ok(0) => eof = true,
                    Ok(n) => {
                        anyhow::ensure!(n <= limit - bundle.len(), ClipboardError::Limit);
                        bundle.extend_from_slice(&buf[..n]);
                        continue;
                    }
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == ErrorKind::WouldBlock => (),
                    Err(err) => return Err(err.into()),
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })();
    // Sweep the group on every exit, including a successful recording.
    // SAFETY: process_group(0) makes this unreaped child the group leader.
    unsafe {
        libc::killpg(pid, libc::SIGKILL);
    }
    let status = child.wait();
    result?;
    anyhow::ensure!(
        status?.success() && bundle.len() > header,
        ClipboardError::Temporary
    );
    check()?;
    let size = (bundle.len() - header) as u64;
    bundle[length..length + 8].copy_from_slice(&size.to_be_bytes());
    Ok(Arc::new(VoiceOffer {
        types: [FILE_BUNDLE_MIME.into()],
        bundle: Arc::new(bundle.into_boxed_slice().into_vec()),
    }))
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
