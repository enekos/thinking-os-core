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
  assert(vim.wait(15000, predicate, 20), Orri.status() .. '\n' .. fn.execute('messages'))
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
end

local ok, err = pcall(run)
if not ok then
  io.stderr:write('orri paper test: ' .. tostring(err) .. '\n')
  vim.cmd('cquit 1')
end
vim.cmd('qall!')
