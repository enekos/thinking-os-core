-- Orri: a Markdown reading and editing surface on Neovim.
--
-- Neovim's bundled tree-sitter grammar already hides inline syntax (emphasis
-- markers, link targets, code fences). This file adds the block-level look on
-- top with extmarks: heading bands, boxed tables, bullets, checkboxes, quotes,
-- rules and front matter. The buffer text is never changed by rendering.
local M = {}
_G.Orri = M

local api, fn = vim.api, vim.fn
local uv = vim.uv or vim.loop
local ns = api.nvim_create_namespace('orri')
local ns_frame = api.nvim_create_namespace('orri_frame')
local own_config = vim.g.orri_user_config == 1
local MAX_LINES = 20000
local MAX_TABLE_ROWS = 400
local state = {}
local paper
if not own_config and vim.env.ORRI_PAPER_LUA and vim.env.ORRI_READER and vim.base64
  and vim.env.ORRI_VIEW ~= 'edit' and fn.executable('typst') == 1
  and fn.executable('pdftoppm') == 1 then
  paper = dofile(vim.env.ORRI_PAPER_LUA)
end

local function source()
  return paper and paper.source() or api.nvim_get_current_buf()
end

local function read_page()
  if paper and not vim.bo.modified then paper.read() end
end

local function st(buf)
  local s = state[buf]
  if not s then
    s = { recs = {}, raw = nil, source = false, words = 0, conflict = false }
    state[buf] = s
  end
  return s
end

-- ---------------------------------------------------------------- scanning

