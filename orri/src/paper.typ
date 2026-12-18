#import "@preview/cmarker:0.1.10"
#import "@preview/mitex:0.2.7": mitex

#let ink = rgb("#172c38")
#let accent = rgb("#146b62")
#let muted = rgb("#526970")
#let rule = 0.55pt + rgb("#b4ceca")
#let mono = ("DejaVu Sans Mono", "Menlo")
#set page(
  width: 432pt, height: 612pt, margin: (x: 36pt, top: 36pt, bottom: 46pt),
  fill: white,
  footer: context {
    [#metadata(none)<orri-count>]
    set text(size: 9pt, fill: muted)
    line(length: 100%, stroke: rule)
    v(4pt)
    align(center, counter(page).display("1"))
  },
)
#set text(font: "New Computer Modern", size: 12pt, fill: ink, lang: "en")
#set par(justify: true, leading: .58em, spacing: .86em)
#show math.equation: set text(font: "New Computer Modern Math")
#show heading: set par(justify: false)
#show heading.where(level: 1): it => block(width: 100%, below: 12pt, sticky: true)[
  #text(24pt, weight: "bold", it.body)
  #v(3pt)
  #line(length: 100%, stroke: 1pt + accent)
]
#show heading.where(level: 2): set text(16pt, fill: accent)
#show heading.where(level: 3): set text(13pt)
#show link: set text(fill: accent)
#show quote.where(block: true): it => block(
  inset: (left: 12pt, y: 3pt), stroke: (left: 1.5pt + accent), it.body,
)
#show table: it => align(center, it)
#show table.cell.where(y: 0): set text(weight: "bold")
#show table: set text(size: 10.5pt)
#show table: set par(justify: false)
#set table(
  inset: (x: 5pt, y: 5pt),
  stroke: (x, y) => (bottom: rule, top: none, left: none, right: none),
  fill: (_, y) => if y == 0 { rgb("#e6f2ef") },
)
#show raw: set text(font: mono, size: 9pt)
#show raw.where(block: true): it => block(
  width: 100%, inset: 9pt, radius: 3pt, fill: rgb("#f0f5f5"), breakable: true, it,
)
#let scan = "scan" in sys.inputs
#let files = if scan { (:) } else { json("assets.json") }

#let asset(kind, key, fallback) = {
  if scan { return [#metadata((kind, key)) <orri-asset>] }
  let path = files.at(kind + "/" + key, default: none)
  if path == none { return fallback }
  let pic = image(path, width: 100%)
  layout(size => {
    let h = measure(pic, width: size.width).height
    let limit = if key.trim().starts-with("sequenceDiagram") { 264pt } else { 350pt }
    let width = if h > limit { size.width * (limit / h) } else { size.width }
    align(center, image(path, width: width))
  })
}
#let code(source, lang: none, block: false, ..args) = {
  let original = raw(source, lang: lang, block: block, ..args)
  if block and lang != none and lower(lang) == "mermaid" {
    asset("mermaid", source, original)
  } else { original }
}
#let picture(path, alt: "", ..args) = asset("image", path, text(fill: muted, [#alt]))
// Markdown notes often contain forward references to sections still being written.
#let hyperlink(dest, body: none, ..args) = {
  let caption = args.pos().at(0, default: body)
  if type(dest) == label {
    context {
      if query(dest).len() == 1 { link(dest, caption) }
      else { text(fill: accent, caption) }
    }
  } else if caption == none { link(dest) }
  else { link(dest, caption) }
}
#let (_, body) = cmarker.render-with-metadata(
  read("input.md"), metadata-block: "frontmatter-raw", raw-typst: false,
  math: mitex, task-list-marker: done => if done { [☑] } else { [☐] },
  scope: (raw: code, image: picture, link: hyperlink),
)
// Keep literal examples in code and Mermaid sources untouched.
#let code-font(font) = lower(mono.first()) in font
#show regex("\\[\\[([^\\]\\n]+)\\]\\]"): it => context {
  if code-font(text.font) { return it }
  let parts = it.text.slice(2, -2).split("|")
  let target = parts.first().trim()
  if target == "" { return it }
  let caption = text(parts.last().trim())
  if "reader" in sys.inputs { link("orri-wiki:" + target, caption) }
  else { text(fill: accent, caption) }
}
#show regex("https?://[^\\s)<>\\]]*[a-zA-Z0-9/]"): it => context {
  if code-font(text.font) { return it }
  link(it.text, it)
}
#show link: it => {
  if "reader" not in sys.inputs { return underline(it) }
  counter("orri-link").step()
  let dest = if type(it.dest) == label { "#" + str(it.dest) } else { it.dest }
  // An inline box keeps its marker and text together at a line break.
  show regex("[^\\s/.-]+[./-]*|[./-]+"): run => context {
    let size = measure(run)
    let hit = (dest: dest, width: size.width.pt(), height: size.height.pt())
    box([#metadata(hit)<orri-hit>#run])
  }
  underline(it)
}
#body
