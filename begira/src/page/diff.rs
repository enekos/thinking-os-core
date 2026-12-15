use super::syntax::{Syntax, wrap_code};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;

use super::reviews::ReviewIndex;
use super::{BLUE, GREEN, INK, MUTED, PANEL, Page, RED, VIOLET, clean};
use crate::github::reviews::Side;

const ADDED: Color = Color::Rgb(20, 50, 43);
const REMOVED: Color = Color::Rgb(55, 30, 42);
const MAX_ROWS: usize = 40_000;

fn start(field: &str, sign: char) -> Option<u64> {
    field.strip_prefix(sign)?.split(',').next()?.parse().ok()
}

fn offsets(header: &str) -> Option<(u64, u64)> {
    let mut parts = header.strip_prefix("@@ ")?.split_ascii_whitespace();
    Some((start(parts.next()?, '-')?, start(parts.next()?, '+')?))
}

impl Page {
    pub(super) fn diff(&mut self, data: &str, reviews: &mut ReviewIndex) {
        if data.trim().is_empty() {
            self.rows.push(Line::from("No file changes.".fg(MUTED)));
            return;
        }
        let mut hunk = None;
        let mut before = Syntax::default();
        let mut after = Syntax::default();
        for raw in data.lines() {
            if self.rows.len() >= MAX_ROWS {
                self.rows
                    .push(Line::from("Large diff · remaining lines omitted".fg(RED)));
                break;
            }
            if let Some(paths) = raw.strip_prefix("diff --git ") {
                hunk = None;
                self.rows.push(Line::default());
                let name = paths.split_once(" b/").map_or(paths, |(_, b)| b);
                let name = clean(name);
                let row = self.rows.len();
                self.wrap(Line::from(format!("▾ {name}")).bg(PANEL).fg(BLUE).bold());
                for pos in row..self.rows.len() {
                    self.actions
                        .insert(pos, super::Click::Key(super::KeyCode::Char('f')));
                }
                self.files.push(super::FileChange {
                    row,
                    name,
                    ..Default::default()
                });
                self.inline(reviews, None);
            } else if let Some((old, new)) = offsets(raw) {
                hunk = Some((old, new));
                after = self
                    .files
                    .last()
                    .map(|file| Syntax::file(&file.name))
                    .unwrap_or_default();
                before = after.clone();
                self.wrap(Line::from(clean(raw).fg(VIOLET)));
            } else if let Some((old, new)) = &mut hunk {
                let (left, right) = (*old, *new);
                let (number, sign, fg, bg) = match raw.as_bytes().first() {
                    Some(b'+') => (Some(*new), "+", GREEN, ADDED),
                    Some(b'-') => (Some(*old), "-", RED, REMOVED),
                    Some(b' ') => (Some(*new), " ", INK, super::BG),
                    _ => (None, "", MUTED, super::BG),
                };
                if let Some(file) = self.files.last_mut() {
                    match sign {
                        "+" => file.added += 1,
                        "-" => file.removed += 1,
                        _ => {}
                    }
                }
                if sign != "+" && number.is_some() {
                    *old = old.saturating_add(1);
                }
                if sign != "-" && number.is_some() {
                    *new = new.saturating_add(1);
                }
                let code = raw.get(sign.len()..).unwrap_or_default();
                let gutter = match number {
                    Some(n) if self.width >= 35 => format!("{n:>4} {sign} "),
                    _ => format!("{sign} "),
                };
                let code = clean(&code.replace('\t', "    "));
                let tokens = match sign {
                    "-" => before.line(&code, fg),
                    "+" => after.line(&code, fg),
                    " " => {
                        before.advance(&code);
                        after.line(&code, fg)
                    }
                    _ => vec![code.fg(fg)],
                };
                let prefix = gutter.fg(if sign == " " { MUTED } else { fg });
                self.rows.extend(wrap_code(
                    prefix,
                    tokens,
                    self.width,
                    bg,
                    MAX_ROWS.saturating_sub(self.rows.len()),
                ));
                if self.rows.len() >= MAX_ROWS {
                    self.rows
                        .push(Line::from("Large diff · remaining lines omitted".fg(RED)));
                    return;
                }
                if number.is_some() {
                    if sign != "+" {
                        self.inline(reviews, Some((Side::Left, left)));
                    }
                    if sign != "-" {
                        self.inline(reviews, Some((Side::Right, right)));
                    }
                }
            } else if !raw.starts_with("index ")
                && !raw.starts_with("+++ ")
                && !raw.starts_with("--- ")
            {
                self.wrap(Line::from(clean(raw).fg(MUTED)));
            } else if self.files.is_empty() {
                self.wrap(Line::from(clean(raw).fg(INK)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_headers_from_content_and_wraps_wide_lines() {
        let mut page = Page {
            width: 37,
            ..Page::default()
        };
        page.diff("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -9 +17,2 @@ fn\n--- test\n+++ test\n foo\n+😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀\ndiff --git a/x b/y\nrename from x\nrename to y",&mut ReviewIndex::new(&[],None));
        assert_eq!(page.files.len(), 2);
        let lines = page
            .rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(lines.contains("9 - -- test"));
        assert!(lines.contains("17 + ++ test"));
        assert!(lines.contains("18   foo"));
        assert!(lines.contains("rename to y"));
        assert_eq!(lines.matches('😀').count(), 16);
        assert!(page.rows.iter().all(|l| l.width() <= 37));
    }
    #[test]
    fn diff_keeps_side_specific_comment_state_and_change_backgrounds() {
        let mut page = Page {
            width: 46,
            ..Page::default()
        };
        page.diff("diff --git a/lib.rs b/lib.rs\n@@ -1,2 +1,1 @@\n-/* old\n+let n = 42; // added\n-end */", &mut ReviewIndex::new(&[], None));
        let added = page
            .rows
            .iter()
            .find(|l| l.to_string().contains("let n"))
            .expect("added");
        assert_eq!(added.style.bg, Some(ADDED));
        for (needle, color) in [
            ("let", VIOLET),
            ("42", super::super::GOLD),
            ("// added", MUTED),
        ] {
            assert!(
                added
                    .spans
                    .iter()
                    .any(|s| s.content.contains(needle) && s.style.fg == Some(color)),
                "{added:?}"
            );
        }
        let old = page
            .rows
            .iter()
            .find(|l| l.to_string().contains("end */"))
            .expect("removed");
        assert_eq!(old.style.bg, Some(REMOVED));
        assert!(
            old.spans
                .iter()
                .any(|s| s.content.contains("end") && s.style.fg == Some(MUTED))
        );
    }
}
