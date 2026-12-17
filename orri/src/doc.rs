//! A document Orri agrees to show: an existing Markdown file, by absolute path.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

const EXTENSIONS: [&str; 3] = ["md", "markdown", "mdx"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doc {
    path: PathBuf,
    line: Option<u32>,
}

impl Doc {
    pub(crate) fn new(file: &str, line: Option<u32>) -> Result<Self> {
        let path = Path::new(file)
            .canonicalize()
            .with_context(|| format!("Cannot open {file}. Write the file first"))?;
        ensure!(path.is_file(), "{file} is not a file");
        let markdown = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)));
        ensure!(markdown, "{file} is not a Markdown file");
        // The path travels to Neovim inside an expression and to Rex as an
        // argument, so keep it to text both can carry unchanged.
        let text = path.to_str().context("The path is not valid UTF-8")?;
        ensure!(
            !text.chars().any(char::is_control),
            "The path contains control characters"
        );
        Ok(Self { path, line })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn line(&self) -> Option<u32> {
        self.line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_existing_markdown_and_resolves_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("Design Doc.MD");
        std::fs::write(&file, "# Title\n")?;
        let doc = Doc::new(file.to_str().context("path")?, Some(3))?;
        assert!(doc.path().is_absolute());
        assert_eq!(doc.line(), Some(3));
        Ok(())
    }

    #[test]
    fn refuses_missing_files_directories_and_other_formats() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let code = dir.path().join("main.rs");
        std::fs::write(&code, "fn main() {}\n")?;
        let folder = dir.path().join("notes.md");
        std::fs::create_dir(&folder)?;
        let missing = dir.path().join("later.md");
        for path in [&code, &folder, &missing] {
            assert!(Doc::new(path.to_str().context("path")?, None).is_err());
        }
        Ok(())
    }
}
