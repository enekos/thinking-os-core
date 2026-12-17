-- Runs inside headless Neovim with src/orri.lua loaded. See tests/nvim.rs.
local api = vim.api
local demo, other = vim.env.ORRI_TEST_DEMO, vim.env.ORRI_TEST_OTHER

local function check(ok, what)
  if not ok then
    error(what, 2)
  end
end

local function run()
  local kinds = Orri.kinds({
    '---', 'title: x', '---', '# One', '', '```lua', '# not a heading', '| a | b |', '```',
    '| a | b |', '|---|--:|', '| 1 | 2 |', 'plain | text', '- [x] done', '  * nested', '> [!TIP]',
    '* * *', '####### seven', '~~~', '```', '~~~',
  })
  local want = {
    'front', 'front', 'front', 'head', nil, 'code:open', 'code', 'code', 'code:close',
    'table', 'table', 'table', nil, 'item', 'item', 'quote', 'rule', nil, 'code:open', 'code',
    'code:close',
  }
  for lnum = 1, 21 do
    check(kinds[lnum] == want[lnum], ('line %d: %s, expected %s'):format(lnum, kinds[lnum], want[lnum]))
  end

  check(Orri.open(demo, 0) == 'ok', 'open demo')
  check(vim.bo.filetype == 'markdown', 'filetype')
  check(vim.wo.conceallevel == 2 and vim.wo.wrap, 'reading options')
  local ns = api.nvim_get_namespaces()
  local marks = api.nvim_buf_get_extmarks(0, ns.orri, 0, -1, { details = true })
  local frames = api.nvim_buf_get_extmarks(0, ns.orri_frame, 0, -1, { details = true })
  check(#marks > 40, 'block decorations: ' .. #marks)
  check(#frames == 2, 'one boxed table: ' .. #frames)
  local top = frames[1][4].virt_lines[1][1][1]
  local _, joints = top:gsub('┬', '')
  check(vim.startswith(top, '┌─') and vim.endswith(top, '─┐') and joints == 3, 'table border: ' .. top)
  -- Every row of a boxed table is padded to the same displayed width, with
  -- inline syntax such as **bold** measured as it is shown.
  local lines = api.nvim_buf_get_lines(0, 0, -1, false)
  local widths = {}
  for lnum, line in ipairs(lines) do
    if line:match('^| ') and not line:match('^| :%-') then
      local shown = vim.fn.strdisplaywidth((line:gsub('%*%*', '')))
      for _, m in ipairs(api.nvim_buf_get_extmarks(0, ns.orri, { lnum - 1, 0 }, { lnum - 1, -1 }, { details = true })) do
        if m[4].virt_text_pos == 'inline' then
          shown = shown + #m[4].virt_text[1][1]
        end
      end
      widths[#widths + 1] = shown
    end
  end
  check(#widths == 4, 'table rows: ' .. #widths)
  for _, w in ipairs(widths) do
    check(w == vim.fn.strdisplaywidth(top), ('row width %d, border %d'):format(w, vim.fn.strdisplaywidth(top)))
  end

  -- Rendering never touches the text.
  check(not vim.bo.modified, 'rendering modified the buffer')

  -- Enter ticks a checkbox and follows an in-page link.
  vim.fn.search('Agree on the freshness')
  Orri.enter()
  check(api.nvim_get_current_line():match('^%- %[x%] Agree'), 'checkbox: ' .. api.nvim_get_current_line())
  vim.cmd('silent undo')
  vim.fn.search('\\[Rollout\\]')
  Orri.enter()
  check(api.nvim_get_current_line() == '## Rollout', 'anchor: ' .. api.nvim_get_current_line())

  -- The line being edited shows its source and gets its look back afterwards.
  local row = api.nvim_win_get_cursor(0)[1] - 1
  local function decorated()
    return #api.nvim_buf_get_extmarks(0, ns.orri, { row, 0 }, { row, -1 }, {}) > 0
  end
  check(decorated(), 'heading decorated')
  local while_editing
  function _G.OrriProbe()
    while_editing = api.nvim_get_mode().mode == 'i' and not decorated()
  end
  local typed = api.nvim_replace_termcodes('i<Cmd>lua OrriProbe()<CR><Esc>', true, false, true)
  api.nvim_feedkeys(typed, 'x', false)
  check(while_editing, 'source while editing')
  check(decorated(), 'look restored')

  -- A second document joins the tab bar and the keys cycle through both.
  check(Orri.open(other, 3) == 'ok', 'open other')
  check(api.nvim_win_get_cursor(0)[1] == 3, 'line')
  vim.wait(50)
  check(vim.o.showtabline == 2, 'tab bar shown')
  check(Orri.tabs():match('demo') and Orri.tabs():match('other'), 'tabs: ' .. Orri.tabs())
  local second = api.nvim_get_current_buf()
  Orri.cycle(1)
  check(api.nvim_buf_get_name(0) == demo, 'cycle forward wraps')
  Orri.cycle(-1)
  check(api.nvim_get_current_buf() == second, 'cycle back')

  -- A change on disk shows up without a prompt.
  local file = assert(io.open(other, 'a'))
  file:write('\n## Added on disk\n')
  file:close()
  vim.cmd('checktime')
  check(api.nvim_buf_get_lines(0, -2, -1, false)[1] == '## Added on disk', 'reload')
end

local ok, err = pcall(run)
if not ok then
  io.stderr:write('orri render test: ' .. tostring(err) .. '\n')
  vim.cmd('cquit 1')
end
vim.cmd('qall!')
