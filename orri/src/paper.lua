-- Paper is an unlisted scratch buffer. Its rows carry Kitty Unicode
-- placeholders, so Neovim handles clipping, scrolling and the mouse.
local P = {}
local api, fn = vim.api, vim.fn
local ns = api.nvim_create_namespace('orri_paper')
local active
local program = vim.env.ORRI_READER
local placeholder = fn.nr2char(0x10eeee)
-- Row/column indexes from the Kitty graphics protocol, Unicode 6.0.
local marks = {}
for hex in ([[
0305 030D 030E 0310 0312 033D 033E 033F 0346 034A 034B 034C 0350 0351 0352 0357
035B 0363 0364 0365 0366 0367 0368 0369 036A 036B 036C 036D 036E 036F 0483 0484
0485 0486 0487 0592 0593 0594 0595 0597 0598 0599 059C 059D 059E 059F 05A0 05A1
05A8 05A9 05AB 05AC 05AF 05C4 0610 0611 0612 0613 0614 0615 0616 0617 0657 0658
0659 065A 065B 065D 065E 06D6 06D7 06D8 06D9 06DA 06DB 06DC 06DF 06E0 06E1 06E2
06E4 06E7 06E8 06EB 06EC 0730 0732 0733 0735 0736 073A 073D 073F 0740 0741 0743
0745 0747 0749 074A 07EB 07EC 07ED 07EE 07EF 07F0 07F1 07F3 0816 0817 0818 0819
081B 081C 081D 081E 081F 0820 0821 0822 0823 0825 0826 0827 0829 082A 082B 082C
082D 0951 0953 0954 0F82 0F83 0F86 0F87 135D 135E 135F 17DD 193A 1A17 1A75 1A76
1A77 1A78 1A79 1A7A 1A7B 1A7C 1B6B 1B6D 1B6E 1B6F 1B70 1B71 1B72 1B73 1CD0 1CD1
1CD2 1CDA 1CDB 1CE0 1DC0 1DC1 1DC3 1DC4 1DC5 1DC6 1DC7 1DC8 1DC9 1DCB 1DCC 1DD1
1DD2 1DD3 1DD4 1DD5 1DD6 1DD7 1DD8 1DD9 1DDA 1DDB 1DDC 1DDD 1DDE 1DDF 1DE0 1DE1
1DE2 1DE3 1DE4 1DE5 1DE6 1DFE 20D0 20D1 20D4 20D5 20D6 20D7 20DB 20DC 20E1 20E7
20E9 20F0 2CEF 2CF0 2CF1 2DE0 2DE1 2DE2 2DE3 2DE4 2DE5 2DE6 2DE7 2DE8 2DE9 2DEA
2DEB 2DEC 2DED 2DEE 2DEF 2DF0 2DF1 2DF2 2DF3 2DF4 2DF5 2DF6 2DF7 2DF8 2DF9 2DFA
2DFB 2DFC 2DFD 2DFE 2DFF A66F A67C A67D A6F0 A6F1 A8E0 A8E1 A8E2 A8E3 A8E4 A8E5
]]):gmatch('%x+') do
  marks[#marks + 1] = fn.nr2char(tonumber(hex, 16))
end

local function send(data)
  local msg = '\27_G' .. data .. '\27\\'
  if api.nvim_ui_send then
    api.nvim_ui_send(msg)
  else
    io.stdout:write(msg)
    io.stdout:flush()
  end
end

local function current(p)
  return active == p and api.nvim_get_current_buf() == p.buf
end

function P.source()
  return active and active.source or api.nvim_get_current_buf()
end

local function page_at(p, line)
  return math.min(p.count, 1 + math.floor(math.max(0, line - 1) / p.stride))
end

function P.status()
  if not active then return end
  local p = active
  local name = fn.fnamemodify(p.path, ':t'):gsub('%%', '%%%%')
  local pos = p.count and string.format('%d / %d', page_at(p, fn.line('.')), p.count) or 'Typesetting…'
  if p.selected then
    return ' Enter  ' .. p.links[p.selected].dest:gsub('%%', '%%%%') .. '%= [l / ]l '
  end
  if p.message then return ' ' .. p.message:gsub('%%', '%%%%') end
  local hint = api.nvim_win_get_width(0) >= 86 and 'Alt ←/→ history · ' or ''
  return ' %#OrriStatusName#' .. name .. '%*  ' .. pos .. '%=' .. hint .. 'e edit · p PDF · q close '
end

local function release(p, n)
  local page = p.pages[n]
  if not page then return end
  p.pages[n] = nil
  if page.job then page.job:kill(15) end
  if page.id then send(('a=d,d=I,i=%d,q=2'):format(page.id)) end
  if api.nvim_buf_is_valid(p.buf) then
    api.nvim_buf_clear_namespace(p.buf, ns, (n - 1) * p.stride, n * p.stride)
  end
  fn.delete(page.file)
end

local function clear(p)
  for n in pairs(p.pages) do release(p, n) end
end

local function close(p)
  if active ~= p then return end
  active = nil
  if p.count then
    vim.b[p.source].orri_position = (fn.line('w0') - 1) / p.stride
    clear(p)
  end
  if p.pdf then fn.delete(p.pdf) end
end

function P.edit()
  if not active then return end
  local p = active
  close(p)
  api.nvim_set_current_buf(p.source)
end

local function fail(p, reason)
  if not current(p) then return end
  P.edit()
  local msg = (reason or ''):match('[^\r\n]+') or 'could not render'
  vim.b[p.source].orri_warning = msg:sub(1, 120)
  vim.cmd('redrawstatus')
end

local function place(p, n, page)
  local id = 0x4F0000 + page.slot
  page.id = id
  local group = 'OrriPage' .. page.slot
  api.nvim_set_hl(0, group, { fg = id, nocombine = true })
  send(('a=T,U=1,t=f,f=100,q=2,i=%d,c=%d,r=%d;%s'):format(
    id, p.width, p.stride - 1, vim.base64.encode(page.file)))
  for row, text in ipairs(p.grid) do
    api.nvim_buf_set_extmark(p.buf, ns, (n - 1) * p.stride + row - 1, 0, {
      virt_text = { { text, group } }, virt_text_win_col = p.margin,
    })
  end
end

-- Keep only visible pages and their neighbours. A slot owns one terminal
-- image, one PNG and at most one rasterizer. Late callbacks cannot reuse it.
local function visible(p)
  if not current(p) or not p.count then return end
  local top = page_at(p, fn.line('w0'))
  local bottom = page_at(p, fn.line('w$'))
  local first, last = math.max(1, top - 1), math.min(p.count, bottom + 2)
  local used, jobs = {}, 0
  for n, page in pairs(p.pages) do
    if n < first or n > last then
      release(p, n)
    else
      used[page.slot] = true
      if page.job then jobs = jobs + 1 end
    end
  end
  -- Paint the viewport before speculating about neighbouring pages.
  local order = {}
  for n = top, bottom do order[#order + 1] = n end
  if bottom < last then order[#order + 1] = bottom + 1 end
  if first < top then order[#order + 1] = first end
  if bottom + 1 < last then order[#order + 1] = last end
  for _, n in ipairs(order) do
    if jobs >= 2 then break end
    if not p.pages[n] then
      jobs = jobs + 1
      local slot = 1
      while used[slot] do slot = slot + 1 end
      used[slot] = true
      local prefix = fn.tempname()
      local page = { slot = slot, file = prefix .. '.png' }
      p.pages[n] = page
      page.job = vim.system({
        'pdftoppm', '-f', tostring(n), '-l', tostring(n), '-singlefile',
        '-scale-to', '1870', '-png', p.pdf, prefix,
      }, { timeout = 10000 }, vim.schedule_wrap(function(result)
        page.job = nil
        if not current(p) or p.pages[n] ~= page then
          fn.delete(page.file)
        elseif result.code ~= 0 or fn.filereadable(page.file) == 0 then
          fail(p, result.stderr)
        else
          place(p, n, page)
          visible(p)
        end
      end))
    end
  end
end

-- Store positions in page units so history still works after a resize.
local back, forward = {}, {}
local function position(p)
  if not p.count then return p.start or 0 end
  return (fn.line('w0') - 1) / p.stride
end

local function push(stack, p)
  if #stack == 100 then table.remove(stack, 1) end
  stack[#stack + 1] = { path = p.path, position = position(p) }
end

function P.remember()
  if not active then return end
  push(back, active)
  forward = {}
end

local function seek(p, top)
  local limit = math.max(1, p.count * p.stride - api.nvim_win_get_height(0) + 1)
  top = math.min(limit, math.max(1, top))
  fn.winrestview({ topline = top, lnum = top, col = 0 })
  visible(p)
end

local function jump(p, offset)
  p.motion, p.selected = nil, nil
  seek(p, 1 + math.floor(offset * p.stride + 0.5))
end

local function visit(p, target)
  if target.path == p.path then
    jump(p, target.position)
  else
    P.edit()
    local buf = fn.bufadd(target.path)
    vim.bo[buf].buflisted = true
    api.nvim_set_current_buf(buf)
    if not vim.bo[buf].modified then P.read(target) end
  end
end

local function travel(p, from, to)
  while #from > 0 do
    local entry = table.remove(from)
    if fn.filereadable(entry.path) == 1 then
      push(to, p)
      visit(p, entry)
      return
    end
  end
end

local function follow(p, dest)
  local target, err = Orri.resolve(p.path, dest)
  if err then vim.notify(err, vim.log.levels.WARN) end
  if not target then return end
  if target.path == p.path and target.anchor and not p.headings[target.anchor] then
    vim.notify('Missing heading #' .. target.anchor, vim.log.levels.WARN)
    return
  end
  target.position = target.path == p.path and p.headings[target.anchor] or 0
  P.remember()
  visit(p, target)
end

local function index_links(p, data)
  p.headings, p.links, p.hits, p.selected = {}, {}, {}, nil
  for _, h in ipairs(data.headings) do
    p.headings[h[1]] = h[2] - 1 + math.max(0, h[3] - 24) / 612
  end
  for _, hit in ipairs(data.links) do
    -- Each link is one keyboard stop and can have several clickable lines.
    local last = p.hits[#p.hits]
    if not last or last.id ~= hit.id then p.links[#p.links + 1] = hit end
    if last and last.id == hit.id and last.page == hit.page
      and math.abs(last.y - hit.y) < 2 and math.abs(hit.x - last.x - last.width) < 12 then
      last.width = hit.x + hit.width - last.x
    else
      p.hits[#p.hits + 1] = hit
    end
  end
end

-- Neovim reports the buffer line but the source lines are empty. Use the
-- actual window column, accounting for the page margin and inter-page gap.
local function hit_at(p, mouse)
  if not p.count or mouse.winid ~= api.nvim_get_current_win() or mouse.line < 1 then return end
  local row = (mouse.line - 1) % p.stride
  local col = mouse.wincol - 1 - p.margin
  if row == p.stride - 1 or col < 0 or col >= p.width then return end
  local page = page_at(p, mouse.line)
  local dx, dy = 432 / p.width, 612 / p.height
  local x, y = (col + 0.5) * dx, (row + 0.5) * dy
  local best, distance
  for _, hit in ipairs(p.hits) do
    if hit.page == page then
      local horizontal = math.max(hit.x - x, x - hit.x - hit.width, 0)
      local vertical = math.abs(y - hit.y - hit.height / 2)
      if horizontal <= dx / 2 and vertical <= (dy + hit.height) / 2 then
        local d = horizontal + vertical
        if not distance or d < distance then best, distance = hit, d end
      end
    end
  end
  return best
end

local function select_link(p, step)
  if not p.links or #p.links == 0 then return end
  p.motion = nil
  local index = p.selected
  if not index then
    index = 0
    for i, hit in ipairs(p.links) do
      if hit.page - 1 + hit.y / 612 < position(p) then index = i end
    end
    if step < 0 then index = index + 1 end
  end
  index = (index - 1 + step) % #p.links + 1
  local hit = p.links[index]
  local line = 1 + (hit.page - 1) * p.stride + math.floor(hit.y * p.height / 612)
  if line < fn.line('w0') or line > fn.line('w$') then seek(p, line - 3) end
  api.nvim_win_set_cursor(0, { line, 0 })
  p.selected = index
  vim.cmd('redrawstatus')
end

-- A burst of wheel events updates a single target. Reverse immediately on a
-- direction change. Never leave an animation running over a new document.
local function scroll(p, delta)
  if not p.count then return end
  p.selected = nil
  local top = fn.line('w0')
  local limit = math.max(1, p.count * p.stride - api.nvim_win_get_height(0) + 1)
  local motion = p.motion or { target = top }
  if (motion.target - top) * delta < 0 then motion.target = top end
  motion.target = math.min(limit, math.max(1, motion.target + delta))
  if p.motion then return end
  p.motion = motion
  local function step()
    if not current(p) or p.motion ~= motion then return end
    local remaining = motion.target - fn.line('w0')
    if remaining == 0 then p.motion = nil; return end
    local amount = math.ceil(math.abs(remaining) / 4)
    local before = fn.line('w0')
    seek(p, before + (remaining > 0 and amount or -amount))
    if before == fn.line('w0') or fn.line('w0') == motion.target then
      p.motion = nil
    else
      vim.defer_fn(step, 12)
    end
  end
  step()
end

local function layout(p, count)
  local start = position(p)
  if p.anchor then
    start = p.headings[p.anchor] or 0
    if not p.headings[p.anchor] then vim.notify('Missing heading #' .. p.anchor, vim.log.levels.WARN) end
    p.anchor = nil
  end
  if start >= count then start = count - 1 end
  clear(p)
  local width = api.nvim_win_get_width(0)
  p.width = math.max(1, math.min(width - 2, #marks))
  p.margin = math.floor((width - p.width) / 2)
  -- 432 × 612 pt paper, in terminal cells. Kitty preserves the aspect ratio.
  p.height = math.min(#marks, p.width * (612 / 432) * p.aspect)
  local height = math.ceil(p.height)
  p.count, p.stride, p.grid = count, height + 1, {}
  for row = 1, height do
    local cells = {}
    for col = 1, p.width do cells[col] = placeholder .. marks[row] .. marks[col] end
    p.grid[row] = table.concat(cells)
  end
  local lines = {}
  for i = 1, count * p.stride do lines[i] = '' end
  vim.bo[p.buf].modifiable = true
  api.nvim_buf_set_lines(p.buf, 0, -1, false, lines)
  vim.bo[p.buf].modifiable = false
  jump(p, start)
  vim.cmd('redraw')
  visible(p)
end

local function refresh(p)
  if not current(p) then return end
  if p.busy then p.again = true; return end
  p.busy = true
  local pdf = fn.tempname() .. '.pdf'
  vim.system({ program, 'preview', p.path, pdf }, { timeout = 95000 }, vim.schedule_wrap(function(result)
    local ok, data = pcall(vim.json.decode, result.stdout or '')
    local count = ok and data.pages
    if not current(p) then fn.delete(pdf); return end
    p.busy = false
    if p.again then
      fn.delete(pdf)
      p.again = false
      refresh(p)
    elseif result.code ~= 0 or not count or count < 1 or count > 1000 then
      fn.delete(pdf)
      fail(p, result.stderr)
    else
      if p.pdf then fn.delete(p.pdf) end
      p.pdf = pdf
      index_links(p, data)
      layout(p, count)
    end
  end))
end

function P.changed(buf)
  if active and active.source == buf then refresh(active) end
end

local function aspect()
  if vim.env.REX_BLOCK and fn.executable('rex') == 1 then
    local size = vim.system({ 'rex', 'block', 'call', '-b', vim.env.REX_BLOCK, 'size' }):wait(500)
    local ok, data = pcall(vim.json.decode, size.stdout or '')
    if ok and type(data) == 'table' and (data.cell_width_px or 0) > 0 and (data.cell_height_px or 0) > 0 then
      return data.cell_width_px / data.cell_height_px
    end
  end
  return 0.5
end

function P.read(target)
  local source = api.nvim_get_current_buf()
  if active or vim.bo[source].filetype ~= 'markdown' then return end
  if vim.bo[source].modified then
    if not pcall(vim.cmd, 'silent update') or vim.bo[source].modified then return end
  end
  local p = {
    source = source, path = api.nvim_buf_get_name(source), pages = {}, aspect = aspect(),
    anchor = target and target.anchor, start = target and target.position or vim.b[source].orri_position,
    buf = api.nvim_create_buf(false, true),
  }
  vim.b[source].orri_warning = nil
  active = p
  vim.bo[p.buf].bufhidden = 'wipe'
  vim.bo[p.buf].modifiable = false
  api.nvim_set_current_buf(p.buf)
  vim.wo.wrap, vim.wo.foldcolumn, vim.wo.signcolumn = false, '0', 'no'
  vim.wo.scrolloff = 0
  local function map(lhs, rhs)
    vim.keymap.set('n', lhs, rhs, { buffer = p.buf, silent = true, nowait = true })
  end
  map('e', P.edit)
  map('i', function() P.edit(); vim.cmd.startinsert() end)
  map('q', '<Cmd>confirm qall<CR>')
  map('r', function() refresh(p) end)
  for _, key in ipairs({ 'j', '<Down>', '<ScrollWheelDown>' }) do
    map(key, function() scroll(p, key == '<ScrollWheelDown>' and 2 or vim.v.count1) end)
  end
  for _, key in ipairs({ 'k', '<Up>', '<ScrollWheelUp>' }) do
    map(key, function() scroll(p, key == '<ScrollWheelUp>' and -2 or -vim.v.count1) end)
  end
  for key, amount in pairs({ ['<Space>'] = 1, ['<PageDown>'] = 1, ['<PageUp>'] = -1,
      ['<C-d>'] = 0.5, ['<C-u>'] = -0.5 }) do
    map(key, function() scroll(p, math.floor((api.nvim_win_get_height(0) - 2) * amount)) end)
  end
  map('gg', function() if p.count then jump(p, 0) end end)
  map('G', function() if p.count then jump(p, p.count) end end)
  map(']l', function() select_link(p, 1) end)
  map('[l', function() select_link(p, -1) end)
  map('<CR>', function()
    if p.selected then follow(p, p.links[p.selected].dest) else select_link(p, 1) end
  end)
  vim.keymap.set('n', '<LeftMouse>', function()
    local hit = hit_at(p, fn.getmousepos())
    if not hit then return '<LeftMouse>' end
    vim.schedule(function() if current(p) then follow(p, hit.dest) end end)
    return '<Ignore>'
  end, { buffer = p.buf, expr = true, silent = true })
  map('g?', function() P.edit(); Orri.help() end)
  map('p', function()
    if p.exporting then return end
    p.exporting = true
    vim.system({ program, 'pdf', p.path }, { timeout = 65000 }, vim.schedule_wrap(function(result)
      p.exporting = false
      if not current(p) then return end
      if result.code == 0 then
        p.message = 'Saved ' .. fn.fnamemodify(vim.trim(result.stdout), ':t')
      else
        local err = result.stderr or ''
        p.message = err:find('already exists') and 'PDF exists · choose another name with orri pdf FILE OUT.pdf'
          or err:match('[^\r\n]+') or 'Export failed'
      end
      vim.cmd('redrawstatus')
      vim.defer_fn(function()
        if current(p) then p.message = nil; vim.cmd('redrawstatus') end
      end, 4000)
    end))
  end)
  for _, key in ipairs({ '<Tab>', '<Right>' }) do map(key, function() Orri.cycle(1) end) end
  for _, key in ipairs({ '<S-Tab>', '<Left>' }) do map(key, function() Orri.cycle(-1) end) end
  for _, key in ipairs({ '<BS>', '<M-Left>', '<C-o>' }) do
    map(key, function() travel(p, back, forward) end)
  end
  for _, key in ipairs({ '<M-Right>', '<C-i>' }) do
    map(key, function() travel(p, forward, back) end)
  end
  api.nvim_create_autocmd({ 'WinScrolled', 'CursorMoved' }, {
    buffer = p.buf, callback = function() visible(p) end,
  })
  api.nvim_create_autocmd('VimResized', {
    buffer = p.buf, callback = function() if current(p) and p.count then layout(p, p.count) end end,
  })
  api.nvim_create_autocmd({ 'BufLeave', 'VimLeavePre' }, {
    buffer = p.buf, callback = function() close(p) end,
  })
  refresh(p)
end

return P
