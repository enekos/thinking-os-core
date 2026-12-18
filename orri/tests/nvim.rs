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
    std::fs::copy(format!("{root}/tests/search.md"), &demo)?;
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

#[test]
#[ignore = "requires Typst 0.15, cmarker, MiTeX, Poppler and Neovim"]
fn paper_renders_scrolls_reloads_edits_and_reuses_the_pane() -> Outcome {
    let root = env!("CARGO_MANIFEST_DIR");
    let dir = tempfile::tempdir()?;
    let demo = dir.path().canonicalize()?.join("demo.md");
    let other = dir.path().canonicalize()?.join("other.md");
    std::fs::copy(format!("{root}/examples/echoes.md"), &demo)?;
    std::fs::write(&other, "# Other\n\nOne.\nTwo.\n")?;
    let output = Command::new("nvim")
        .args([
            "--clean",
            "-u",
            &format!("{root}/src/orri.lua"),
            "--headless",
        ])
        .args(["-c", &format!("luafile {root}/tests/paper.lua")])
        .env_remove("REX_BLOCK")
        .env_remove("ORRI_VIEW")
        .env("ORRI_READER", env!("CARGO_BIN_EXE_orri"))
        .env("ORRI_PAPER_LUA", format!("{root}/src/paper.lua"))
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
#[ignore = "requires Typst 0.15, cmarker, MiTeX and Poppler"]
fn pdf_contains_rendered_figures_and_keeps_unfinished_code_readable() -> Outcome {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("notes & figures.md");
    let pdf = input.with_extension("pdf");
    let markdown = format!(
        "{}\n\n```mermaid\nunfinished diagram\n```\n\n[Draft](#missing)\n\n<!--raw-typst #panic(\"unsafe\") -->\n",
        include_str!("../examples/echoes.md")
    );
    std::fs::write(&input, &markdown)?;
    let result = Command::new(env!("CARGO_BIN_EXE_orri"))
        .arg("pdf")
        .arg(&input)
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(std::fs::read_to_string(input)?, markdown);
    let extracted = Command::new("pdftotext").arg(pdf).arg("-").output()?;
    assert!(extracted.status.success());
    let text = String::from_utf8(extracted.stdout)?;
    for expected in ["Hull", "Seabed", "Profile", "unfinished diagram", "Draft"] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    for source in ["sequenceDiagram", "flowchart LR", "\\frac"] {
        assert!(!text.contains(source), "unrendered {source}");
    }
    Ok(())
}
