//! Compile in a private project. Cmarker parses the Markdown once to discover
//! figures and again with their rendered files. Only data crosses into Typst.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tempfile::{NamedTempFile, tempdir};

use crate::doc::Doc;

const TEMPLATE: &str = include_str!("paper.typ");
const MAX_SOURCE: u64 = 2 * 1024 * 1024;
const MAX_IMAGE: u64 = 16 * 1024 * 1024;

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(path.is_file(), "Expected a file");
    let mut bytes = vec![];
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "File exceeds {limit} bytes");
    Ok(bytes)
}

fn typst(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    // Redirect both streams to files so a large diagnostic cannot fill a pipe
    // while we wait for the deadline.
    let mut child = Command::new("typst")
        .current_dir(dir)
        .args(args)
        .args(["--root", "."])
        .stdin(Stdio::null())
        .stdout(File::create(dir.join("result"))?)
        .stderr(File::create(dir.join("diagnostic"))?)
        .spawn()
        .context("Cannot start typst. Install Typst 0.15 or newer")?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let mut message = String::new();
                File::open(dir.join("diagnostic"))?
                    .take(4096)
                    .read_to_string(&mut message)?;
                bail!("Typst failed: {}", message.trim());
            }
            return read(&dir.join("result"), MAX_SOURCE * 4);
        }
        if start.elapsed() > Duration::from_secs(30) {
            drop(child.kill());
            child.wait()?;
            bail!("Typst timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn diagram(source: &str) -> Result<Vec<u8>> {
    ensure!(
        source.len() <= 50_000 && source.lines().count() <= 500,
        "Large diagram"
    );
    let theme = mermaid_svg::Theme {
        font_family: "Helvetica, Arial, Libertinus Serif".into(),
        fg: "#173540".into(),
        bg: "#ffffff".into(),
        flow_node_fill: "#e6f4f1".into(),
        flow_node_stroke: "#277467".into(),
        flow_edge_stroke: "#285866".into(),
        actor_fill: "#e6f4f1".into(),
        actor_stroke: "#277467".into(),
        arrow_stroke: "#285866".into(),
        lifeline: "#85a7a5".into(),
        responsive: false,
        ..Default::default()
    };
    Ok(mermaid_svg::render_with(source, &theme)?.into_bytes())
}

fn picture(root: &Path, name: &str) -> Result<(String, Vec<u8>)> {
    let path = root.join(name).canonicalize()?;
    ensure!(
        path.starts_with(root),
        "Image outside the document directory"
    );
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "svg" | "webp"),
        "Unsupported image"
    );
    Ok((ext, read(&path, MAX_IMAGE)?))
}

fn assets(dir: &Path, root: &Path) -> Result<()> {
    let query = typst(
        dir,
        &[
            "eval",
            "query(<orri-asset>).map(it => it.value)",
            "--in",
            "paper.typ",
            "--input",
            "scan=yes",
        ],
    )?;
    let requests: Vec<(String, String)> = serde_json::from_slice(&query)?;
    let mut files = BTreeMap::new();
    let mut size = 0;
    for (kind, source) in requests {
        let key = format!("{kind}/{source}");
        if files.contains_key(&key) {
            continue;
        }
        ensure!(files.len() < 128, "Too many figures");
        let asset = match kind.as_str() {
            "mermaid" => diagram(&source).map(|svg| ("svg".to_owned(), svg)),
            "image" => picture(root, &source),
            _ => bail!("Unknown figure type"),
        };
        // A missing file or unfinished diagram should not hide the rest of the text.
        let name = if let Ok((ext, data)) = asset {
            size += data.len();
            ensure!(size <= 64 * 1024 * 1024, "Figures exceed 64 MiB");
            let name = format!("asset-{}.{ext}", files.len());
            fs::write(dir.join(&name), data)?;
            Some(name)
        } else {
            None
        };
        files.insert(key, name);
    }
    fs::write(dir.join("assets.json"), serde_json::to_vec(&files)?)?;
    Ok(())
}

