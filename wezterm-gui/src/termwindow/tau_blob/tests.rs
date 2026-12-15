use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const URI: &str = "tau-blob:0123456789abcdef01234567";

fn script(dir: &Path, name: &str, contents: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{contents}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[test]
fn downloads_then_passes_one_path_to_the_configured_viewer() {
    let dir = tempfile::tempdir().unwrap();
    let tau = script(
        dir.path(),
        "tau",
        r#"
test "$#" -eq 3
test "$1" = blob
test "$2" = download
test "$3" = "$EXPECTED_URI"
printf 'blob contents' > "$BLOB_PATH"
printf '%s\n' "$BLOB_PATH"
"#,
    );
    let viewer = script(
        dir.path(),
        "my viewer",
        r#"
test "$#" -eq 3
test "$1" = '--label=hello world'
test "$(cat "$3")" = 'blob contents'
printf '%s' "$3" > "$2"
"#,
    );
    let blob = dir.path().join(" sample '$(false)'; file.png ");
    let seen = dir.path().join("seen");
    let mut tau = Command::new(tau);
    tau.env("EXPECTED_URI", URI).env("BLOB_PATH", &blob);

    download_and_view(
        tau,
        URI,
        &[
            viewer.into_os_string().into_string().unwrap(),
            "--label=hello world".to_owned(),
            seen.to_str().unwrap().to_owned(),
        ],
    )
    .unwrap();
    assert_eq!(fs::read_to_string(seen).unwrap(), blob.to_str().unwrap());
    assert!(blob.is_file());
}

#[test]
fn rejects_bad_links_and_does_not_launch_on_failed_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let tau = script(
        dir.path(),
        "tau",
        r#"
printf called > "$CALLED"
printf '%s' "$REPLY"
printf 'blob missing: %s\n' "$3" >&2
exit "$EXIT_CODE"
"#,
    );
    let viewer = script(dir.path(), "viewer", r#"printf launched > "$1""#);
    let called = dir.path().join("called");
    let launched = dir.path().join("launched");
    let viewer = [
        viewer.into_os_string().into_string().unwrap(),
        launched.to_str().unwrap().to_owned(),
    ];
    let helper = |reply: &str, code: &str| {
        let mut cmd = Command::new(&tau);
        cmd.env("CALLED", &called)
            .env("REPLY", reply)
            .env("EXIT_CODE", code);
        cmd
    };
    for uri in [
        "tau-blob:0123456789abcdef0123456",
        "tau-blob:0123456789abcdef012345678",
        "tau-blob:0123456789ABCDEF01234567",
        "tau-blob:0123456789abcdef01234567?x",
    ] {
        assert!(download_and_view(helper("/blob.png\n", "0"), uri, &viewer).is_err());
        assert!(!called.exists());
    }
    for (reply, code, error) in [
        ("/blob.png\n", "4", "blob missing"),
        ("relative.png\n", "0", "not absolute"),
        ("/blob.png", "0", "one LF-terminated path"),
        ("/blob.png\n/extra\n", "0", "one LF-terminated path"),
    ] {
        let err = download_and_view(helper(reply, code), URI, &viewer).unwrap_err();
        assert!(err.to_string().contains(error), "{}", err);
        assert!(!err.to_string().contains(&URI[SCHEME_PREFIX.len()..]));
        assert!(called.exists());
        assert!(!launched.exists());
    }
}
