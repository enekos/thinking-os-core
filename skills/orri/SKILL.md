---
name: orri
description: Show a Markdown document in a Neovim side pane with `orri open FILE` when that document is the main thing the task produces or revises — an RFC, PRD, TEP, design doc, spec, proposal, plan or report the owner will read and edit. Open it yourself, without being asked, once the first draft is on disk. Never for wiki bookkeeping, code memory, READMEs or changelogs touched in passing, CLAUDE.md, or files you only read.
---

# Orri

`orri open FILE` shows a Markdown file in a Rex pane to the right of the
conversation. With Typst and Poppler installed, Rex shows typeset pages
with Mermaid diagrams and LaTeX math. Press `e` to edit in Neovim, Esc to
save and read, or `p` to export a PDF. Focus stays in the conversation.
The pane follows changes on disk.

## When to open a pane

Open one, unprompted, when **the document is the work**:

- The task is to write or substantially revise an RFC, PRD, TEP, design doc,
  spec, proposal, plan, postmortem, audit report or similar.
- The owner asks to see, review or co-edit a Markdown document.

Do not open one when the document is a by-product:

- Wiki bookkeeping: project pages, task/attempt/test records, logs, briefings,
  ingests, index or view files.
- A README, changelog or doc comment updated as part of a code change.
- Instructions and configuration: `CLAUDE.md`, `AGENTS.md`, skills.
- A file you read for context, or a short note the reply can carry inline.

If unsure, do not open it. One wrong pane costs more attention than a path in
the reply.

## How

1. Write the first complete draft to disk. Orri refuses files that do not
   exist and anything that is not `.md`, `.markdown` or `.mdx`.
2. Run `orri open path/to/doc.md` once. Use `--line N` for a specific line in the editor.
3. Keep editing the file normally. Do not run `orri open` again for the same
   document.
4. A second document in the same task joins the same pane as a tab.
   Open at most the few documents the owner must read.

The owner may edit in the pane. Orri saves on Ctrl-s and when the pane loses
focus. **Read the file again before each later edit** and build on what is
there; never restore your earlier text over theirs.

`orri open` fails outside Rex ("Not inside Rex") or when `orri` is not
installed. Carry on without the pane and give the path in the reply.
