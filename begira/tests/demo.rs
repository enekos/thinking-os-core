use std::process::Command;

#[test]
fn redirected_demo_prints_a_complete_offline_preview() -> Result<(), Box<dyn std::error::Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_begira"))
        .arg("demo")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let preview = String::from_utf8(output.stdout)?;
    for expected in [
        "Offline preview",
        "✓ Mergeable",
        "M Merge",
        "2 unresolved",
        "Verified?",
        "Publish",
        "Changes",
        "CodeRabbit",
    ] {
        assert!(
            preview.contains(expected),
            "missing {expected} in {preview}"
        );
    }
    assert!(!preview.contains('\x1b') && !preview.contains("Drawing diagram"));
    Ok(())
}
