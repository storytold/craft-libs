//! `craft_platform::mounts`.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use crate::mounts::*;
use std::path::Path;

#[test]
fn parse_mountinfo_handles_empty_mount_source() {
    let tmpfs = "26 20 0:24 / /tmp rw,nosuid,nodev - tmpfs  rw,nosuid,nodev,size=65536k\n";
    let cg2 = "30 20 0:26 /user.slice /sys/fs/cg\\0402 rw,relatime - cgroup2  rw,nsdelegate\n";
    let truncated = "31 20 0:27 / /sys/fs/cgroup rw - cgroup2 rw\n";
    let mounts = parse_mountinfo(&format!("{tmpfs}{cg2}{truncated}"));
    assert_eq!(mounts.len(), 2, "single-space line missing super_options is skipped");
    let m0 = &mounts[0];
    assert_eq!((&m0.root[..], &m0.mount_point[..], &m0.fstype[..]), ("/", "/tmp", "tmpfs"));
    assert_eq!((&m0.options[..], &m0.super_options[..]), ("rw,nosuid,nodev", "rw,nosuid,nodev,size=65536k"));
    let m1 = &mounts[1];
    assert_eq!((&m1.root[..], &m1.mount_point[..], &m1.fstype[..]), ("/user.slice", "/sys/fs/cg 2", "cgroup2"));
    assert_eq!((&m1.options[..], &m1.super_options[..]), ("rw,relatime", "rw,nsdelegate"));
}

/// A mount table with `/` on ext4, plus each `(mount point, filesystem)` in order, the mount
/// points escaped as the kernel writes them.
fn table(mounts: &[(&str, &str)]) -> String {
    let mut text = String::from("22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n");
    for (i, (point, fstype)) in mounts.iter().enumerate() {
        let point = point.replace('\\', "\\134").replace(' ', "\\040").replace('\t', "\\011").replace('\n', "\\012");
        text.push_str(&format!("{} 22 0:{} / {point} rw,nosuid,nodev shared:{} - {fstype} {fstype} rw\n", 30 + i, 40 + i, 10 + i));
    }
    text
}

#[test]
fn the_mount_holding_a_path_decides_whether_it_is_in_memory() {
    let tmp = Path::new("/tmp/scratch");
    assert!(memory_backed_in(&table(&[("/tmp", "tmpfs")]), tmp), "tmpfs");
    assert!(memory_backed_in(&table(&[("/tmp", "ramfs")]), tmp), "ramfs counts as memory too");
    assert!(memory_backed_in(&table(&[("/my tmp", "tmpfs")]), Path::new("/my tmp/scratch")), "an escaped mount point");
    assert!(!memory_backed_in(&table(&[]), tmp), "on the root disk");
    assert!(!memory_backed_in("", tmp), "no mount for the path reads as disk-backed");
    assert!(!memory_backed_in(&table(&[("/tmp", "ext4")]), tmp), "its own disk");
    assert!(!memory_backed_in(&table(&[("/tmp", "tmpfs"), ("/tmp", "xfs")]), tmp), "a later mount at the same point covers it");
    assert!(!memory_backed_in(&table(&[("/tmp", "tmpfs"), ("/tmp/scratch", "ext4")]), tmp), "the deepest mount holds it");
    assert!(!memory_backed_in(&table(&[("/tmpfs", "tmpfs"), ("/run", "tmpfs")]), tmp), "only the mount holding the path counts");
}
