use super::{Pr, Request, User, pages};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

const QUERY: &str = r#"query Reviews($owner:String!, $repo:String!, $number:Int!, $endCursor:String) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$number) {
      reviewThreads(first:50, after:$endCursor) {
        totalCount pageInfo { hasNextPage endCursor }
        nodes {
          isResolved isOutdated subjectType path diffSide startLine line originalLine
          comments(first:100) { totalCount nodes { author { login } body } }
        }
      }
    }
  }
}"#;

impl Pr {
    pub(crate) fn reviews(&self) -> Result<Request> {
        self.graphql(QUERY)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Side {
    Left,
    Right,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Thread {
    pub(crate) is_resolved: bool,
    pub(crate) is_outdated: bool,
    pub(crate) subject_type: String,
    pub(crate) path: String,
    pub(crate) diff_side: Side,
    pub(crate) line: Option<u64>,
    pub(crate) start_line: Option<u64>,
    pub(crate) original_line: Option<u64>,
    pub(crate) comments: Connection<Comment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Connection<T> {
    pub(crate) total_count: usize,
    pub(crate) nodes: Vec<T>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Comment {
    author: Option<User>,
    pub(crate) body: String,
}

impl Comment {
    pub(crate) fn author(&self) -> String {
        let login = self
            .author
            .as_ref()
            .map_or("ghost", |user| user.login.as_str());
        match login
            .trim_end_matches("[bot]")
            .to_ascii_lowercase()
            .as_str()
        {
            "coderabbitai" | "coderabbit" => "CodeRabbit".to_owned(),
            _ => format!("@{login}"),
        }
    }

    pub(crate) fn preview(&self) -> &str {
        let mut lines = self.body.lines().map(str::trim).filter(|l| !l.is_empty());
        let first = lines.next().unwrap_or_default();
        if self.author() == "CodeRabbit" && first.contains('·') {
            return lines.next().unwrap_or(first);
        }
        first
    }

    fn prepare(&mut self) {
        if self.author() != "CodeRabbit" {
            return;
        }
        // Skip the duplicated agent instructions, but keep the proposed code.
        static DECORATIONS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"(?is)<!--\s*ai-agent-prompt:start\s*-->.*?<!--\s*ai-agent-prompt:end\s*-->|<picture\b[^>]*>.*?</picture>|</?(?:details|summary)\b[^>]*>|<!--.*?-->"
        ).expect("literal regex")
        });
        let decorated = DECORATIONS.replace_all(&self.body, "");
        let text = decorated.trim();
        self.body = match text.strip_prefix("** ") {
            Some(rest) => format!("**{rest}"),
            None => text.to_owned(),
        };
    }
}

impl Thread {
    pub(crate) fn location(&self) -> String {
        if self.subject_type == "FILE" {
            return "File".into();
        }
        let Some(n) = self.line.or(self.original_line) else {
            return "No line".into();
        };
        let side = match self.diff_side {
            Side::Left => "−",
            Side::Right => "L",
        };
        if let Some(start) = self.start_line.filter(|&start| start < n) {
            format!("{side}{start}–{n}")
        } else {
            format!("{side}{n}")
        }
    }
}

pub(crate) fn parse(raw: &str) -> Result<Vec<Thread>> {
    let mut threads = Vec::new();
    let mut expected = None;
    for mut page in pages(raw)? {
        let value = page
            .pointer_mut("/data/repository/pullRequest/reviewThreads")
            .context("Missing reviews")?
            .take();
        let data: Connection<Thread> = serde_json::from_value(value)?;
        ensure!(data.total_count <= 4000, "Too many review threads");
        ensure!(
            *expected.get_or_insert(data.total_count) == data.total_count,
            "Threads changed while loading. Refresh to retry"
        );
        threads.extend(data.nodes);
    }
    ensure!(
        Some(threads.len()) == expected,
        "Incomplete GitHub review response"
    );
    for thread in &mut threads {
        for comment in &mut thread.comments.nodes {
            comment.prepare();
        }
    }
    Ok(threads)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn keeps_bot_suggestions_and_removes_duplicate_prompt() {
        let mut c=Comment{author:Some(User{login:"coderabbitai[bot]".into()}),
            body:"<!-- generated -->\n**<picture>image</picture> Minor** · Performance\n\n**Check the cache first.**\n```suggestion\nlookup();\n```\n<!-- ai-agent-prompt:start -->hidden<!-- ai-agent-prompt:end -->".into()};
        c.prepare();
        assert_eq!(c.author(), "CodeRabbit");
        assert!(c.body.contains("**Minor** · Performance"));
        assert!(
            c.body.contains("lookup();")
                && !c.body.contains("hidden")
                && !c.body.contains("picture")
        );
        assert_eq!(c.preview(), "**Check the cache first.**");
    }

    #[test]
    fn partial_review_pages_cannot_report_all_resolved() -> Result<()> {
        let make_page = |resolved| -> Value {
            json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"totalCount":2,"nodes":[
                {"path":"a","subjectType":"FILE","diffSide":"RIGHT","isResolved":resolved,"isOutdated":false,
                 "comments":{"totalCount":1,"nodes":[{"author":null,"body":"example"}]}}
            ]}}}}})
        };
        assert!(parse(&json!([make_page(true)]).to_string()).is_err());
        let all = parse(&json!([make_page(true), make_page(false)]).to_string())?;
        assert_eq!(all.iter().filter(|t| !t.is_resolved).count(), 1);
        Ok(())
    }
}
