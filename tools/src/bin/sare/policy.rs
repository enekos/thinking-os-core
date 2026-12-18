//! Check the wiki policy once, before extraction can run any Git or network commands.
use os::kg::{Paths, store::Result};
use std::fs::{self, File};
#[cfg(target_os = "macos")]
use std::process::Command;

#[derive(Default, Debug, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Policy {
    // Preserve explicit CLI use in existing wikis and unattended test fixtures.
    #[default]
    Allow,
    Confirm,
    Disabled,
}

#[derive(Default, serde::Deserialize)]
struct Settings {
    #[serde(default)]
    build_policy: Policy,
}

fn policy(paths: &Paths) -> Result<Policy> {
    let path = paths.config();
    if !path.try_exists()? {
        return Ok(Policy::Allow);
    }
    let settings: Settings = serde_yaml::from_str(&fs::read_to_string(path)?)?;
    Ok(settings.build_policy)
}

#[cfg(target_os = "macos")]
fn confirm(message: &str) -> Result<bool> {
    const PROMPT: &str = r#"
        on run argv
            set reply to display dialog (item 1 of argv) with title "Allow a sare rebuild?" buttons {"Cancel", "Run once"} default button "Cancel" cancel button "Cancel" giving up after 60
            if not (gave up of reply) then return button returned of reply
        end run"#;
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", PROMPT, message])
        .output()?;
    Ok(out.status.success() && out.stdout == b"Run once\n")
}

#[cfg(not(target_os = "macos"))]
fn confirm(message: &str) -> Result<bool> {
    use std::io::{self, IsTerminal};
    if !io::stdin().is_terminal() {
        return Ok(false);
    }
    eprintln!("{message} Type yes to run once.");
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim() == "yes")
}

fn request(paths: &Paths, operation: &str, ask: impl FnOnce(&str) -> Result<bool>) -> Result<File> {
    // Keep this descriptor open from the prompt through publication. Never unlink
    // the file, so a second process always contends for the same inode.
    let lock = File::options()
        .create(true)
        .append(true)
        .open(paths.graph().join("graph.sqlite3.lock"))?;
    lock.try_lock()
        .map_err(|e| format!("graph build already running or lock unavailable: {e}"))?;
    match policy(paths)? {
        Policy::Disabled => return Err("graph builds are disabled by os.yaml".into()),
        Policy::Confirm => {
            let question = format!("Run sare {operation} for {}?", paths.root.display());
            if !ask(&question)? {
                return Err("graph refresh was not approved".into());
            }
        }
        Policy::Allow => {}
    }
    Ok(lock)
}

pub(super) fn acquire(paths: &Paths, command: &str, source: &str) -> Result<File> {
    let operation = format!("{command} {source}");
    let lock = request(paths, &operation, confirm)?;
    #[cfg(target_os = "macos")]
    if !Command::new("/usr/sbin/taskpolicy")
        .args(["-b", "-p", &std::process::id().to_string()])
        .status()?
        .success()
    {
        return Err("could not lower graph process priority".into());
    }
    eprintln!("sare: starting {operation} for {}", paths.root.display());
    Ok(lock)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_expires_after_one_run_and_denial_releases_the_lock() {
        let root = std::env::temp_dir().join(format!("sare-policy-{}", std::process::id()));
        let paths = Paths { root };
        fs::create_dir_all(paths.graph()).unwrap();
        fs::write(paths.config(), "build_policy: confirm\n").unwrap();
        assert!(request(&paths, "build pages", |_| Ok(false)).is_err());
        let approved = request(&paths, "build local", |q| Ok(q.contains("build local"))).unwrap();
        assert!(request(&paths, "build local", |_| panic!("second prompt")).is_err());
        drop(approved);
        assert!(request(&paths, "build local", |_| Ok(false)).is_err());
        fs::remove_dir_all(paths.root).unwrap();
    }
}
