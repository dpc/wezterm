use super::*;
use promise::spawn::block_on;
use std::process::Command;

fn helper(script: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", script]);
    cmd
}

#[test]
fn synthetic_audio_is_only_available_as_a_bounded_file_bundle() {
    let script = r"printf 'OggS\000\377'";
    let expected =
        b"TAUFILES\0\0\0\0\x01\0\x09\0\x09\0\0\0\0\0\0\0\x06voice.oggaudio/oggOggS\0\xff";
    let limit = expected.len();
    let deadline = Instant::now() + Duration::from_secs(5);
    let offer = capture(helper(script), limit, deadline, || true, || false).unwrap();
    let weak = Arc::downgrade(&offer);
    let guard = offer_validity(offer.clone());
    assert_eq!(offer.mime_types(), &[FILE_BUNDLE_MIME]);
    let read = |limit, valid| {
        block_on(offer.read(offer.mime_types().to_vec(), limit, Arc::new(move || valid)))
    };
    assert!(read(limit - 1, true).is_err());
    assert!(read(limit, false).is_err());
    assert_eq!(
        read(limit, true).unwrap()[FILE_BUNDLE_MIME].as_slice(),
        expected
    );
    drop(offer);
    assert!(guard());
    assert!(weak.upgrade().is_none());
    assert!(capture(helper(script), limit - 1, deadline, || true, || false).is_err());
    for script in ["exit 0", "printf partial; exit 1"] {
        assert!(capture(helper(script), limit, deadline, || true, || false).is_err());
    }
}

#[test]
fn manual_finish_delivers_only_successful_nonempty_audio() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let finished = dir.path().join("finished");
    let script = r#"
        : > ready
        [ "$(od -An -tx1)" = ' 46' ] || exit 1
        printf '%s' "$1"
        : > finished
        exit "$2"
    "#;
    for (audio, status, revoke) in [
        ("OggS", "0", false),
        ("", "0", false),
        ("OggS", "1", false),
        ("OggS", "0", true),
    ] {
        let mut cmd = helper(script);
        cmd.current_dir(dir.path()).args(["helper", audio, status]);
        let offer = capture(
            cmd,
            100,
            Instant::now() + Duration::from_secs(5),
            || !revoke || !finished.exists(),
            || ready.exists(),
        );
        assert!(
            finished.exists(),
            "helper did not receive exactly one F byte"
        );
        if !audio.is_empty() && status == "0" && !revoke {
            let offer = offer.unwrap();
            let data =
                block_on(offer.read(offer.mime_types().to_vec(), 100, Arc::new(|| true))).unwrap();
            assert!(data[FILE_BUNDLE_MIME].ends_with(audio.as_bytes()));
        } else {
            assert!(offer.is_err());
        }
        std::fs::remove_file(&ready).unwrap();
        std::fs::remove_file(&finished).unwrap();
    }
}

#[test]
fn automatic_finish_survives_a_manual_request_after_helper_closes_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let requested = dir.path().join("requested");
    let mut cmd = helper(
        r#"
        exec 0<&-
        : > ready
        while [ ! -e requested ]; do sleep 0.01; done
        printf OggS
        "#,
    );
    cmd.current_dir(dir.path());
    let offer = capture(
        cmd,
        100,
        Instant::now() + Duration::from_secs(5),
        || true,
        || {
            if !ready.exists() {
                return false;
            }
            std::fs::write(&requested, []).unwrap();
            true
        },
    )
    .unwrap();
    let data = block_on(offer.read(offer.mime_types().to_vec(), 100, Arc::new(|| true))).unwrap();
    assert!(data[FILE_BUNDLE_MIME].ends_with(b"OggS"));
}

#[test]
fn timeout_and_revocation_interrupt_helpers_with_open_or_closed_stdout() {
    for script in ["sleep 5 & exit 0", "exec 1>&-; sleep 5"] {
        let start = Instant::now();
        assert!(capture(
            helper(script),
            100,
            start + Duration::from_millis(100),
            || true,
            || false,
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));

        let start = Instant::now();
        assert!(capture(
            helper(script),
            100,
            start + Duration::from_secs(5),
            || start.elapsed() < Duration::from_millis(100),
            || false,
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}

#[test]
fn redirected_descendant_does_not_survive_helper_exit() {
    for status in [0, 1] {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = helper("sleep 10 >/dev/null & echo $! > pid; printf audio; exit \"$1\"");
        cmd.current_dir(dir.path())
            .arg("helper")
            .arg(status.to_string());
        let deadline = Instant::now() + Duration::from_secs(3);
        assert_eq!(
            capture(cmd, 100, deadline, || true, || false).is_ok(),
            status == 0
        );
        let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
        // An orphaned zombie may await reaping by init in a sandbox.
        while let Ok(stat) = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())) {
            if stat.contains(") Z ") {
                break;
            }
            assert!(Instant::now() < deadline, "descendant still alive");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
