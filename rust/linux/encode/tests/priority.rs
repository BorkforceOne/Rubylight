//! Builds and runs `priority.c`: the GPU worker and the queue priority against a fake driver and
//! encoder. The host's build needs the same C compiler and FFmpeg.
#![cfg(target_os = "linux")]
use std::{path::Path, process::Command};

#[test]
fn the_gpu_worker_answers_gives_up_and_leaves_no_child() {
    let program = Path::new(env!("CARGO_TARGET_TMPDIR")).join("priority-test");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "libavutil"])
        .output()
        .expect("pkg-config");
    assert!(flags.status.success(), "libavutil for pkg-config");
    let built = Command::new("cc")
        .args(["-std=gnu11", "-Werror=implicit-function-declaration", "-o"])
        .arg(&program)
        .arg("tests/priority.c")
        .args(String::from_utf8(flags.stdout).unwrap().split_whitespace())
        .args(["-ldl", "-lpthread"])
        .status()
        .expect("the C compiler that builds the host");
    assert!(built.success(), "compiling tests/priority.c");
    assert!(Command::new(program).status().unwrap().success());
}
