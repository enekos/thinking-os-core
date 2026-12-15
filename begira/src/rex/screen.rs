//! Decode the parts of Rex's VT capture used in Claude Code and Codex.
//! The last prompt is an editable composer. Tool rows and their output
//! must never act like a request to open a PR.
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\x1b(?:\[(?P<skip>[0-9]*)C|\[[0-?]*[ -/]*[@-~]|",
        r"\]8;[^;\x1b\x07]*;(?P<link>[^\x1b\x07]*)(?:\x1b\\|\x07))"
    ))
    .expect("literal regex")
});

fn plain(vt: &str) -> Cow<'_, str> {
    ESCAPES.replace_all(vt, |caps: &regex::Captures<'_>| {
        if caps.name("skip").is_some() {
            return " ".to_owned();
        }
        if let Some(link) = caps
            .name("link")
            .map(|m| m.as_str())
            .filter(|s| s.starts_with("https://github.com/"))
        {
            return format!(" {link} ");
        }
        String::new()
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Role {
    User,
    Assistant,
}

fn marker(line: &str) -> Option<(Role, &str)> {
    if let Some(text) = line.strip_prefix(['›', '❯']) {
        return Some((Role::User, text.trim()));
    }
    line.strip_prefix(['•', '⏺', '●'])
        .map(|s| (Role::Assistant, s.trim()))
}

fn tool(s: &str) -> bool {
    [
        "Ran ",
        "Explored ",
        "Called ",
        "Edited ",
        "Searched ",
        "Reading ",
        "Working ",
    ]
    .into_iter()
    .any(|p| s.starts_with(p))
        || s.split_once('(').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

pub(super) fn submitted(vt: &str) -> String {
    let text = plain(vt);
    let mut lines = text.lines().collect::<Vec<_>>();
    if let Some(index) = lines.iter().rposition(|line| line.starts_with(['›', '❯'])) {
        // Claude can hide the editable prompt while an interactive tool runs.
        if !lines
            .iter()
            .skip(index + 1)
            .any(|l| l.starts_with(['•', '⏺']))
        {
            lines.truncate(index);
        }
    }
    lines.join("\n")
}

pub(super) fn messages(submitted: &str) -> Vec<(Role, String)> {
    let lines = submitted.lines().collect::<Vec<_>>();
    let from = lines
        .iter()
        .rposition(|line| line.starts_with(['›', '❯']))
        .unwrap_or(0);
    let mut result = Vec::new();
    let mut active = false;
    for line in lines.into_iter().skip(from) {
        if let Some((role, body)) = marker(line) {
            active = role == Role::User || !tool(body);
            if active {
                result.push((role, body.to_owned()));
            }
        } else if line
            .trim_start()
            .starts_with(['▸', '└', '⎿', '─', '╭', '⏵'])
        {
            active = false;
        } else if active && let Some((_, body)) = result.last_mut() {
            let item = line.trim();
            let last = body.split_whitespace().next_back().unwrap_or_default();
            // Codex can hard-wrap before the fragment or inside its numeric ID.
            let fragment = "#pullrequestreview-";
            let continues_review = item.starts_with(fragment)
                || fragment.starts_with(item)
                || (last.contains(fragment) && item.starts_with(|c: char| c.is_ascii_digit()));
            if !last.contains("github.com/")
                || last.contains("/pull/")
                    && last.ends_with(|c: char| c.is_ascii_digit())
                    && !continues_review
            {
                body.push(' ');
            }
            body.push_str(item);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_current_conversation_and_hidden_links_survive() {
        let s = "› old PR #7\n• old\n› review\x1b[1CPR #9\n    ▸ Ran gh pr view 82\n  └ PR #12\n• See \x1b]8;;https://github.com/o/r/pull/102\x1b\\fix\x1b]8;;\x1b\\\n› draft PR #93";
        let items = messages(&submitted(s));
        assert_eq!(items.len(), 2);
        assert_eq!(
            items.first(),
            Some(&(Role::User, "review PR #9".to_string()))
        );
        assert!(
            items
                .last()
                .is_some_and(|(_, body)| body.contains("https://github.com/o/r/pull/102")
                    && !body.contains("93"))
        );
    }
    #[test]
    fn handles_a_hidden_composer() {
        let items = messages(&submitted("❯ See PR #5\n⏺ Reviewing it now"));
        assert_eq!(items.first(), Some(&(Role::User, "See PR #5".to_string())));
    }

    #[test]
    fn claude_tool_lines_are_not_speech() {
        let s = "❯ review https://github.com/acme/re\n  po/pull/9\n⏺ Bash(gh pr view 42)\n   ⎿ PR #20\n⏺ Ready PR #40\n────\n❯\u{a0}";
        assert_eq!(
            messages(&submitted(s)),
            [
                (
                    Role::User,
                    "review https://github.com/acme/repo/pull/9".into()
                ),
                (Role::Assistant, "Ready PR #40".into())
            ]
        );
    }
}
