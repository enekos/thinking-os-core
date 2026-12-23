//! Cached pages keep color roles in ratatui's indexed slots. Resolve only the
//! visible cells, after overlays, so switching themes never rebuilds a diff.
//! Literal RGB foregrounds are reserved for arbitrary GitHub label colors.
use ratatui::{buffer::Buffer, style::Color};
use std::time::Duration;
use terminal_colorsaurus::{Color as TerminalColor, QueryOptions, background_color};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    #[default]
    Dark,
    Light,
}

pub(crate) const BG: Color = Color::Indexed(0);
pub(crate) const PANEL: Color = Color::Indexed(1);
pub(crate) const FOCUS: Color = Color::Indexed(2);
pub(crate) const INK: Color = Color::Indexed(3);
pub(crate) const MUTED: Color = Color::Indexed(4);
pub(crate) const FAINT: Color = Color::Indexed(5);
pub(crate) const RAIL: Color = Color::Indexed(6);
pub(crate) const BLUE: Color = Color::Indexed(7);
pub(crate) const GOLD: Color = Color::Indexed(8);
pub(crate) const GREEN: Color = Color::Indexed(9);
pub(crate) const RED: Color = Color::Indexed(10);
pub(crate) const VIOLET: Color = Color::Indexed(11);
pub(crate) const CYAN: Color = Color::Indexed(12);
pub(crate) const PINK: Color = Color::Indexed(13);
pub(crate) const ADDED: Color = Color::Indexed(14);
pub(crate) const REMOVED: Color = Color::Indexed(15);
pub(crate) const OPEN_HEAD: Color = Color::Indexed(16);
pub(crate) const OPEN_BODY: Color = Color::Indexed(17);
pub(crate) const OLD_HEAD: Color = Color::Indexed(18);
pub(crate) const OLD_BODY: Color = Color::Indexed(19);
pub(crate) const RESOLVED_HEAD: Color = Color::Indexed(20);
pub(crate) const RESOLVED_BODY: Color = Color::Indexed(21);
pub(crate) const REVIEW_BODY: Color = Color::Indexed(22);
pub(crate) const ANCHOR: Color = Color::Indexed(23);

impl Theme {
    /// Query once, before crossterm starts reading keys. The explicit override
    /// skips terminal I/O, including the timeout on a non-responsive terminal.
    pub(crate) fn detect() -> Self {
        if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            return Self::default();
        }
        Self::choose(
            &std::env::var("BEGIRA_THEME").unwrap_or_default(),
            &std::env::var("COLORFGBG").unwrap_or_default(),
            || {
                let mut options = QueryOptions::default();
                options.timeout = Duration::from_millis(150);
                background_color(options).ok()
            },
        )
    }

    fn choose(setting: &str, colors: &str, query: impl FnOnce() -> Option<TerminalColor>) -> Self {
        match setting.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => match query() {
                Some(bg) if bg.perceived_lightness() > 0.5 => Self::Light,
                Some(_) => Self::Dark,
                None => match colors
                    .rsplit(';')
                    .next()
                    .and_then(|v| v.trim().parse::<u8>().ok())
                {
                    // ANSI white, bright white, xterm white and light grays.
                    Some(7 | 15 | 231 | 244..=255) => Self::Light,
                    _ => Self::Dark,
                },
            },
        }
    }

    pub(crate) fn toggle(&mut self) {
        *self = match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        };
    }

    fn color(self, role: Color) -> Color {
        let (dark, light) = match role {
            BG => (0x111620, 0xfafbfd),
            PANEL => (0x1d2534, 0xecf0f6),
            FOCUS => (0x233654, 0xdae9ff),
            INK => (0xe0e7f4, 0x192639),
            MUTED => (0xa8b7cc, 0x455970),
            FAINT => (0x93a5c1, 0x566680),
            RAIL => (0x526581, 0xa2b1c6),
            BLUE => (0x7ebbff, 0x1055ad),
            GOLD => (0xfcc97e, 0x855000),
            GREEN => (0x6ae0a7, 0x066342),
            RED => (0xff8f9c, 0xab263b),
            VIOLET => (0xbea6ff, 0x6941a8),
            CYAN => (0x70dae4, 0x006776),
            PINK => (0xf4a2c1, 0x9b386a),
            ADDED => (0x14322b, 0xddf6e8),
            REMOVED => (0x371e2a, 0xffe4e6),
            OPEN_HEAD => (0x382f28, 0xffedca),
            OPEN_BODY => (0x212024, 0xfff8ea),
            OLD_HEAD => (0x29253e, 0xeee7ff),
            OLD_BODY => (0x1a1b2b, 0xf7f4ff),
            RESOLVED_HEAD => (0x1b2d2f, 0xe0f3ef),
            RESOLVED_BODY => (0x151e26, 0xf0f9f6),
            REVIEW_BODY => (0x151c29, 0xf3f6fb),
            ANCHOR => (0x3c3121, 0xffe9bb),
            _ => return role,
        };
        Color::from_u32(match self {
            Self::Dark => dark,
            Self::Light => light,
        })
    }

    pub(crate) fn paint(self, buffer: &mut Buffer) {
        for cell in &mut buffer.content {
            cell.bg = self.color(cell.bg);
            cell.fg = match cell.fg {
                Color::Rgb(r, g, b) => self.label(r, g, b, cell.bg),
                role => self.color(role),
            };
        }
    }

    /// Preserve the source hue, moving toward black or white only as far
    /// as needed for legible label text on the current row.
    fn label(self, r: u8, g: u8, b: u8, bg: Color) -> Color {
        let end: u8 = if self == Self::Light { 0 } else { 255 };
        let mut color = Color::Rgb(r, g, b);
        for weight in 1..=8 {
            if contrast(color, bg) >= 4.5 {
                break;
            }
            let mix = |v| {
                let value = (u16::from(v) * (8 - weight) + u16::from(end) * weight) / 8;
                u8::try_from(value).unwrap_or(end)
            };
            color = Color::Rgb(mix(r), mix(g), mix(b));
        }
        color
    }
}