local function pipes_of(line)
  local out, i, len = {}, 1, #line
  while i <= len do
    local c = line:byte(i)
    if c == 92 then
      i = i + 1
    elseif c == 124 then
      out[#out + 1] = i
    end
    i = i + 1
  end
  return out
end

local function boxed(line)
  return line ~= nil and line:match('^%s*|.*|%s*$') ~= nil
end

local function is_delim(line)
  return boxed(line) and line:find('-', 1, true) ~= nil and line:match('^[%s|:%-]+$') ~= nil
end

local function is_rule(line)
  if not line:match('^%s?%s?%s?[-*_]') then
    return false
  end
  local s = line:gsub('%s', '')
  return #s >= 3 and (s:match('^%-+$') or s:match('^%*+$') or s:match('^_+$')) ~= nil
end

--- Classify every line. Returns a sparse list keyed by 1-based line number.
function M.scan(lines)
  local recs, n, i = {}, #lines, 1
  if lines[1] == '---' then
    for j = 2, math.min(n, 400) do
      if lines[j] == '---' or lines[j] == '...' then
        for l = 1, j do
          recs[l] = { k = 'front', edge = l == 1 or l == j }
        end
        i = j + 1
        break
      end
    end
  end
  local fence
  while i <= n do
    local line = lines[i]
    if fence then
      local run = line:match('^%s*(' .. fence.char .. '+)%s*$')
      if run and #run >= fence.len then
        recs[i] = { k = 'code', edge = 'close' }
        fence = nil
      else
        recs[i] = { k = 'code', lang = fence.lang }
        fence.lang = nil
      end
    else
      local run, info = line:match('^%s*(```+)([^`]*)$')
      if not run then
        run, info = line:match('^%s*(~~~+)(.*)$')
      end
      local hashes = line:match('^(#+)%s')
      if run then
        local lang = vim.trim(info):match('^%S+')
        fence = { char = run:sub(1, 1), len = #run, lang = lang }
        recs[i] = { k = 'code', edge = 'open', lang = lang }
      elseif hashes and #hashes <= 6 then
        recs[i] = { k = 'head', level = #hashes }
      elseif boxed(line) and is_delim(lines[i + 1]) then
        local t = { first = i }
        local j = i
        while j <= n and j - i < MAX_TABLE_ROWS and boxed(lines[j]) do
          local role = (j == i and 'head') or (j == i + 1 and 'delim') or 'row'
          recs[j] = { k = 'table', t = t, role = role, pipes = pipes_of(lines[j]) }
          j = j + 1
        end
        t.last = j - 1
        i = j - 1
      elseif is_rule(line) then
        recs[i] = { k = 'rule' }
      elseif line:match('^%s*>') then
        recs[i] = { k = 'quote', callout = line:match('^%s*>%s*%[!(%a+)%]') }
      else
        local indent, rest = line:match('^(%s*)[-*+]%s+(.*)$')
        if indent then
          local box = rest:match('^%[([ xX%-])%]%s') or rest:match('^%[([ xX%-])%]$')
          recs[i] = { k = 'item', col = #indent, box = box }
        end
      end
    end
    i = i + 1
  end
  return recs
end

-- Byte columns that tree-sitter conceals, so table cells can be measured the
-- way they are displayed. Keyed by 1-based line, then 1-based byte.
local function concealed(buf, first, last)
  local map = {}
  local ok, parser = pcall(vim.treesitter.get_parser, buf, 'markdown')
  if not ok or not parser then
    return map
  end
  if not pcall(parser.parse, parser, true) then
    return map
  end
  local ok_query, query = pcall(vim.treesitter.query.get, 'markdown_inline', 'highlights')
  if not ok_query or not query then
    return map
  end
  parser:for_each_tree(function(tree, ltree)
    if ltree:lang() ~= 'markdown_inline' then
      return
    end
    for id, node, meta in query:iter_captures(tree:root(), buf, first - 1, last) do
      local hide = meta.conceal or (meta[id] and meta[id].conceal)
      if hide == '' then
        local sr, sc, er, ec = node:range()
        if sr == er then
          local row = map[sr + 1] or {}
          for b = sc + 1, ec do
            row[b] = true
          end
          map[sr + 1] = row
        end
      end
    end
  end)
  return map
end

local function shown_width(line, from, to, hidden)
  if not hidden then
    return fn.strdisplaywidth(line:sub(from, to))
  end
  local keep = {}
  for b = from, to do
    if not hidden[b] then
      keep[#keep + 1] = line:sub(b, b)
    end
  end
  return fn.strdisplaywidth(table.concat(keep))
end

local function measure_tables(buf, lines, recs)
  local seen = {}
  for lnum, rec in pairs(recs) do
    if rec.k == 'table' and not seen[rec.t] then
      seen[rec.t] = true
      local t = rec.t
      local hidden = concealed(buf, t.first, t.last)
      t.widths, t.align = {}, {}
      for l = t.first, t.last do
        local r, line = recs[l], lines[l]
        r.w = {}
        for c = 1, #r.pipes - 1 do
          local from, to = r.pipes[c] + 1, r.pipes[c + 1] - 1
          if r.role == 'delim' then
            local cell = vim.trim(line:sub(from, to))
            local left, right = cell:sub(1, 1) == ':', cell:sub(-1) == ':'
            t.align[c] = (left and right and 'center') or (right and 'right') or 'left'
          else
            r.w[c] = shown_width(line, from, to, hidden[l])
            t.widths[c] = math.max(t.widths[c] or 3, r.w[c])
          end
        end
      end
      t.total = 1
      for _, w in ipairs(t.widths) do
        t.total = t.total + w + 1
      end
      t.indent = #(lines[t.first]:match('^%s*'))
    end
    local _ = lnum
  end
end

-- ---------------------------------------------------------------- painting

local HEAD_ICON = { '', '', '▍ ', '▍ ', '· ', '· ' }
local BULLETS = { '•', '◦', '▪' }
local CALLOUTS = {
  note = { 'ℹ Note', 'OrriNote' },
  tip = { '✦ Tip', 'OrriTip' },
  important = { '◆ Important', 'OrriImportant' },
  warning = { '▲ Warning', 'OrriWarning' },
  caution = { '● Caution', 'OrriCaution' },
}

local function put(buf, row, col, opts, space)
  pcall(api.nvim_buf_set_extmark, buf, space or ns, row, col, opts)
end

local function border(t, left, mid, right)
  local parts = { string.rep(' ', t.indent), left }
  for c, w in ipairs(t.widths) do
    parts[#parts + 1] = string.rep('─', w)
    parts[#parts + 1] = c == #t.widths and right or mid
  end
  return table.concat(parts)
end

local function paint_table(buf, row, line, rec, fits)
  local t = rec.t
  if not fits then
    for _, p in ipairs(rec.pipes) do
      put(buf, row, p - 1, { end_col = p, hl_group = 'OrriTable' })
    end
    return
  end
  if rec.role == 'delim' then
    put(buf, row, t.indent, { end_col = #line, conceal = '' })
    put(buf, row, 0, {
      virt_text = { { border(t, '├', '┼', '┤'), 'OrriTable' } },
      virt_text_win_col = 0,
    })
    return
  end
  for _, p in ipairs(rec.pipes) do
    put(buf, row, p - 1, { end_col = p, conceal = '│', hl_group = 'OrriTable' })
  end
  for c = 1, #rec.pipes - 1 do
    local pad = (t.widths[c] or 0) - (rec.w[c] or 0)
    if pad > 0 then
      local before = 0
      if t.align[c] == 'right' then
        before = pad
      elseif t.align[c] == 'center' then
        before = math.floor(pad / 2)
      end
      if before > 0 then
        put(buf, row, rec.pipes[c], {
          virt_text = { { string.rep(' ', before), 'Normal' } },
          virt_text_pos = 'inline',
        })
      end
      if pad - before > 0 then
        put(buf, row, rec.pipes[c + 1] - 1, {
          virt_text = { { string.rep(' ', pad - before), 'Normal' } },
          virt_text_pos = 'inline',
          right_gravity = false,
        })
      end
    end
  end
  if rec.role == 'head' then
    put(buf, row, 0, { end_col = #line, hl_group = 'OrriTableHead' })
  end
end

local function paint(buf, lnum, line, rec, width)
  local row = lnum - 1
  if rec.k == 'head' then
    local prefix = #line:match('^#+%s+')
    put(buf, row, 0, { end_col = prefix, conceal = '' })
    put(buf, row, 0, {
      virt_text = { { HEAD_ICON[rec.level], 'OrriH' .. rec.level } },
      virt_text_pos = 'inline',
    })
    put(buf, row, 0, { line_hl_group = 'OrriH' .. rec.level .. 'Line' })
  elseif rec.k == 'code' then
    put(buf, row, 0, { line_hl_group = 'OrriCode' })
    if rec.edge then
      put(buf, row, 0, { end_col = #line, conceal = '' })
    elseif rec.lang then
      put(buf, row, 0, {
        virt_text = { { ' ' .. rec.lang .. ' ', 'OrriCodeLang' } },
        virt_text_pos = 'right_align',
      })
    end
  elseif rec.k == 'front' then
    put(buf, row, 0, { line_hl_group = 'OrriFront' })
    if rec.edge then
      put(buf, row, 0, {
        virt_text = { { string.rep('┄', width), 'OrriFront' } },
        virt_text_win_col = 0,
      })
    else
      local key = line:match('^%s*[%w_%-]+:')
      if key then
        put(buf, row, 0, { end_col = #key, hl_group = 'OrriFrontKey' })
      end
    end
  elseif rec.k == 'rule' then
    put(buf, row, 0, {
      virt_text = { { string.rep('─', width), 'OrriRule' } },
      virt_text_win_col = 0,
    })
  elseif rec.k == 'quote' then
    local lead = line:match('^[%s>]*')
    for col in lead:gmatch('()>') do
      put(buf, row, col - 1, { virt_text = { { '▎', 'OrriQuote' } }, virt_text_pos = 'overlay' })
    end
    local callout = rec.callout and CALLOUTS[rec.callout:lower()]
    if callout then
      local from, to = line:find('%[!%a+%]')
      put(buf, row, from - 1, { end_col = to, conceal = '' })
      put(buf, row, from - 1, { virt_text = { callout }, virt_text_pos = 'inline' })
    end
  elseif rec.k == 'item' then
    if rec.box then
      local from, to = line:find('[-*+]%s+%[.%]', rec.col + 1)
      local done = rec.box == 'x' or rec.box == 'X'
      local glyph = (done and '☑') or (rec.box == '-' and '◪') or '☐'
      put(buf, row, from - 1, {
        end_col = to,
        conceal = glyph,
        hl_group = done and 'OrriDone' or 'OrriTodo',
      })
      if done then
        put(buf, row, to, { end_col = #line, hl_group = 'OrriDoneText' })
      end
    else
      local depth = math.floor(fn.strdisplaywidth(line:sub(1, rec.col)) / 2) % #BULLETS
      put(buf, row, rec.col, {
        virt_text = { { BULLETS[depth + 1], 'OrriBullet' } },
        virt_text_pos = 'overlay',
      })
    end
  end
end

local function text_width(buf)
  local win = fn.bufwinid(buf)
  if win == -1 then
    return 80, true
  end
  local info = fn.getwininfo(win)[1]
  return math.max(20, info.width - info.textoff), vim.wo[win].wrap
end

local function paint_row(buf, lnum, line)
  local s = st(buf)
  local rec = s.recs[lnum]
  if not rec or s.source or lnum == s.raw then
    return
  end
  local width, wrap = text_width(buf)
  if rec.k == 'table' then
    paint_table(buf, lnum - 1, line, rec, not wrap or rec.t.total + rec.t.indent <= width)
  else
    paint(buf, lnum, line, rec, width)
  end
end

local function paint_frames(buf, recs, lines)
  local width, wrap = text_width(buf)
  for lnum, rec in pairs(recs) do
    local t = rec.t
    if rec.k == 'table' and (not wrap or t.total + t.indent <= width) then
      if lnum == t.first then
        put(buf, lnum - 1, 0, {
          virt_lines = { { { border(t, '┌', '┬', '┐'), 'OrriTable' } } },
          virt_lines_above = true,
        }, ns_frame)
      end
      if lnum == t.last then
        put(buf, lnum - 1, 0, {
          virt_lines = { { { border(t, '└', '┴', '┘'), 'OrriTable' } } },
        }, ns_frame)
      end
    end
  end
  local _ = lines
end

-- The line under the cursor shows its source while it is being edited.
local function raw_line(buf)
  if api.nvim_get_current_buf() ~= buf then
    return nil
  end
  local mode = api.nvim_get_mode().mode:sub(1, 1)
  if mode == 'n' or mode == 'c' then
    return nil
  end
  return api.nvim_win_get_cursor(0)[1]
end

function M.render(buf)
  buf = buf or api.nvim_get_current_buf()
  if not api.nvim_buf_is_valid(buf) or vim.bo[buf].filetype ~= 'markdown' then
    return
  end
  local s = st(buf)
  api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  api.nvim_buf_clear_namespace(buf, ns_frame, 0, -1)
  local lines = api.nvim_buf_get_lines(buf, 0, -1, false)
  local words = 0
  for _, line in ipairs(lines) do
    for _ in line:gmatch('[%w\128-\255]+') do
      words = words + 1
    end
  end
  s.words = words
  if s.source or #lines > MAX_LINES then
    s.recs = {}
    return
  end
  s.recs = M.scan(lines)
  measure_tables(buf, lines, s.recs)
  s.raw = raw_line(buf)
  for lnum in pairs(s.recs) do
    paint_row(buf, lnum, lines[lnum])
  end
  paint_frames(buf, s.recs, lines)
end

local function follow_cursor(buf)
  local s = st(buf)
  local raw = raw_line(buf)
  if raw == s.raw then
    return
  end
  local old = s.raw
  s.raw = raw
  if raw then
    api.nvim_buf_clear_namespace(buf, ns, raw - 1, raw)
  end
  if old and old <= api.nvim_buf_line_count(buf) then
    api.nvim_buf_clear_namespace(buf, ns, old - 1, old)
    paint_row(buf, old, api.nvim_buf_get_lines(buf, old - 1, old, false)[1] or '')
  end
end

--- Kinds per line, for tests: `{ [3] = 'head', ... }`.
function M.kinds(lines)
  local out = {}
  for lnum, rec in pairs(M.scan(lines)) do
    out[lnum] = rec.k .. (rec.edge and rec.k == 'code' and ':' .. rec.edge or '')
  end
  return out
end

-- ---------------------------------------------------------------- opening

--- Show `path` in this Neovim. Called by `orri open` over the server socket.
function M.open(path, line)
  if paper then
    if path ~= api.nvim_buf_get_name(source()) then paper.remember() end
    paper.edit()
  end
  if api.nvim_get_mode().mode:sub(1, 1) ~= 'n' then
    vim.cmd('stopinsert')
    api.nvim_feedkeys(api.nvim_replace_termcodes('<C-\\><C-n>', true, false, true), 'n', false)
  end
  local ok, err = pcall(vim.cmd.edit, fn.fnameescape(path))
  if not ok then
    return 'error: ' .. tostring(err)
  end
  if line and line > 0 then
    pcall(api.nvim_win_set_cursor, 0, { math.min(line, api.nvim_buf_line_count(0)), 0 })
    vim.cmd('normal! zt')
  else
    read_page()
  end
  vim.cmd('redraw')
  return 'ok'
end

local function wiki_root(dir)
  local hit = vim.fs.find({ 'graph', '.git' }, { path = dir, upward = true, limit = 1 })[1]
  return hit and vim.fs.dirname(hit) or dir
end

local function slug(text)
  return (text:lower():gsub('[^%w%s%-_]', ''):gsub('%s', '-'))
end

local function link_at_cursor()
  local line = api.nvim_get_current_line()
  local col = api.nvim_win_get_cursor(0)[2] + 1
  for from, target, to in line:gmatch('()%[%[([^%]]+)%]%]()') do
    if col >= from and col < to then
      return { dest = 'orri-wiki:' .. vim.trim(target:match('^[^|]*')) }
    end
  end
  for from, dest, to in line:gmatch('()%b[]%(([^%)%s]+)[^%)]*%)()') do
    if col >= from and col < to then
      return { dest = dest }
    end
  end
  for from, url, to in line:gmatch('()(https?://[^%s>%)%]]+)()') do
    if col >= from and col < to then
      return { dest = url }
    end
  end
  return nil
end

local function decode(s)
  return (s:gsub('%%(%x%x)', function(hex) return string.char(tonumber(hex, 16)) end))
end

-- Resolve from the Markdown document even when the current buffer is a
-- rendered page. Local navigation never passes a destination to a shell.
function M.resolve(doc, dest)
  if type(dest) ~= 'string' or dest:find('%c') then return end
  local scheme = (dest:match('^(%a[%w+.%-]*):') or ''):lower()
  if scheme == 'https' or scheme == 'http' or scheme == 'mailto' then
    vim.ui.open(dest)
    return
  end
  local wiki = scheme == 'orri-wiki'
  if scheme ~= '' and not wiki then return nil, 'Unsupported link scheme' end
  if wiki then dest = dest:sub(11) end
  local name, fragment = dest:match('^([^#]*)#?(.*)$')
  name, fragment = decode(name), decode(fragment)
  if name:find('%c') or fragment:find('%c') then return nil, 'Invalid link' end
  local dir, path = vim.fs.dirname(doc), doc
  if name ~= '' then
    if wiki then
      name = vim.trim(name)
      if not name:lower():match('%.md$') then name = name .. '.md' end
      if name:find('[*?%[%]{}`$\\]') then return nil, 'Invalid wiki link' end
      local root = wiki_root(dir)
      path = uv.fs_realpath(dir .. '/' .. name)
      for _, prefix in ipairs({ '', '*/', '*/*/' }) do
        if path then break end
        path = fn.globpath(root, prefix .. name, false, true)[1]
      end
    else
      path = name:sub(1, 1) == '/' and name or dir .. '/' .. name
    end
    path = path and uv.fs_realpath(path)
    local stat = path and uv.fs_stat(path)
    if not stat or stat.type ~= 'file' then return nil, 'Missing ' .. name end
    local ext = fn.fnamemodify(path, ':e'):lower()
    if ext ~= 'md' and ext ~= 'markdown' and ext ~= 'mdx' then
      if vim.tbl_contains({ 'pdf', 'png', 'jpg', 'jpeg', 'webp' }, ext) then
        vim.ui.open(path)
        return
      end
      return nil, 'Unsupported file type'
    end
  end
  if wiki then fragment = vim.trim(fragment):gsub('%s+', '-') end
  return { path = path, anchor = fragment ~= '' and fn.tolower(fragment) or nil }
end

local function follow(link)
  local doc = api.nvim_buf_get_name(0)
  local target, err = M.resolve(doc, link.dest)
  if err then vim.notify(err, vim.log.levels.WARN) end
  if not target then return end
  if target.path ~= doc then vim.cmd.edit(fn.fnameescape(target.path)) end
  if target.anchor then
    for lnum, text in ipairs(api.nvim_buf_get_lines(0, 0, -1, false)) do
      local title = text:match('^#+%s+(.-)%s*$')
      if title and slug(title) == slug(target.anchor) then
        vim.cmd("normal! m'")
        api.nvim_win_set_cursor(0, { lnum, 0 })
        return
      end
    end
    vim.notify('No heading #' .. target.anchor, vim.log.levels.WARN)
  end
end

-- Documents opened in this pane, in the order they arrived.
local function docs()
  local out = {}
  for _, buf in ipairs(api.nvim_list_bufs()) do
    if vim.bo[buf].buflisted and vim.bo[buf].filetype == 'markdown' then
      out[#out + 1] = buf
    end
  end
  return out
end

local function position(buf)
  local all = docs()
  for index, other in ipairs(all) do
    if other == buf then
      return index, #all
    end
  end
  return nil, #all
end

--- Step to the next (1) or previous (-1) open document, wrapping around.
function M.cycle(step)
  local all = docs()
  local index = position(source())
  if not index or #all < 2 then
    return
  end
  M.pick(all[(index - 1 + step) % #all + 1])
end

--- Jump to a document from its tab. Also the tab bar's click handler.
function M.pick(buf)
  if api.nvim_buf_is_valid(buf) and buf ~= source() then
    if paper then paper.remember(); paper.edit() end
    api.nvim_set_current_buf(buf)
    read_page()
  end
end

--- The tab bar: one clickable tab per open document.
function M.tabs()
  local current, parts = source(), {}
  for _, buf in ipairs(docs()) do
    local name = fn.fnamemodify(api.nvim_buf_get_name(buf), ':t:r'):gsub('%%', '%%%%')
    local mark = vim.bo[buf].modified and ' ●' or ''
    local hl = buf == current and '%#OrriTabOn#' or '%#OrriTab#'
    parts[#parts + 1] = string.format('%s%%%d@v:lua.Orri.pick@ %s%s %%X', hl, buf, name, mark)
  end
  return table.concat(parts) .. '%#OrriTabFill#'
end

local function show_tabs()
  vim.o.showtabline = #docs() > 1 and 2 or 0
  vim.cmd('redrawtabline')
end

local function toggle_task()
  local line = api.nvim_get_current_line()
  local from, to, box = line:find('^%s*[-*+]%s+%[([ xX])%]')
  if not from then
    return false
  end
  local row = api.nvim_win_get_cursor(0)[1] - 1
  api.nvim_buf_set_text(0, row, to - 2, row, to - 1, { box == ' ' and 'x' or ' ' })
  return true
end

function M.enter()
  local link = link_at_cursor()
  if link then
    follow(link)
  elseif not toggle_task() then
    api.nvim_feedkeys(api.nvim_replace_termcodes('<CR>', true, false, true), 'n', false)
  end
end

-- ---------------------------------------------------------------- chrome

local KEYS = {
  { 'q', 'close the pane' },
  { 'i  a  o', 'edit; the line under the cursor shows its source' },
  { 'Ctrl-s', 'save (also saved when the pane loses focus)' },
  { 'Enter', 'follow the link or tick the checkbox under the cursor' },
  { 'Tab', 'next open document;  Shift-Tab  ←  →  or click a tab' },
  { 'Backspace', 'back to the document you came from' },
  { 'gO', 'outline;  ]]  [[  next or previous heading' },
  { 'gs', 'show or hide the Markdown source' },
  { 'gw', 'wrap long lines or scroll sideways (wide tables)' },
  { 'g?', 'this help' },
}

function M.help()
  local lines = { ' Orri', '' }
  if paper then
    vim.list_extend(lines, {
      '  e          edit the Markdown in Neovim',
      '  Esc        save and return to the typeset view',
      '  j k Space  scroll down, up or one screen',
      '  p          save PDF beside the Markdown',
      '  r          refresh the typeset view',
      '  Click      follow a link, or use ]l / [l and Enter',
      '  Alt ← / →  back / forward (also Ctrl-o / Ctrl-i)',
      '',
    })
  end
  for _, key in ipairs(KEYS) do
    local pad = string.rep(' ', 10 - fn.strdisplaywidth(key[1]))
    lines[#lines + 1] = '  ' .. key[1] .. pad .. ' ' .. key[2]
  end
  local width = 0
  for _, line in ipairs(lines) do
    width = math.max(width, fn.strdisplaywidth(line))
  end
  local buf = api.nvim_create_buf(false, true)
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  local win = api.nvim_open_win(buf, true, {
    relative = 'editor',
    style = 'minimal',
    border = 'rounded',
    width = math.min(width + 2, vim.o.columns - 4),
    height = #lines,
    row = math.max(0, math.floor((vim.o.lines - #lines) / 2) - 1),
    col = math.max(0, math.floor((vim.o.columns - width) / 2) - 1),
  })
  for _, key in ipairs({ 'q', '<Esc>', 'g?', '<CR>' }) do
    vim.keymap.set('n', key, function()
      pcall(api.nvim_win_close, win, true)
    end, { buffer = buf, nowait = true })
  end
end

function M.status()
  local status = paper and paper.status()
  if status then return status end
  local buf = api.nvim_get_current_buf()
  local s = st(buf)
  local name, dir = fn.expand('%:t'), fn.pathshorten(fn.expand('%:~:h'))
  if name == '' then
    name, dir = '[new]', ''
  end
  local left = ' %#OrriStatusName#' .. name:gsub('%%', '%%%%') .. '%*'
  if s.conflict then
    left = left .. '  %#OrriStatusWarn#changed on disk · :e! load · :w! keep%*'
  elseif vim.b[buf].orri_warning then
    return left .. '  %#OrriStatusWarn#' .. vim.b[buf].orri_warning:gsub('%%', '%%%%') .. '%*'
  elseif vim.bo[buf].modified then
    left = left .. '  %#OrriStatusWarn#● unsaved%*'
  end
  if paper then return left .. '%=Esc save & read · Ctrl-s save · q close ' end
  local minutes = math.max(1, math.floor(s.words / 220 + 0.5))
  local right = string.format('%d words · %d min', s.words, minutes)
  if s.source then
    right = 'source · ' .. right
  end
  if vim.o.columns >= 80 and not s.conflict then
    right = right .. '   q close · i edit · g? keys'
  end
  return left .. '  %<' .. dir:gsub('%%', '%%%%') .. '%=' .. right .. ' '
end

local function palette()
  local dark = vim.o.background == 'dark'
  local c = dark
      and {
        h = { '#7aa2f7', '#bb9af7', '#7dcfff', '#9ece6a', '#e0af68', '#a9b1d6' },
        band = { '#1f2a48', '#2a2440' },
        code = '#1e2030',
        dim = '#565f89',
        key = '#737aa2',
        line = '#3b4261',
        link = '#73daca',
        raw = '#ff9e64',
        green = '#9ece6a',
        yellow = '#e0af68',
        red = '#f7768e',
        blue = '#7aa2f7',
        purple = '#bb9af7',
      }
    or {
      h = { '#2e7de9', '#9854f1', '#007197', '#587539', '#8c6c3e', '#6172b0' },
      band = { '#dfe7fb', '#ece3fb' },
      code = '#eef0f4',
      dim = '#8990b3',
      key = '#6172b0',
      line = '#c4c8da',
      link = '#118c74',
      raw = '#b15c00',
      green = '#587539',
      yellow = '#8c6c3e',
      red = '#f52a65',
      blue = '#2e7de9',
      purple = '#9854f1',
    }
  local function hl(name, spec)
    api.nvim_set_hl(0, name, spec)
  end
  for level = 1, 6 do
    hl('OrriH' .. level, { fg = c.h[level], bold = true })
    hl('OrriH' .. level .. 'Line', { bg = c.band[level] })
    hl('@markup.heading.' .. level .. '.markdown', { fg = c.h[level], bold = true })
  end
  hl('OrriCode', { bg = c.code })
  hl('OrriCodeLang', { fg = c.dim, bg = c.code, italic = true })
  hl('OrriFront', { fg = c.dim })
  hl('OrriFrontKey', { fg = c.key })
  hl('OrriRule', { fg = c.line })
  hl('OrriQuote', { fg = c.dim })
  hl('OrriBullet', { fg = c.blue })
  hl('OrriTodo', { fg = c.yellow })
  hl('OrriDone', { fg = c.green })
  hl('OrriDoneText', { fg = c.dim })
  hl('OrriTable', { fg = c.line })
  hl('OrriTableHead', { bold = true })
  hl('OrriNote', { fg = c.blue, bold = true })
  hl('OrriTip', { fg = c.green, bold = true })
  hl('OrriImportant', { fg = c.purple, bold = true })
  hl('OrriWarning', { fg = c.yellow, bold = true })
  hl('OrriCaution', { fg = c.red, bold = true })
  hl('OrriStatusName', { bold = true })
  hl('OrriTabOn', { fg = c.h[1], bg = c.band[1], bold = true })
  hl('OrriTab', { fg = c.dim, bg = 'NONE' })
  hl('OrriTabFill', { bg = 'NONE' })
  hl('OrriStatusWarn', { fg = c.yellow })
  hl('@markup.raw.markdown_inline', { fg = c.raw })
  hl('@markup.link.label.markdown_inline', { fg = c.link, underline = true })
  hl('@markup.link.markdown_inline', { fg = c.dim })
  hl('@markup.quote.markdown', { italic = true })
  hl('@markup.strong.markdown_inline', { bold = true })
  hl('@markup.italic.markdown_inline', { italic = true })
  hl('@markup.strikethrough.markdown_inline', { strikethrough = true, fg = c.dim })
  hl('Conceal', { fg = c.dim })
  for _, name in ipairs({ 'Normal', 'NormalNC', 'FoldColumn', 'SignColumn', 'EndOfBuffer' }) do
    hl(name, { bg = 'NONE' })
  end
  hl('StatusLine', { fg = c.dim, bg = 'NONE' })
  hl('StatusLineNC', { fg = c.dim, bg = 'NONE' })
end

local function look(win)
  local wo = vim.wo[win]
  wo.wrap = true
  wo.linebreak = true
  wo.breakindent = true
  wo.breakindentopt = 'list:-1'
  wo.conceallevel = 2
  wo.concealcursor = 'nc'
  wo.number = false
  wo.relativenumber = false
  wo.signcolumn = 'no'
  wo.foldcolumn = '1'
  wo.cursorline = false
  wo.list = false
  wo.spell = false
end

local function keys(buf)
  local function map(mode, lhs, rhs, desc)
    vim.keymap.set(mode, lhs, rhs, { buffer = buf, silent = true, nowait = true, desc = desc })
  end
  if paper then
    local function preview()
      vim.cmd('silent! checktime ' .. buf)
      if not st(buf).conflict then paper.read() end
    end
    map('n', '<Esc>', preview, 'Save and return to the typeset view')
    map('i', '<Esc>', function()
      vim.cmd.stopinsert()
      vim.schedule(function() if api.nvim_get_current_buf() == buf then preview() end end)
    end, 'Save and return to the typeset view')
  end
  map('n', 'q', '<Cmd>confirm qall<CR>', 'Close the pane')
  map('n', '<CR>', M.enter, 'Follow a link or tick a checkbox')
  for _, lhs in ipairs({ '<Tab>', '<Right>' }) do
    map('n', lhs, function()
      M.cycle(1)
    end, 'Next document')
  end
  for _, lhs in ipairs({ '<S-Tab>', '<Left>' }) do
    map('n', lhs, function()
      M.cycle(-1)
    end, 'Previous document')
  end
  map('n', '<M-Left>', '<C-o>', 'Jump back')
  map('n', '<M-Right>', '<C-i>', 'Jump forward')
  map('n', '<BS>', '<Cmd>silent! buffer #<CR>', 'Previous document')
  map({ 'n', 'i' }, '<C-s>', '<Cmd>silent update<CR>', 'Save')
  map('n', 'g?', M.help, 'Keys')
  map('n', 'gs', function()
    local s = st(buf)
    s.source = not s.source
    vim.wo.conceallevel = s.source and 0 or 2
    M.render(buf)
  end, 'Show or hide the Markdown source')
  map('n', 'gw', function()
    vim.wo.wrap = not vim.wo.wrap
    M.render(buf)
  end, 'Wrap or scroll sideways')
  vim.keymap.set({ 'n', 'x' }, 'j', "v:count == 0 ? 'gj' : 'j'", { buffer = buf, expr = true })
  vim.keymap.set({ 'n', 'x' }, 'k', "v:count == 0 ? 'gk' : 'k'", { buffer = buf, expr = true })
end

-- ---------------------------------------------------------------- lifecycle

local group = api.nvim_create_augroup('orri', { clear = true })

local function live_reload()
  vim.o.autoread = true
  api.nvim_create_autocmd('FileChangedShell', {
    group = group,
    callback = function(ev)
      local keep = vim.bo[ev.buf].modified and vim.v.fcs_reason ~= 'deleted'
      st(ev.buf).conflict = keep
      vim.v.fcs_choice = (vim.v.fcs_reason == 'deleted' and '') or (keep and '') or 'reload'
    end,
  })
  api.nvim_create_autocmd({ 'FileChangedShellPost', 'BufWritePost', 'BufReadPost' }, {
    group = group,
    callback = function(ev)
      if ev.event ~= 'FileChangedShellPost' then
        st(ev.buf).conflict = false
      end
      if paper and ev.event == 'FileChangedShellPost' then
        -- A hidden document is reloaded in a temporary window.
        vim.schedule(function() paper.changed(ev.buf) end)
      end
      if not own_config then
        M.render(ev.buf)
      end
      vim.cmd('redrawstatus')
    end,
  })
  api.nvim_create_autocmd({ 'FocusGained', 'BufEnter' }, {
    group = group,
    command = 'silent! checktime',
  })
  local timer = uv.new_timer()
  timer:start(1000, 1000, vim.schedule_wrap(function()
    if fn.getcmdwintype() == '' and api.nvim_get_mode().mode:sub(1, 1) ~= 'c' then
      vim.cmd('silent! checktime ' .. source())
    end
  end))
  api.nvim_create_autocmd('VimLeavePre', {
    group = group,
    callback = function()
      timer:stop()
      timer:close()
    end,
  })
end

local function autosave()
  api.nvim_create_autocmd('FocusLost', {
    group = group,
    callback = function(ev)
      local bo = vim.bo[ev.buf]
      if bo.modified and bo.buftype == '' and fn.expand('%') ~= '' and not st(ev.buf).conflict then
        vim.cmd('silent! update')
      end
    end,
  })
end

local function setup()
  live_reload()
  if own_config then
    return
  end
  if fn.has('nvim-0.10') == 0 then
    vim.notify('Orri needs Neovim 0.10 or newer for the rendered view', vim.log.levels.WARN)
    return
  end
  vim.filetype.add({
    pattern = {
      ['.*%.[mM][dD][xX]?'] = 'markdown',
      ['.*%.[mM][aA][rR][kK][dD][oO][wW][nN]'] = 'markdown',
    },
  })
  vim.o.termguicolors = true
  vim.o.laststatus = 2
  vim.o.showmode = true
  vim.o.ruler = false
  vim.o.showcmd = false
  vim.o.hidden = true
  vim.o.swapfile = false
  vim.o.mouse = 'a'
  vim.o.scrolloff = 3
  vim.o.updatetime = 300
  vim.o.fillchars = 'eob: ,fold: '
  vim.o.statusline = '%!v:lua.Orri.status()'
  vim.o.tabline = '%!v:lua.Orri.tabs()'
  api.nvim_create_autocmd({ 'BufAdd', 'BufDelete', 'BufEnter', 'BufWritePost', 'TextChanged', 'InsertLeave' }, {
    group = group,
    callback = vim.schedule_wrap(show_tabs),
  })
  vim.opt.shortmess:append('I')
  palette()
  autosave()
  if paper and not vim.env.ORRI_START_EDIT then
    api.nvim_create_autocmd('VimEnter', { group = group, once = true, callback = vim.schedule_wrap(read_page) })
  end
  api.nvim_create_autocmd({ 'ColorScheme', 'OptionSet' }, {
    group = group,
    callback = function(ev)
      if ev.event == 'ColorScheme' or ev.match == 'background' then
        palette()
      end
    end,
  })
  api.nvim_create_autocmd('FileType', {
    group = group,
    pattern = 'markdown',
    callback = function(ev)
      pcall(vim.treesitter.start, ev.buf, 'markdown')
      keys(ev.buf)
      vim.bo[ev.buf].textwidth = 0
      M.render(ev.buf)
    end,
  })
  api.nvim_create_autocmd('BufWinEnter', {
    group = group,
    callback = function(ev)
      if vim.bo[ev.buf].filetype == 'markdown' then
        look(api.nvim_get_current_win())
        M.render(ev.buf)
      end
    end,
  })
  api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI', 'VimResized', 'WinResized' }, {
    group = group,
    callback = function(ev)
      local buf = ev.event:match('Resized') and api.nvim_get_current_buf() or ev.buf
      M.render(buf)
    end,
  })
  api.nvim_create_autocmd({ 'CursorMoved', 'CursorMovedI', 'ModeChanged' }, {
    group = group,
    callback = function()
      local buf = api.nvim_get_current_buf()
      if vim.bo[buf].filetype == 'markdown' then
        follow_cursor(buf)
      end
    end,
  })
  api.nvim_create_autocmd('BufWipeout', {
    group = group,
    callback = function(ev)
      state[ev.buf] = nil
    end,
  })
end

setup()
return M
