//! Highlight the original line before wrapping it. Old and new hunk lines
//! must never share multiline comment or string state.
use super::{BLUE, GOLD, GREEN, INK, MUTED, RED, VIOLET};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use std::sync::LazyLock;
use synoptic::{Highlighter, TokOpt};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default, Clone)]
pub(super) struct Syntax(Mode);

#[derive(Default, Clone)]
enum Mode {
    #[default]
    Plain,
    One(Box<Highlighter>),
    Component(Box<Component>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Markup,
    Script,
    Style,
}

/// Svelte, Vue and Astro files hold three languages. Each keeps its own
/// multiline state and sees only its own lines.
#[derive(Clone)]
struct Component {
    markup: Highlighter,
    script: Highlighter,
    style: Highlighter,
    /// Astro fences its script with `---` instead of a tag.
    fenced: bool,
    /// A hunk can start anywhere, so the zone is unknown until a tag says.
    zone: Option<Zone>,
    line: Zone,
}

impl Component {
    fn new(fenced: bool) -> Self {
        Self {
            markup: MARKUP.clone(),
            script: SCRIPT.clone(),
            style: built_in("scss").unwrap_or_else(|| Highlighter::new(4)),
            fenced,
            zone: None,
            line: Zone::Markup,
        }
    }

    /// Tags open and close a zone on their own line, which reads as markup.
    fn place(&mut self, code: &str) -> Zone {
        let text = code.trim();
        if self.fenced && text == "---" {
            self.zone = Some(match self.zone {
                Some(Zone::Script) => Zone::Markup,
                _ => Zone::Script,
            });
            return Zone::Markup;
        }
        if text.contains("</script>") || text.contains("</style>") {
            self.zone = Some(Zone::Markup);
            return Zone::Markup;
        }
        if text.starts_with("<script") {
            self.zone = Some(Zone::Script);
            return Zone::Markup;
        }
        if text.starts_with("<style") {
            self.zone = Some(Zone::Style);
            return Zone::Markup;
        }
        self.zone.unwrap_or_else(|| guess(text))
    }

    fn part(&mut self, zone: Zone) -> &mut Highlighter {
        match zone {
            Zone::Markup => &mut self.markup,
            Zone::Script => &mut self.script,
            Zone::Style => &mut self.style,
        }
    }
}

/// Best effort for a hunk that starts inside an unknown block.
fn guess(text: &str) -> Zone {
    static STYLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"^(?:[.#&][\w-].*[{,]|:(?:root|global|host)\b.*|@(?:media|keyframes|import|font-face|supports|layer|apply|use|include|mixin)\b.*|[a-z-]+\s*:\s*[^;{}]+;)$",
        )
        .expect("literal regex")
    });
    let markup = text.is_empty()
        || text.starts_with('<')
        || ["{#", "{:", "{/", "{@", "{{"]
            .iter()
            .any(|open| text.starts_with(open))
        || text.ends_with('>') && !text.ends_with("=>");
    if markup {
        Zone::Markup
    } else if STYLE.is_match(text) {
        Zone::Style
    } else {
        Zone::Script
    }
}

fn built_in(ext: &str) -> Option<Highlighter> {
    synoptic::from_extension(ext, 4).filter(|s| !s.atom_def.is_empty())
}

/// Bound retained token state and skip minified lines.
fn feed(syntax: &mut Highlighter, code: &str) -> bool {
    if code.len() > 2048 || syntax.atoms.len() >= 2048 || syntax.tokens.len() > 32_768 {
        syntax.run(&[]);
        if code.len() > 2048 {
            return false;
        }
    }
    syntax.append(code);
    true
}

