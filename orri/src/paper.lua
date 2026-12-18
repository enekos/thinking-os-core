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
  if p.message then return ' ' .. p.message:gsub('%%', '%%%%') end
  return ' %#OrriStatusName#' .. name .. '%*  ' .. pos .. '%=e edit · p PDF · q close '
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
    vim.b[p.source].orri_position = (fn.line('.') - 1) / p.stride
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
  local first = math.max(1, page_at(p, fn.line('w0')) - 1)
  local last = math.min(p.count, page_at(p, fn.line('w$')) + 1)
  local used, jobs = {}, 0
  for n, page in pairs(p.pages) do
    if n < first or n > last then
      release(p, n)
    else
      used[page.slot] = true
      if page.job then jobs = jobs + 1 end
    end
  end
  for n = first, last do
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

local function layout(p, count)
  local cursor = fn.line('.')
  local position = p.count and (cursor - 1) / p.stride or (vim.b[p.source].orri_position or 0)
  if position >= count then position = count - 1 end
  clear(p)
  local width = api.nvim_win_get_width(0)
  p.width = math.max(1, math.min(width - 2, #marks))
  p.margin = math.floor((width - p.width) / 2)
  -- 432 × 612 pt paper, in terminal cells. Kitty preserves the aspect ratio.
  local height = math.min(#marks, math.ceil(p.width * (612 / 432) * p.aspect))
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
  api.nvim_win_set_cursor(0, { math.min(#lines, 1 + math.floor(position * p.stride)), 0 })
  vim.cmd('redraw')
  visible(p)
end

local function refresh(p)
  if not current(p) then return end
  if p.busy then p.again = true; return end
  p.busy = true
  local pdf = fn.tempname() .. '.pdf'
  local function done(result, count)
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
      layout(p, count)
    end
  end
  vim.system({ program, 'pdf', p.path, pdf }, { timeout = 65000 }, vim.schedule_wrap(function(result)
    if not current(p) or result.code ~= 0 then return done(result) end
    vim.system({ 'pdfinfo', pdf }, { env = { LC_ALL = 'C' }, timeout = 5000 }, vim.schedule_wrap(function(info)
      done(info, tonumber((info.stdout or ''):match('Pages:%s+(%d+)')))
    end))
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

function P.read()
  local source = api.nvim_get_current_buf()
  if active or vim.bo[source].filetype ~= 'markdown' then return end
  if vim.bo[source].modified then
    if not pcall(vim.cmd, 'silent update') or vim.bo[source].modified then return end
  end
  local p = {
    source = source, path = api.nvim_buf_get_name(source), pages = {}, aspect = aspect(),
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
  map('j', '<C-e>')
  map('k', '<C-y>')
  map('<Space>', '<C-f>')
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
