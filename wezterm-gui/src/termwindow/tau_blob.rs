use anyhow::{ensure, Context};
use std::path::Path;
use std::process::{Command, Stdio};

/// Prefix used for local Tau blob hyperlinks.
pub(super) const SCHEME_PREFIX: &str = "tau-blob:";

/// Run the helper and viewer off the GUI thread for a clicked blob link.
pub(super) fn open(uri: String, viewer: &[String]) {
    if viewer.is_empty() {
        return;
    }
    let viewer = viewer.to_vec();
    if let Err(err) = std::thread::Builder::new()
        .name("tau-blob".into())
        .spawn(move || {
            if let Err(err) = download_and_view(Command::new("tau"), &uri, &viewer) {
                log::error!("opening Tau blob: {err:#}");
            }
        })
    {
        log::error!("starting Tau blob worker: {err}");
    }
}

fn download_and_view(mut tau: Command, uri: &str, viewer: &[String]) -> anyhow::Result<()> {
    let key = uri
        .strip_prefix(SCHEME_PREFIX)
        .context("missing Tau blob scheme")?;
    ensure!(
        key.len() == 24 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "invalid Tau blob key"
    );
    let (program, args) = viewer.split_first().context("no Tau blob viewer")?;
    ensure!(!program.is_empty(), "empty Tau blob viewer program");

    // The helper reports one absolute path and a trailing LF on success,
    // or exits nonzero with a diagnostic on stderr.
    let output = tau
        .args(["blob", "download", uri])
        .stdin(Stdio::null())
        .output()
        .context("running tau blob download")?;
    ensure!(
        output.status.success(),
        "tau blob download exited with {}: {:?}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
            .trim_end()
            .replace(key, "[redacted]")
    );
    let path = output
        .stdout
        .strip_suffix(b"\n")
        .filter(|path| !path.iter().any(|b| matches!(b, b'\n' | b'\r' | b'\0')))
        .context("expected one LF-terminated path from tau blob download")?;
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(path))
    };
    #[cfg(not(unix))]
    let path = Path::new(std::str::from_utf8(path).context("invalid Tau blob path encoding")?);
    ensure!(path.is_absolute(), "Tau blob path is not absolute");

    let status = Command::new(program)
        .args(args)
        .arg(path)
        .stdin(Stdio::null())
        .status()
        .context("running Tau blob viewer")?;
    ensure!(status.success(), "Tau blob viewer exited with {status}");
    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