pub(crate) fn export(doc: &Doc, output: Option<PathBuf>) -> Result<PathBuf> {
    let dest = output.unwrap_or_else(|| doc.path().with_extension("pdf"));
    compile(doc, &dest, false)?;
    Ok(dest)
}

pub(crate) fn preview(doc: &Doc, dest: &Path) -> Result<Vec<u8>> {
    compile(doc, dest, true)
}

fn compile(doc: &Doc, dest: &Path, reader: bool) -> Result<Vec<u8>> {
    ensure!(
        dest.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("pdf")),
        "Expected a .pdf output"
    );
    ensure!(!dest.try_exists()?, "{} already exists", dest.display());
    let dir = tempdir()?;
    let project = dir.path();
    let source = String::from_utf8(read(doc.path(), MAX_SOURCE)?)?;
    fs::write(project.join("paper.typ"), TEMPLATE)?;
    fs::write(project.join("input.md"), &source)?;
    if source.contains("![") || source.to_ascii_lowercase().contains("mermaid") {
        assets(
            project,
            doc.path().parent().context("Missing document directory")?,
        )?;
    } else {
        fs::write(project.join("assets.json"), "{}")?;
    }
    let mut args = vec!["compile", "paper.typ", "document.pdf"];
    if reader {
        args.extend(["--input", "reader=yes"]);
    }
    typst(project, &args)?;
    let navigation = if reader {
        typst(
            project,
            &[
                "eval",
                include_str!("navigation.typ"),
                "--in",
                "paper.typ",
                "--input",
                "reader=yes",
            ],
        )?
    } else {
        Vec::new()
    };
    let mut draft = NamedTempFile::new_in(dest.parent().context("Missing output directory")?)?;
    draft.write_all(&read(&project.join("document.pdf"), 128 * 1024 * 1024)?)?;
    draft
        .persist_noclobber(dest)
        .with_context(|| format!("Cannot write {}", dest.display()))?;
    Ok(navigation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn mermaid_renders_vector_labels_and_rejects_bad_input() -> Result<()> {
        for source in [
            "graph LR\n A[Sampler] --> B[Collector]",
            "sequenceDiagram\n Sampler->>Collector: send",
        ] {
            let svg = String::from_utf8(diagram(source)?)?;
            assert!(
                svg.starts_with("<svg") && svg.contains("Sampler") && svg.contains("Collector")
            );
        }
        assert!(diagram("unknown !!!").is_err());
        assert!(diagram(&"x".repeat(50_001)).is_err());
        Ok(())
    }

    #[test]
    fn pictures_cannot_escape_the_markdown_directory() -> Result<()> {
        let temp = tempdir()?;
        let root = temp.path().canonicalize()?.join("docs");
        fs::create_dir(&root)?;
        fs::write(root.join("chart.svg"), "local")?;
        fs::write(root.join("../private.svg"), "elsewhere")?;
        symlink("../private.svg", root.join("link.svg"))?;
        assert_eq!(picture(&root, "chart.svg")?.1, b"local");
        for name in [
            "../private.svg",
            "link.svg",
            "https://example.org/a.png",
            "missing",
        ] {
            assert!(picture(&root, name).is_err());
        }
        Ok(())
    }

    #[test]
    fn export_preserves_existing_files() -> Result<()> {
        let dir = tempdir()?;
        let input = dir.path().join("notes.md");
        let pdf = input.with_extension("pdf");
        fs::write(&input, "# Notes")?;
        fs::write(&pdf, "previous")?;
        let doc = Doc::new(input.to_str().context("path")?, None)?;
        assert!(export(&doc, None).is_err());
        assert!(export(&doc, Some(input.clone())).is_err());
        assert_eq!(fs::read_to_string(pdf)?, "previous");
        assert_eq!(fs::read_to_string(input)?, "# Notes");
        Ok(())
    }
}
