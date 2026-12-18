// Evaluated in the same project as the page images. All positions are in
// points, from the top left. A wrapped link can have hits on several pages.
(
  pages: query(<orri-count>).len(),
  headings: query(heading).filter(h => h.has("label")).map(h => {
    let pos = h.location().position()
    (str(h.label), pos.page, pos.y.pt())
  }),
  links: query(<orri-hit>).map(h => {
    let pos = h.location().position()
    let id = counter("orri-link").at(h.location()).first()
    (id: id, page: pos.page, x: pos.x.pt(), y: pos.y.pt(), ..h.value)
  }),
)
