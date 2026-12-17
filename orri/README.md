# Orri

Read and edit a Markdown document in a terminal pane. Orri is Neovim with
one bundled Lua file: headings, tables, checklists, quotes, code blocks and
front matter are drawn for reading, and the text is one key away from
editing. Agents use it to put an RFC or PRD beside the conversation.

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
| `gO`, `]]` / `[[` | Outline, next or previous heading (Neovim 0.11 or newer) |
| `gs` | Show or hide the Markdown source for the whole document |
| `gw` | Wrap long lines or scroll sideways |
| `g?` | Show the keys |

## What is rendered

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
for the dependency policy. The renderer test drives `src/orri.lua` in a
headless Neovim and reports `SKIPPED` when Neovim 0.10 or newer is not on
`PATH`. Set `ORRI_REQUIRE_NVIM=1` to make that a failure, as CI does.