impl Syntax {
    /// Many files are named for their role, not their language.
    pub(super) fn file(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or_default().to_lowercase();
        let ext = name.rsplit('.').next().unwrap_or_default();
        let settings = path.contains(".vscode/") || path.contains(".devcontainer/");
        let language = match name.as_str() {
            _ if name.starts_with("dockerfile") || name.starts_with("containerfile") => {
                "dockerfile"
            }
            _ if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") => "env",
            "justfile" | ".justfile" => "makefile",
            "cargo.lock" | "poetry.lock" | "uv.lock" | "pipfile" => "toml",
            "yarn.lock" | ".clang-format" | ".yamllint" => "yaml",
            "gemfile" | "rakefile" | "podfile" | "brewfile" | "vagrantfile" | "fastfile" => "rb",
            ".gitconfig" | ".gitmodules" | ".npmrc" | ".yarnrc" | ".editorconfig" => "ini",
            ".gitignore" | ".dockerignore" | ".prettierignore" | ".eslintignore" | ".npmignore"
            | "codeowners" | ".gitattributes" | ".profile" | ".bash_profile" | ".bashrc"
            | ".zshrc" | ".envrc" => "sh",
            ".eslintrc" | ".babelrc" | ".prettierrc" | ".swcrc" => "jsonc",
            "cmakelists.txt" => "cmake",
            "go.mod" | "go.work" => "go",
            _ if ext == "json"
                && (settings || name.starts_with("tsconfig") || name.starts_with("jsconfig")) =>
            {
                "jsonc"
            }
            _ => ext,
        };
        Self::new(language)
    }

    /// A file extension, or the tag after a Markdown fence.
    pub(super) fn new(language: &str) -> Self {
        let tag = language.to_ascii_lowercase();
        let ext = match tag.as_str() {
            "svelte" | "vue" => return Self(Mode::Component(Box::new(Component::new(false)))),
            "astro" => return Self(Mode::Component(Box::new(Component::new(true)))),
            "zin" => return Self(Mode::One(Box::new(ZIN.clone()))),
            "lean" | "lean4" => return Self(Mode::One(Box::new(LEAN.clone()))),
            "mermaid" | "mmd" => return Self(Mode::One(Box::new(MERMAID.clone()))),
            "hbs" | "handlebars" | "mustache" | "ejs" | "njk" | "liquid" | "erb" | "twig"
            | "jinja" | "j2" => return Self(Mode::One(Box::new(MARKUP.clone()))),
            "rust" | "rhai" | "ron" => "rs",
            "typescript" => "ts",
            "javascript" | "node" | "es6" | "snap" => "js",
            "python" | "bzl" | "star" | "bazel" | "pyx" => "py",
            "shell" | "shellscript" | "console" | "bats" | "ksh" | "command" => "sh",
            "kotlin" => "kt",
            "csharp" | "c#" => "cs",
            "golang" => "go",
            "c++" | "inl" | "tpp" | "ino" => "cpp",
            "objective-c" | "objectivec" => "objc",
            "docker" => "dockerfile",
            "make" | "just" => "makefile",
            "terraform" | "nomad" => "hcl",
            "mdx" => "md",
            "svg" | "plist" | "xsd" | "xsl" | "xslt" | "xaml" | "iml" | "resx" => "xml",
            "jsonl" | "ndjson" | "avsc" | "webmanifest" | "ipynb" | "tfstate" | "geojson"
            | "map" => "json",
            "code-workspace" => "jsonc",
            "tpl" | "gotmpl" => "yaml",
            "pcss" | "postcss" => "css",
            "postgres" | "postgresql" | "pgsql" | "psql" | "mysql" | "sqlite" | "ddl" => "sql",
            "prisma" => "graphql",
            "properties" | "conf" | "service" | "timer" | "socket" | "desktop" => "ini",
            "elixir" => "ex",
            "haskell" => "hs",
            "ocaml" => "ml",
            "erlang" => "erl",
            "clojure" => "clj",
            "fsharp" | "f#" => "fs",
            "julia" => "jl",
            "powershell" | "pwsh" => "ps1",
            "latex" => "tex",
            "protobuf" => "proto",
            other => other,
        };
        Self(built_in(ext).map_or(Mode::Plain, |syntax| Mode::One(Box::new(syntax))))
    }

    /// Whether the last line reached a highlighter.
    pub(super) fn advance(&mut self, code: &str) -> bool {
        match &mut self.0 {
            Mode::Plain => false,
            Mode::One(syntax) => feed(syntax, code),
            Mode::Component(parts) => {
                let zone = parts.place(code);
                parts.line = zone;
                feed(parts.part(zone), code)
            }
        }
    }

