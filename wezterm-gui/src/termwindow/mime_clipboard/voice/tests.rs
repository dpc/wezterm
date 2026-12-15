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
    let offer = capture(helper(script), limit, deadline, || true).unwrap();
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
    assert!(capture(helper(script), limit - 1, deadline, || true).is_err());
    for script in ["exit 0", "printf partial; exit 1"] {
        assert!(capture(helper(script), limit, deadline, || true).is_err());
    }
}

#[test]
fn timeout_and_revocation_interrupt_helpers_with_open_or_closed_stdout() {
    for script in ["sleep 5 & exit 0", "exec 1>&-; sleep 5"] {
        let start = Instant::now();
        assert!(capture(
            helper(script),
            100,
            start + Duration::from_millis(100),
            || true
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));

        let start = Instant::now();
        assert!(
            capture(helper(script), 100, start + Duration::from_secs(5), || {
                start.elapsed() < Duration::from_millis(100)
            })
            .is_err()
        );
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
        assert_eq!(capture(cmd, 100, deadline, || true).is_ok(), status == 0);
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
