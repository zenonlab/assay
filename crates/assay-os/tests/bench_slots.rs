//! C13: the machine's bench slots. WARNING: this test MUST stay ALONE in its test binary. A kernel lock (flock) is
//! shared with every process forked while its descriptor is open, until that process execs: a neighbour test that
//! spawns a program while this test (or one of its probes, which take the lock for an instant) holds a slot keeps
//! the slot « held » after the drop (macOS CI, 2026-12-22: « alone again » read as LOAD). Alone in its process,
//! nothing forks beside it, and « free after the drop » is exact. NEVER add a test to this file.

use assay_os::{join_machine, released_within};
use std::time::Duration;

#[test]
fn a_bench_sees_every_other_live_bench_of_the_machine_and_never_itself() {
    let d = std::env::temp_dir().join(format!("assay-benches-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let a = join_machine(&d, "admit").unwrap();
    assert!(a.others().is_empty(), "alone on the machine: no load");
    let b = join_machine(&d, "forge").unwrap();
    assert_ne!(a.lock_path(), b.lock_path(), "two live benches never share a slot");
    assert_eq!(a.others(), vec!["assay bench of forge".to_string()]);
    assert_eq!(b.others(), vec!["assay bench of admit".to_string()]);
    let freed = b.lock_path();
    drop(b);
    assert!(released_within(&freed, Duration::from_secs(5)), "the kernel releases an ended bench's slot");
    assert!(a.others().is_empty(), "a bench that ended is no load");
    let c = join_machine(&d, "ctxroute-rs").unwrap();
    assert_eq!((c.lock_path(), a.others()), (freed, vec!["assay bench of ctxroute-rs".to_string()]), "a freed slot is taken again: bounded");
    drop((a, c));
    let _ = std::fs::remove_dir_all(&d);
}
