//! Drives the bundled Lua in a headless Neovim. Without Neovim 0.10 or newer
//! on PATH the test reports that it could not run instead of passing quietly.
use std::process::Command;

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn modern_neovim() -> bool {
    Command::new("nvim")
        .args([
            "--clean",
            "--headless",
            "+if !has('nvim-0.10') | cquit 1 | endif",
            "+qall",
        ])
        .output()
        .is_ok_and(|out| out.status.success())
}

#[test]
fn the_bundled_look_renders_edits_and_switches_documents() -> Outcome {
    if !modern_neovim() {
        assert!(
            std::env::var_os("ORRI_REQUIRE_NVIM").is_none(),
            "Neovim 0.10 or newer is required"
        );
        eprintln!("SKIPPED: needs Neovim 0.10 or newer on PATH");
        return Ok(());
    }
    let root = env!("CARGO_MANIFEST_DIR");
    let dir = tempfile::tempdir()?;
    let demo = dir.path().canonicalize()?.join("demo.md");
    let other = dir.path().canonicalize()?.join("other.md");
    std::fs::copy(format!("{root}/src/demo.md"), &demo)?;
    std::fs::write(&other, "# Other\n\nOne.\nTwo.\n")?;
    let output = Command::new("nvim")
        .args([
            "--clean",
            "-u",
            &format!("{root}/src/orri.lua"),
            "--headless",
        ])
        .args(["-c", &format!("luafile {root}/tests/render.lua")])
        .env("ORRI_TEST_DEMO", &demo)
        .env("ORRI_TEST_OTHER", &other)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn a_redirected_reader_points_at_the_pane_command() -> Outcome {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("plan.md");
    std::fs::write(&file, "# Plan\n")?;
    let output = Command::new(env!("CARGO_BIN_EXE_orri"))
        .arg(&file)
        .env_remove("REX_BLOCK")
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)?.contains("orri open FILE"));
    Ok(())
}

#[test]
fn open_outside_rex_fails_without_starting_anything() -> Outcome {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("plan.md");
    std::fs::write(&file, "# Plan\n")?;
    let output = Command::new(env!("CARGO_BIN_EXE_orri"))
        .arg("open")
        .arg(&file)
        .env_remove("REX_BLOCK")
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)?.contains("Not inside Rex"));
    Ok(())
}