    pub(super) fn line(&mut self, code: &str, fallback: Color) -> Vec<Span<'static>> {
        if !self.advance(code) {
            return vec![code.to_string().fg(fallback)];
        }
        let syntax = match &self.0 {
            Mode::Plain => return vec![code.to_string().fg(fallback)],
            Mode::One(syntax) => syntax.as_ref(),
            Mode::Component(parts) => match parts.line {
                Zone::Markup => &parts.markup,
                Zone::Script => &parts.script,
                Zone::Style => &parts.style,
            },
        };
        let Some(y) = syntax.atoms.len().checked_sub(1) else {
            return vec![code.to_string().fg(fallback)];
        };
        syntax
            .line(y, code)
            .into_iter()
            .map(|token| match token {
                TokOpt::None(text) => text.fg(INK),
                TokOpt::Some(text, kind) => match kind.as_str() {
                    "keyword" | "tag" | "macro" => text.fg(VIOLET).bold(),
                    "function" | "key" | "header" | "heading" | "link" => text.fg(BLUE),
                    "struct" | "namespace" | "reference" => text.fg(Color::Rgb(112, 218, 228)),
                    "string" | "character" | "insertion" => text.fg(GREEN),
                    "digit" | "boolean" | "attribute" => text.fg(GOLD),
                    "comment" => text.fg(MUTED).italic(),
                    "deletion" => text.fg(RED),
                    "operator" => text.fg(Color::Rgb(244, 162, 193)),
                    _ => text.fg(INK),
                },
            })
            .collect()
    }
}

/// HTML with Svelte blocks and directives, Vue bindings and `{{ }}` templates.
static MARKUP: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.bounded("comment", "<!--", "-->", false);
    syntax.bounded("comment", r"\{\{!--", r"--\}\}", false);
    syntax.bounded("string", r#"=\s*(")"#, "\"", false);
    syntax.bounded("string", r"=\s*(')", "'", false);
    syntax.keyword("keyword", r"\{\{?[#:/@]\s*([a-z]+)");
    syntax.keyword("struct", r"</?([A-Z][\w.]*|[a-z]+:[a-z]+)");
    syntax.keyword("keyword", r"</?([a-z][\w.-]*)|<!([A-Za-z][\w-]*)");
    syntax.keyword(
        "function",
        r"\b((?:on|bind|class|use|transition|in|out|animate|style|let|client|set|is):[\w$|.-]+)",
    );
    syntax.keyword("function", r"\s([@:#][\w.:-]+|v-[\w:.-]+)");
    syntax.keyword("attribute", r"\b([A-Za-z_][\w.-]*)\s*=");
    syntax.keyword(
        "reference",
        r"&(?:#[0-9]+|#[xX][\da-fA-F]+|[A-Za-z][A-Za-z0-9]+);",
    );
    syntax.keyword("digit", r"\b\d+(?:\.\d+)?\b");
    syntax.keyword("operator", r"\{\{|\}\}|=>|[{}=|]");
    syntax.keyword("tag", r"</|/>|<!|[<>]");
    syntax
});

/// TypeScript with Svelte runes and Vue compiler macros.
static SCRIPT: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.keyword(
        "macro",
        r"\$(?:state|derived|props|effect|bindable|inspect|host)\b|^\s*(\$:)|\b(?:defineProps|defineEmits|defineExpose|defineModel|defineOptions|defineSlots|withDefaults)\b",
    );
    if let Some(ts) = built_in("ts") {
        syntax.atom_def.extend(ts.atom_def);
    }
    syntax
});

/// zin reads as prose: declarations, then connectives, then types.
static ZIN: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.keyword("comment", r"#.*$");
    syntax.bounded("string", "\"", "\"", true);
    syntax.keyword(
        "function",
        r"^\s*(?:action|on|define|share|receive)\s+([A-Za-z_]\w*)",
    );
    syntax.keyword("struct", r"^\s*(?:type|component|channel)\s+([A-Za-z_]\w*)");
    syntax.keyword(
        "keyword",
        r"^\s*(system|include|explore|state|always|never|action|scenario|type|define|component|channel|share|on|receive|send|expect|whenever|interchangeable|known violation)\b",
    );
    syntax.keyword("key", r"^\s*([A-Za-z_]\w*)\s*:");
    syntax.keyword(
        "struct",
        r"\b(?:set of|list of|one of|a record|record|map from|map)\b",
    );
    syntax.keyword("boolean", r"\b(?:true|false|nothing)\b");
    syntax.keyword(
        "keyword",
        r"\b(?:only when|or else|at most|at least|exactly once|in order|can never|can reach|must reach|may stop|any state|alone can never cause|never take|refusal of|goes from|by agent|known violation)\b",
    );
    syntax.keyword(
        "operator",
        r"\b(?:is|initially|becomes|and|or|not|implies|in|to|from|of|as|by|if|then|else|matches|some|every|each|satisfies|where|between|holds|delivers|message|states|must|can|reach|when)\b",
    );
    syntax.keyword("digit", r"-?\b\d+\b");
    syntax.keyword("operator", r"\.\.|<=|>=|[<>+*/-]");
    syntax
});

