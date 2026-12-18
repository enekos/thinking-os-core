-- Launch in headless Neovim. Keep the real renderer and rasterizer, and
-- observe the Kitty wire format instead of writing it to a display.
local api, fn = vim.api, vim.fn
local file = vim.env.ORRI_TEST_DEMO
local sent, images = {}, {}
api.nvim_ui_send = function(data)
  if data:find('a=T', 1, true) then
    local path = vim.base64.decode(assert(data:match(';([^;]+)\27')))
    local handle = assert(io.open(path, 'rb'))
    local magic = handle:read(8)
    handle:close()
    assert(magic == '\137PNG\r\n\26\n', 'expected a PNG')
    table.insert(sent, data)
    table.insert(images, path)
  end
end

local function wait_for(predicate)
  if not vim.wait(15000, predicate, 20) then
    error(Orri.status() .. '\n' .. fn.execute('messages'), 2)
  end
end

local function key(s)
  api.nvim_feedkeys(api.nvim_replace_termcodes(s, true, false, true), 'x', false)
end

local function run()
  assert(Orri.open(file, 0) == 'ok')
  wait_for(function() return #sent >= 2 end)
  assert(Orri.status():find('1 / 2', 1, true))
  assert(sent[1]:match('U=1') and sent[1]:match('c=78,'))
  local ns = api.nvim_get_namespaces().orri_paper
  local m = api.nvim_buf_get_extmarks(0, ns, 0, 0, { details = true })[1]
  assert(m and fn.strdisplaywidth(m[4].virt_text[1][1]) == 78)
  key('G')
  assert(Orri.status():find('2 / 2', 1, true))

  -- The file underlying the scratch view is hidden. Exercise the timer.
  fn.writefile({ '# Revised', '', 'A much shorter document.' }, file)
  wait_for(function() return #sent >= 3 and Orri.status():find('1 / 1', 1, true) ~= nil end)
  key('e')
  assert(api.nvim_buf_get_name(0) == file)
  assert(api.nvim_buf_get_lines(0, 0, 1, false)[1] == '# Revised')
  assert(fn.filereadable(images[1]) == 0, 'old raster leaked')
  api.nvim_buf_set_lines(0, -1, -1, false, { 'Saved.' })
  key('<Esc>')
  wait_for(function() return #sent >= 4 end)
  assert(fn.readfile(file)[4] == 'Saved.')
  assert(Orri.open(vim.env.ORRI_TEST_OTHER, 2) == 'ok')
  assert(fn.line('.') == 2 and vim.bo.filetype == 'markdown')
  Orri.cycle(1)
  wait_for(function() return #sent >= 5 end)
  assert(Orri.status():find('demo.md', 1, true))
  key('e')
  for _, name in ipairs(images) do assert(fn.filereadable(name) == 0) end

  -- Readable links share the text layout, including wraps. Derive a click from
  -- the actual page grid, with an independent check against the left margin.
  local other = vim.env.ORRI_TEST_OTHER
  fn.writefile({
    '# Contents', '', '[[other|Read the other page for the full list of resources and the remaining practice problems]]', '',
    '[Visit the site](https://example.org/hello?a=1&b=2)', '',
    '[Jump](#destination)', '', '[Section](other.md#detail)', '',
    '`[[literal]]`', '', '```md', '[[ignored]]', '```', '',
    string.rep('Very long notes to push the destination down the page. ', 60),
    '', '## Destination', '', 'Done.',
  }, file)
  fn.writefile({ '# Other', '', string.rep('Sample text. ', 200), '', '## Detail', '', 'End.' }, other)
  local function ready(name)
    wait_for(function()
      local status = Orri.status()
      return status:find(name, 1, true) and status:match('%d+ / %d+') ~= nil
    end)
  end
  assert(Orri.open(file, 0) == 'ok')
  ready('demo.md')
  local output = fn.tempname() .. '.pdf'
  local result = vim.system({ vim.env.ORRI_READER, 'preview', file, output }):wait()
  assert(result.code == 0, result.stderr)
  local links = vim.json.decode(result.stdout).links
  fn.delete(output)
  assert(links[1].dest == 'orri-wiki:other' and math.abs(links[1].x - 36) < 1)
  for _, hit in ipairs(links) do
    assert(not hit.dest:match('literal') and not hit.dest:match('ignored'))
  end
  local tail = vim.iter(links):find(function(hit)
    return hit.id == links[1].id and hit.y > links[1].y + 10
  end)
  assert(tail, 'expected a wrapped wiki link')
  local function click(hit)
    local row = math.floor((hit.y + hit.height / 2) * 39 / 432) - (fn.line('w0') - 1)
    local col = 1 + math.floor((hit.x + hit.width / 2) * 78 / 432)
    if vim.o.showtabline == 2 then row = row + 1 end
    -- Set the grid position and dispatch the mapping synchronously in -c.
    api.nvim_input_mouse('left', 'press', '', 0, row, col)
    key('<LeftMouse>')
  end
  local opened
  vim.ui.open = function(uri) opened = uri end
  local web = vim.iter(links):find(function(hit) return hit.dest:match('^https:') end)
  click(web)
  wait_for(function() return opened ~= nil end)
  assert(opened == 'https://example.org/hello?a=1&b=2')
  key('<ScrollWheelDown>')
  wait_for(function() return fn.line('w0') == 3 end)
  click(tail)
  ready('other.md')
  key('<M-Left>')
  ready('demo.md')
  assert(fn.line('w0') == 3, 'back lost scroll position')
  key('<M-Right>')
  ready('other.md')
  key('<C-o>')
  ready('demo.md')
  key('gg')
  key(']l]l]l')
  assert(Orri.status():find('#destination', 1, true), Orri.status())
  key('<CR>')
  assert(fn.line('w0') > 20, 'did not jump to heading')
  key('<BS>')
  assert(fn.line('w0') == 1, 'did not restore heading position')
  key('<M-Right>')
  assert(fn.line('w0') > 20, 'did not restore forward position')
  key('<M-Left>')
  key('[l<CR>')
  ready('other.md')
  assert(fn.line('w0') > 20, 'did not jump to another page’s heading')
  key('<M-Right>')
  assert(Orri.status():find('other.md', 1, true), 'old forward history survived a new jump')
  key('<Space>')
  key('gg')
  vim.wait(100)
  assert(fn.line('w0') == 1, 'queued scroll overrode a jump')
end

local ok, err = pcall(run)
if not ok then
  io.stderr:write('orri paper test: ' .. tostring(err) .. '\n')
  vim.cmd('cquit 1')
end
vim.cmd('qall!')
