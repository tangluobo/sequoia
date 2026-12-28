use super::*;

#[test]
fn matches_nvidia_to_pci_devices_and_ignores_integrated_or_missing_metrics() {
    let samples = parse(concat!(
        "NVIDIA\t0000:01:00.0\n",
        "NVIDIA\t0000:02:00.0\n",
        "DRM\t0000:03:00.0\tAMD Radeon RX 7800 XT\t78\t1200000\t16000000\t62500\n",
        "DRM\t0000:04:00.0\tIntel Arc\t\t\t8000000\t\n",
        "SMI\t00000000:01:00.0, NVIDIA RTX, [N/A], 1024, 8192, 57\n",
        "SMI\t00000000:02:00.0, NVIDIA GB10, 3, 1024, 65536, 45\n",
        "SMI\t00000000:05:00.0, Unmatched RTX, 0, 0, 4096, 61\n",
    ));
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].address, "0000:01:00.0");
    assert_eq!(samples[0].used_vram, Some(1024 * MIB));
    assert_eq!(samples[0].temperature, Some(57.));
    assert_eq!(samples[0].utilization, None);
    assert_eq!(samples[1].utilization, Some(78));
    assert_eq!(samples[1].temperature, Some(62.5));
    assert_eq!(samples[2].temperature, None);
}

#[test]
fn driver_probe_filters_igpus_even_with_reserved_video_memory() -> anyhow::Result<()> {
    let shell = match std::env::var_os("TOMATO_TEST_BASH") {
        Some(shell) => shell,
        None if cfg!(target_os = "linux") => "sh".into(),
        None => return Ok(()),
    };
    let root = tempfile::tempdir()?;
    for (address, vendor, attributes) in [
        (
            "0000:01:00.0",
            "0x1002",
            &[
                ("mem_info_vram_total", "2147483648"),
                ("gpu_busy_percent", "27"),
            ][..],
        ),
        (
            "0000:02:00.0",
            "0x8086",
            &[("lmem_total_bytes", "0"), ("gpu_busy_percent", "15")][..],
        ),
        (
            "0000:03:00.0",
            "0x1002",
            &[
                ("mem_busy_percent", "21"),
                ("mem_info_vram_total", "8589934592"),
                ("gpu_busy_percent", "42"),
            ][..],
        ),
        (
            "0000:04:00.0",
            "0x8086",
            &[
                ("tile0/physical_vram_size_bytes", "4000000000"),
                ("tile1/physical_vram_size_bytes", "4000000000"),
            ][..],
        ),
    ] {
        // Windows test fixtures cannot create directory names containing a colon.
        let device = root.path().join(address.replace(':', "_"));
        std::fs::create_dir(&device)?;
        for (file, value) in [
            ("class", "0x030000"),
            ("vendor", vendor),
            ("device", "0x0001"),
        ]
        .into_iter()
        .chain(attributes.iter().copied())
        {
            let file = device.join(file);
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(file, format!("{value}\n"))?;
        }
    }
    std::fs::write(root.path().join("probe.sh"), probe::SCRIPT)?;
    // A relative script path also works with Git Bash on Windows.
    let output = std::process::Command::new(shell)
        .args(["./probe.sh", "."])
        .current_dir(root.path())
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let records = String::from_utf8(output.stdout)?.replace('_', ":");
    let samples = parse(&records);
    assert_eq!(samples.len(), 2);
    assert_eq!(
        (samples[0].address.as_str(), samples[0].utilization),
        ("0000:03:00.0", Some(42))
    );
    assert_eq!(
        (samples[1].address.as_str(), samples[1].total_vram),
        ("0000:04:00.0", Some(8_000_000_000))
    );
    Ok(())
}