static LEAN: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.bounded("comment", r"/-", r"-/", false);
    syntax.keyword("comment", r"--.*$");
    syntax.bounded("string", "\"", "\"", true);
    syntax.keyword(
        "attribute",
        r"@\[[^\]]*\]|#(?:eval|check|print|reduce|guard)\b",
    );
    syntax.keyword(
        "function",
        r"\b(?:theorem|lemma|def|abbrev|instance|structure|inductive|class|axiom|opaque)\s+([\w.'!?]+)",
    );
    syntax.keyword(
        "keyword",
        r"\b(?:theorem|lemma|def|abbrev|instance|structure|inductive|class|axiom|opaque|example|namespace|section|end|open|import|variable|universe|where|extends|deriving|mutual|private|protected|noncomputable|partial|unsafe|macro|syntax|notation|fun|match|with|do|let|have|show|from|if|then|else|for|in|return|by|at|calc|termination_by|decreasing_by)\b",
    );
    syntax.keyword(
        "macro",
        r"\b(?:sorry|simp|exact|intro|intros|apply|rw|rfl|omega|decide|cases|induction|constructor|unfold|refine|obtain|rcases|aesop|linarith|norm_num|trivial|contradiction|assumption|specialize|use|ext|funext|congr|split|exists)\b",
    );
    syntax.keyword(
        "struct",
        r"\b(?:Prop|Type|Sort|Nat|Int|Bool|String|List|Array|Option|Unit|Fin|Set)\b",
    );
    syntax.keyword("boolean", r"\b(?:true|false|True|False)\b");
    syntax.keyword("digit", r"\b\d+(?:\.\d+)?\b");
    syntax.keyword("operator", r"[→←↔∀∃λ¬∧∨≤≥≠∈∉⊆×⟨⟩]|:=|=>|->|<-|\|");
    syntax
});

static MERMAID: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.keyword("comment", "%%.*");
    syntax.bounded("string", "\"", "\"", true);
    syntax.keyword("keyword", r"\b(graph|flowchart|subgraph|end|sequenceDiagram|participant|actor|as|loop|alt|else|opt|par|and|note|classDiagram|stateDiagram|erDiagram|pie|direction|style|classDef|class|title|LR|TD|TB|BT|RL)\b");
    syntax.keyword("operator", r"<?[-=.]+[>ox]*|[|:]");
    syntax.keyword("attribute", r"\|([^|]+)\|");
    syntax.keyword("function", r"([a-zA-Z_]\w*)[\[({]");
    syntax
});

/// Code uses fixed columns. Keep indentation and the diff gutter on
/// continuation rows, even when a token itself straddles the boundary.
pub(super) fn wrap_code(
    prefix: Span<'static>,
    tokens: Vec<Span<'static>>,
    width: u16,
    background: Color,
    limit: usize,
) -> Vec<Line<'static>> {
    let pad = prefix.width();
    let room = usize::from(width).saturating_sub(pad).max(2);
    let mut line = Line::from(prefix).bg(background);
    let mut rows = Vec::new();
    let mut used = 0;
    for token in tokens {
        let mut run = String::new();
        for glyph in token.content.graphemes(true) {
            if used + glyph.width() > room {
                append(&mut line, std::mem::take(&mut run), token.style);
                rows.push(line);
                if rows.len() >= limit {
                    return rows;
                }
                line = Line::from(" ".repeat(pad)).bg(background);
                used = 0;
            }
            run.push_str(glyph);
            used += glyph.width();
        }
        append(&mut line, run, token.style);
    }
    rows.push(line);
    rows
}