fn contrast(a: Color, b: Color) -> f32 {
    fn luminance(color: Color) -> f32 {
        let Color::Rgb(r, g, b) = color else {
            return 0.0;
        };
        let linear = |v| {
            let c = f32::from(v) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
impl Theme {
    pub(crate) fn assert_readable(self, buffer: &Buffer) {
        for cell in &buffer.content {
            if cell.symbol().trim().is_empty() || cell.fg == self.color(RAIL) {
                continue;
            }
            assert!(
                matches!(cell.bg, Color::Rgb(..))
                    && matches!(cell.fg, Color::Rgb(..))
                    && contrast(cell.fg, cell.bg) >= 4.5,
                "{self:?}: {cell:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_skip_queries_and_terminal_replies_win_over_shell_hints() {
        let light = || Some(TerminalColor::rgb(0xffff, 0xfafa, 0xeeee));
        let dark = || Some(TerminalColor::rgb(0x1212, 0x2222, 0x3333));
        assert_eq!(Theme::choose(" Light ", "15;0", || panic!()), Theme::Light);
        assert_eq!(Theme::choose("dark", "0;15", || panic!()), Theme::Dark);
        assert_eq!(Theme::choose("auto", "15;0", light), Theme::Light);
        assert_eq!(Theme::choose("", "0;15", dark), Theme::Dark);
        for hint in ["0;7", "0;default;15", "0;231", "8;250"] {
            assert_eq!(Theme::choose("", hint, || None), Theme::Light);
        }
        for hint in ["", "15;0", "7;8", "bad", "0;999"] {
            assert_eq!(Theme::choose("", hint, || None), Theme::Dark);
        }
    }

    #[test]
    fn text_and_label_colors_contrast_with_their_surfaces() {
        for theme in [Theme::Light, Theme::Dark] {
            for surface in [
                BG,
                PANEL,
                FOCUS,
                ADDED,
                REMOVED,
                ANCHOR,
                REVIEW_BODY,
                OPEN_HEAD,
                OPEN_BODY,
                OLD_HEAD,
                OLD_BODY,
                RESOLVED_HEAD,
                RESOLVED_BODY,
            ] {
                let bg = theme.color(surface);
                for role in [
                    INK, MUTED, FAINT, BLUE, GOLD, GREEN, RED, VIOLET, CYAN, PINK,
                ] {
                    let fg = theme.color(role);
                    assert!(contrast(fg, bg) >= 4.5, "{theme:?} {fg:?} on {bg:?}");
                }
                for (r, g, b) in [
                    (0, 0, 0),
                    (255, 255, 255),
                    (230, 240, 255),
                    (64, 48, 0),
                    (255, 0, 120),
                ] {
                    let color = theme.label(r, g, b, bg);
                    assert!(contrast(color, bg) >= 4.5);
                    if contrast(Color::Rgb(r, g, b), bg) >= 4.5 {
                        assert_eq!(color, Color::Rgb(r, g, b));
                    }
                }
            }
        }
    }
}
