//! Explain a missing control node without running DKMS or requiring root.
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

pub(super) fn missing_driver() -> Option<String> {
    let release = fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
    let kernel = release.trim();
    let versions = fs::read_dir("/var/lib/dkms/rubylight-vdisplay").ok()?;
    for version in versions.flatten() {
        let path = version.path();
        if path.join(kernel).join(std::env::consts::ARCH).is_dir() {
            return Some(format!(
                "The virtual display driver was built for kernel {kernel} but is not loaded. Try sudo modprobe rubylight_vdisplay."
            ));
        }
        let log = path.join("build/make.log");
        if failed(&log, kernel) {
            return Some(format!(
                "DKMS failed to build the virtual display driver for the running kernel {kernel}. See {}.",
                log.display()
            ));
        }
    }
    None
}

// DKMS reuses the work directory across kernels and moves successful logs
// out of it. A log alone can also mean the build is still in progress.
fn failed(log: &Path, kernel: &str) -> bool {
    let Ok(file) = fs::File::open(log) else {
        return false;
    };
    failed_build(BufReader::new(file.take(1024 * 1024)), kernel)
}

fn failed_build(log: impl BufRead, kernel: &str) -> bool {
    let mut lines = log.lines().map_while(Result::ok);
    let Some(header) = lines.next() else {
        return false;
    };
    header.contains(&format!("for kernel {kernel} ("))
        && lines.any(|line| {
            line.strip_prefix("# exit code: ")
                .and_then(|code| code.parse::<i32>().ok())
                .is_some_and(|code| code != 0)
                || line.contains(": error: ")
        })
}

#[test]
fn report_only_failed_builds_for_the_running_kernel() {
    let kernel = "7.4.0-6-cachyos";
    let header = format!(
        "DKMS (dkms-3.5.1) make.log for rubylight-vdisplay/1.0.0 for kernel {kernel} (x86_64)\n"
    );
    let report = |body: &str, running| failed_build(format!("{header}{body}").as_bytes(), running);
    assert!(!report("Building module(s)\n", kernel));
    assert!(!report("# exit code: 0\n", kernel));
    assert!(!report("# exit code: 2\n", "7.4.0-6"));
    assert!(!report("# exit code: 2\n", "6.18.69-1-cachyos-lts"));
    assert!(report("# exit code: 2\n", kernel));
    assert!(report("rvd_kms.c:540:11: error: undeclared\n", kernel));
}
