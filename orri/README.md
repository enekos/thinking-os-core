# Orri

Read Markdown as typeset pages in a Rex pane and edit the same document
in Neovim. The preview follows changes on disk. Try `orri demo` to see
[a sonar example](examples/echoes.md) with two diagrams and an equation.

## Typeset pages and PDF

Install Typst 0.15 or newer and Poppler (`pdftoppm`) for the
page view. On macOS, use `brew install typst poppler`. Orri uses the Kitty
graphics protocol in Rex. Other terminals, missing tools and
`ORRI_VIEW=edit` use the Neovim editor directly. `--line N` goes to that
line in the editor.

| In a typeset view | Action |
| --- | --- |
| Click a link | Follow a wiki, Markdown, heading or web link |
| `]l`, `[l`, Enter | Select the next or previous link, then open it |
| Alt-←, Alt-→ | Go back or forward and restore the reading position |
| Backspace or Ctrl-o, Ctrl-i | Back, forward (Ctrl-i requires a terminal that distinguishes it from Tab) |
| Mouse wheel, `j`, `k` | Scroll in small steps |
| Space or Page Down, Page Up | Scroll one screen down or up |
| Ctrl-d, Ctrl-u | Scroll half a screen down or up |
| `gg`, `G` | Beginning or end |
| `e`, `i` | Open the source in normal or insert mode |
| Esc in the editor | Save and return to the page unless a file conflict needs attention |
| Tab, Shift-Tab or click a tab | Switch documents |
| `p` | Export a PDF beside the Markdown |
| `r` | Refresh, including changed images |
| `q` | Close |

Relative Markdown links and `[[page#Heading|label]]` open in the pane.
Web links open in your browser. The status line shows the destination when
you select a link with the keyboard. Use Alt-← to return from a heading or
another document. A new jump clears forward history.

Export from any terminal with `orri pdf notes.md` or
`orri pdf notes.md out.pdf`. Orri preserves existing PDFs. For text selection
use the exported PDF or the editor. The preview consists of page images.
Standard links remain active in the PDF. Wiki links export as text.

- Typst loads pinned cmarker and MiTeX packages on first use and caches them.
  The Markdown and diagrams stay local. The template uses New Computer Modern.
- Use `$...$` for inline math and `$$...$$` for display math. MiTeX supports
  a subset of LaTeX math. Raw Typst in Markdown comments is disabled.
- Use fenced `mermaid` blocks for flowcharts, sequences, class diagrams and
  other diagrams supported by `mermaid-svg`. Layout can differ from Mermaid
  in a browser. Unrecognized diagrams stay readable as source.
- Relative PNG, JPEG, SVG and WebP files inside the document directory are
  included. External images show their alt text. Orri skips YAML front
  matter and treats MDX as Markdown.
- The private build directory contains only the input, template, assets and
  build outputs. Poppler rasterizes visible pages and their neighbours.
  If typesetting fails Orri returns to the editor with a diagnostic.
  Editing remains available for files over the 2 MiB preview limit.

```mermaid
flowchart LR
  A[Markdown] --> B[Typst]
  B --> C[PDF]
  C --> D[Rex pane]
```

## Standalone

Use a Unix terminal, Rust 1.89 or newer and Neovim 0.10 or newer (0.11 or
newer hides code fences). From the root of thinking-os-core, run

```sh
cargo install --locked --path orri --root ~/.local
orri demo
orri docs/rfc.md
orri docs/rfc.md --line 40
```

From a shell without a terminal inside Rex, such as `! orri demo` in an
agent session, `orri FILE` and `orri demo` open the side pane instead.

Orri opens `.md`, `.markdown` and `.mdx` files that exist. It starts
Neovim with `--clean`, so your plugins and configuration are not loaded.
Set `ORRI_CONFIG=user` to use your own Neovim configuration instead. Orri
then only adds reloading from disk and the pane commands. `ORRI_NVIM` names
another Neovim binary.

| Key | Action |
| --- | --- |
| `q` | Close the pane. Neovim asks first if a document has unsaved changes |
| `i`, `a`, `o` and the rest of Vim | Edit. The line under the cursor shows its Markdown source |
| Ctrl-s | Save. Orri also saves when the pane loses focus |
| Enter | Follow the link under the cursor, or tick a checkbox |
| Tab / Shift-Tab, → / ←, or click a tab | Next or previous open document |
| Backspace | Back to the document you came from |
| Alt-←, Alt-→ | Navigate the Neovim jump list |
| `gO`, `]]` / `[[` | Outline, next or previous heading (Neovim 0.11 or newer) |
| `gs` | Show or hide the Markdown source for the whole document |
| `gw` | Wrap long lines or scroll sideways |
| `g?` | Show the keys |

## What the editor renders

- Headings lose their `#` and get a color per level. Levels 1 and 2 get a band.
- Pipe tables are boxed and padded to equal column widths, following the
  alignment row. Cells are measured as displayed, so `**bold**` and links
  line up. A table wider than the pane keeps its source layout. Press `gw`
  to scroll sideways and box it.
- `- [ ]` and `- [x]` become checkboxes. Bullets vary by depth.
- Quotes get a bar. GitHub callouts such as `> [!NOTE]` get a label.
- Fenced code gets a background and its language in the corner. Neovim
  bundles highlighting for C, Lua, Vim script and Markdown. Other
  languages use plain text. Mermaid diagrams show as source.
- YAML front matter is dimmed between two dotted rules.
- Emphasis, inline code and link targets are hidden by Neovim's Markdown
  grammar. `[[page]]` links open `page.md` from the surrounding wiki or
  git checkout. Relative links open in Orri, web links in the browser and
  `#heading` links jump within the document.

Rendering uses extmarks and never changes the file. Documents over 20,000
lines open as plain Markdown.

## Follow the file

Orri checks the file every second and when the pane gains focus. A change
on disk replaces the view and keeps your place. If you have unsaved edits,
Orri keeps them and shows **changed on disk** in the status line. `:e!`
loads the file and `:w!` keeps your version.

## Panes for agents

In [Rex](https://rex.dev), an agent runs

```sh
orri open docs/rfc.md
```

The first call splits the agent's pane on the right at 45% and leaves
focus in the conversation. Later calls from the same pane add a tab to the
same reader and show it. Closing the reader with `q` lets the next call
create a new split. Outside Rex the command fails with a message and
changes nothing. Pass `--block ID` to anchor another pane.

The [orri skill](../skills/orri/SKILL.md) tells Claude Code when to do this
on its own: when the document is what the task produces, such as an RFC, a
PRD or a design doc. It stays quiet for wiki bookkeeping, READMEs changed
with code and files the agent only reads. `install.sh` links the skill with
the others.

Each reader's Neovim listens on a Unix socket in `~/.cache/orri`, named
after the calling Rex block. `orri open` sends the file path over it and
nothing else. The directory is private to your user.

## Development

Run `make check-orri` from the repository root for formatting, Clippy,
tests and unused-dependency checks. Run `cargo deny check` inside `orri/`
for the dependency policy. In `orri/`, run
`cargo test --locked -- --include-ignored` with the page tools installed to
exercise PDF compilation, Kitty placement, link navigation, scrolling,
editing, reload and pane reuse.
The editor test drives `src/orri.lua` in a
headless Neovim and reports `SKIPPED` when Neovim 0.10 or newer is not on
`PATH`. Set `ORRI_REQUIRE_NVIM=1` to make that a failure, as CI does.
