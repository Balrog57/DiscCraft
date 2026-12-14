//! M12.23 check: a transport stream is read through once to index it, however often and from how many threads its index is
//! asked for, and again when the file changes. (One test in this file: the count is the process's, and so are the indexes
//! kept.)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::TempDir;
use disccraft_transcode::ts_index::{open, scans};

/// A transport stream of `packets` null packets (PID 0x1FFF): a file the scanner reads through.
fn null_stream(path: &std::path::Path, packets: usize) {
    let mut packet = [0xFF_u8; 188];
    packet[0] = 0x47;
    packet[1] = 0x1F;
    packet[2] = 0xFF;
    packet[3] = 0x10;
    std::fs::write(path, packet.repeat(packets)).unwrap();
}

#[test]
fn a_file_is_read_through_once_until_it_changes() {
    let dir = TempDir::new("ts-index-once").unwrap();
    let path = dir.join("nulls.ts");
    null_stream(&path, 64);
    let before = scans();
    let first = open(&path).map(|(_, index)| index);
    let again = open(&path).map(|(_, index)| index);
    assert_eq!(scans() - before, 1);
    // The same index, not another like it.
    match (&first, &again) {
        (Some(first), Some(again)) => assert!(std::sync::Arc::ptr_eq(first, again)),
        (None, None) => {}
        other => panic!("{other:?}"),
    }
    // Several threads asking at once share one reading of another file.
    let other = dir.join("more.ts");
    null_stream(&other, 128);
    let before = scans();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let _ = scope.spawn(|| {
                let _ = open(&other);
            });
        }
    });
    assert_eq!(scans() - before, 1);
    // A file that changed is read again.
    null_stream(&path, 96);
    let before = scans();
    let _ = open(&path);
    assert_eq!(scans() - before, 1);
    // What is not there, and what is not such a stream, is no index (and asked again, not read again).
    assert!(open(&dir.join("none.ts")).is_none());
    let text = dir.join("text.ts");
    std::fs::write(&text, b"not a transport stream at all").unwrap();
    let before = scans();
    assert!(open(&text).is_none());
    assert!(open(&text).is_none());
    assert_eq!(scans() - before, 1);
}