fn append(line: &mut Line<'static>, text: String, style: Style) {
    if !text.is_empty() {
        line.push_span(Span::styled(text, style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::{PANEL, Page};

    #[test]
    fn highlighting_preserves_source_and_does_not_bleed_across_fences() {
        for (tag, code) in [
            ("typescript", "const value: number = 42; // result"),
            ("python", "def greet(name): return 'héllo'"),
            ("rs", "let x = foo(42, \"東京\"); // test"),
            ("mermaid", "flowchart LR; A[Hello] --> B[World]"),
            ("yaml", "name: dev # comment"),
            ("sql", "SELECT id FROM people WHERE id = 1"),
            ("zin", "  only when balance + amount <= 20"),
            ("lean", "theorem add_zero (n : Nat) : n + 0 = n := by simp"),
            ("svelte", "<Button on:click={save} disabled>Save</Button>"),
            ("hbs", "<li class=\"row\">{{#if done}}ok{{/if}}</li>"),
            ("rhai", "let total = price * 2; // doubled"),
            ("jsonl", "{\"id\": 1, \"ok\": true}"),
        ] {
            let tokens = Syntax::new(tag).line(code, INK);
            let line = Line::from(tokens);
            assert_eq!(line.to_string(), code);
            assert!(
                line.spans.iter().any(|s| s.style.fg != Some(INK)),
                "{tag}: {line:?}"
            );
        }
        let mut page = Page {
            width: 48,
            ..Page::default()
        };
        page.markdown("```rust\n/* old\n```\n\n```rust\nlet name = \"Cache\";\n```");
        let line = page
            .rows
            .iter()
            .find(|r| r.to_string().contains("Cache"))
            .expect("code");
        assert_eq!(line.style.bg, Some(PANEL));
        assert!(
            line.spans
                .iter()
                .any(|s| s.content == "let" && s.style.fg == Some(VIOLET))
        );
        assert!(
            line.spans
                .iter()
                .any(|s| s.content.contains("Cache") && s.style.fg == Some(GREEN))
        );
    }

    fn kinds(syntax: &mut Syntax, code: &str) -> Vec<(String, Color)> {
        let tokens = syntax.line(code, INK);
        assert_eq!(Line::from(tokens.clone()).to_string(), code);
        tokens
            .into_iter()
            .filter_map(|s| Some((s.content.trim().to_owned(), s.style.fg?)))
            .filter(|(text, _)| !text.is_empty())
            .collect()
    }

    fn has(tokens: &[(String, Color)], text: &str, color: Color) -> bool {
        tokens.iter().any(|(t, c)| t == text && *c == color)
    }

    #[test]
    fn components_switch_between_script_style_and_markup() {
        let cyan = Color::Rgb(112, 218, 228);
        let mut svelte = Syntax::file("src/routes/+page.svelte");
        let open = kinds(&mut svelte, "<script lang=\"ts\">");
        assert!(
            has(&open, "script", VIOLET) && has(&open, "lang", GOLD),
            "{open:?}"
        );
        let rune = kinds(&mut svelte, "  let count: number = $state(0); // clicks");
        assert!(
            has(&rune, "let", VIOLET) && has(&rune, "$state", VIOLET),
            "{rune:?}"
        );
        assert!(
            has(&rune, "0", GOLD) && has(&rune, "// clicks", MUTED),
            "{rune:?}"
        );
        // A comment left open in the script must not swallow the markup.
        kinds(&mut svelte, "  /* unfinished");
        kinds(&mut svelte, "</script>");
        let block = kinds(&mut svelte, "{#each items as item (item.id)}");
        assert!(has(&block, "each", VIOLET), "{block:?}");
        let tag = kinds(
            &mut svelte,
            "  <Row on:click={open} class=\"wide\" {item} />",
        );
        assert!(
            has(&tag, "Row", cyan) && has(&tag, "on:click", BLUE),
            "{tag:?}"
        );
        assert!(
            has(&tag, "class", GOLD) && has(&tag, "\"wide\"", GREEN),
            "{tag:?}"
        );
        kinds(&mut svelte, "<style>");
        let rule = kinds(&mut svelte, "  .wide { color: #ff0000; }");
        assert!(rule.iter().any(|(_, c)| *c != INK), "{rule:?}");

        // A hunk from the middle of a file has no tag to go by.
        let mut hunk = Syntax::file("App.vue");
        let code = kinds(
            &mut hunk,
            "const total = computed(() => props.items.length)",
        );
        assert!(has(&code, "const", VIOLET), "{code:?}");
        let markup = kinds(
            &mut hunk,
            "<li v-for=\"item in items\" :key=\"item.id\">{{ item.name }}</li>",
        );
        assert!(
            has(&markup, "li", VIOLET) && has(&markup, "v-for", BLUE),
            "{markup:?}"
        );
        assert_eq!(guess(".card:hover {"), Zone::Style);
        assert_eq!(guess("margin-top: 4px;"), Zone::Style);
        assert_eq!(guess("items.map((item) => item.id)"), Zone::Script);

        let mut astro = Syntax::file("src/pages/index.astro");
        kinds(&mut astro, "---");
        let import = kinds(&mut astro, "import Layout from '../layouts/Layout.astro';");
        assert!(has(&import, "import", VIOLET), "{import:?}");
        kinds(&mut astro, "---");
        let page = kinds(&mut astro, "<Layout title=\"Home\"><slot /></Layout>");
        assert!(
            has(&page, "Layout", cyan) && has(&page, "slot", VIOLET),
            "{page:?}"
        );
    }

    #[test]
    fn zin_reads_declarations_connectives_and_types() {
        let cyan = Color::Rgb(112, 218, 228);
        let pink = Color::Rgb(244, 162, 193);
        let mut zin = Syntax::file("examples/account.zin");
        let system = kinds(&mut zin, "system \"Bank account\" # the model");
        assert!(has(&system, "system", VIOLET) && has(&system, "\"Bank account\"", GREEN));
        assert!(has(&system, "# the model", MUTED), "{system:?}");
        let field = kinds(&mut zin, "  status: one of open, closed initially open");
        assert!(
            has(&field, "status", BLUE) && has(&field, "one of", cyan),
            "{field:?}"
        );
        assert!(has(&field, "initially", pink), "{field:?}");
        let action = kinds(&mut zin, "action deposit(amount: 1..5)");
        assert!(
            has(&action, "action", VIOLET) && has(&action, "deposit", BLUE),
            "{action:?}"
        );
        assert!(
            has(&action, "1", GOLD) && has(&action, "..", pink),
            "{action:?}"
        );
        let guard = kinds(&mut zin, "  only when balance + amount <= 20");
        assert!(
            has(&guard, "only when", VIOLET) && has(&guard, "<=", pink),
            "{guard:?}"
        );
        let effect = kinds(&mut zin, "  status is closed implies balance is 0");
        assert!(
            has(&effect, "is", pink) && has(&effect, "implies", pink),
            "{effect:?}"
        );
    }

    #[test]
    fn files_named_for_their_role_find_a_language() {
        for path in [
            "Dockerfile.dev",
            "deploy/api.dockerfile",
            ".env.local",
            "Justfile",
            "Cargo.lock",
            ".github/CODEOWNERS",
            ".gitignore",
            "tsconfig.build.json",
            ".vscode/settings.json",
            "icons/logo.svg",
            "schema/user.avsc",
            "docs/guide.mdx",
            "rules/no-await.rhai",
            "proofs/Basic.lean",
            "prisma/schema.prisma",
            "charts/api/templates/deployment.tpl",
            "views/mail.hbs",
            "BUILD.bazel",
            "__snapshots__/list.test.ts.snap",
            "web/App.svelte",
            "spec/order.zin",
        ] {
            assert!(!matches!(Syntax::file(path).0, Mode::Plain), "{path}");
        }
        for path in ["LICENSE", "notes.txt", "image.png"] {
            assert!(matches!(Syntax::file(path).0, Mode::Plain), "{path}");
        }
    }

    #[test]
    fn minified_lines_are_plain_and_reset_multiline_state() {
        let mut syntax = Syntax::new("rust");
        syntax.advance("/*");
        let huge = "x".repeat(4096);
        assert_eq!(syntax.line(&huge, RED), vec![huge.fg(RED)]);
        assert!(
            syntax
                .line("let a = 1;", INK)
                .iter()
                .any(|s| s.style.fg == Some(VIOLET))
        );
    }
}
