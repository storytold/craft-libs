use craft_utm::{Backend, DiskFormat, parse_config};

#[test]
fn reads_a_qemu_disk_from_a_binary_plist() {
    // Binary form of a QEMU configuration with one Drive entry named disk.img.
    let config = b"bplist00\xd2\x01\x02\x03\x04WBack\
        endUDriveTQEMU\xa1\x05\xd1\x06\
        \x07YImageNameXdisk.i\
        mg\x08\x0d\x15\x1b \x22%/\x00\x00\x00\x00\x00\x00\x01\x01\
        \x00\x00\x00\x00\x00\x00\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
        \x00\x00\x00\x00\x008";
    let machine = parse_config(config).expect("valid binary UTM configuration");
    assert_eq!(machine.backend, Backend::Qemu);
    assert_eq!(machine.disks.len(), 1);
    assert_eq!(machine.disks[0].image_name, "disk.img");
    assert_eq!(machine.disks[0].format, DiskFormat::Raw);
}
