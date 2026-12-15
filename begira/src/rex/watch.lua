-- Run inside rex do --all. Only sample a reporting agent while it's busy.
-- API defaults change between event handlers and timers, so always name both IDs.
local turns = {}
local function call(ctx, method, args)
    args.session_id, args.block_id = ctx.session_id, ctx.block_id
    return rex.block.call("com.superlogical.terminal", method, args)
end

-- Only Begira sets the PR title, via the terminal's title escape. Use the
-- owner reported by Rex and the window's current focus, never a pane label
-- or the environment of the process that started the listener.
local readers, renamed = {}, {}
local function update_tabs(sid)
    local panes = readers[sid]
    if not panes then return end
    local view = rex.call("session.view", {session_id = sid})
    if not view then return end
    local saved = renamed[sid] or {}
    local active = {}
    for _, win in ipairs(view.windows or {}) do
        local id = win.window_id
        local before = saved[id]
        local title = id == view.active_window_id and panes[win.focused_block_id] or nil
        local label
        if before and (before.manual or before.applied ~= win.label) then
            -- A manual rename during review wins until focus leaves.
            if title then active[id] = {manual = true} end
        elseif title then
            active[id] = {original = before and before.original or win.label, applied = title}
            label = title
        elseif before then
            label = before.original
        end
        if label and label ~= win.label then
            rex.call("session.set_window_label", {session_id = sid, window_id = id, label = label})
        end
    end
    renamed[sid] = next(active) and active or nil
    if not next(panes) then readers[sid] = nil end
end

local function reader_title(ctx, ev)
    local sid, bid = ctx.session_id, ctx.block_id
    if not sid or not bid then return end
    local title = ev and ev.owner and ev.owner.name == "begira" and ev.title or nil
    if title and title ~= "" then
        readers[sid] = readers[sid] or {}
        readers[sid][bid] = title
    elseif readers[sid] and readers[sid][bid] then
        readers[sid][bid] = nil
    else
        return
    end
    update_tabs(sid)
end

rex.on("terminal.title_changed", reader_title)
rex.on("session_view_changed", function(ctx) update_tabs(ctx.session_id) end)
rex.on("block_closed", function(ctx, ev)
    turns[ev.block_id] = nil
    reader_title({session_id = ctx.session_id, block_id = ev.block_id}, nil)
end)

local function sample(ctx, turn, final)
    local proc = call(ctx, "process", {})
    local fg = proc and proc.foreground
    if not fg or fg.pid ~= turn.pid then
        turns[ctx.block_id] = nil
        return
    end
    local screen = call(ctx, "format", {
        format = "vt", extra_hyperlink = true, trim = true, unwrap = true,
        max_bytes = 524288,
    })
    if screen and not screen.id and (turn.first or final or screen.content ~= turn.last) then
        print(rex.json.encode({
            session = ctx.session_id, block = ctx.block_id, cwd = fg.cwd or "/",
            content = screen.content, first = turn.first, final = final,
            baseline = turn.baseline and turn.first or false,
        }))
        turn.first, turn.last = false, screen.content
    end
end

local function status(ctx, r, baseline)
    if not r or (r.id and r.id ~= "") or not r.owner then return end
    if r.app ~= "codex" and r.app ~= "claude-code" and r.app ~= "claude" then return end
    local id = ctx.block_id
    local turn = turns[id]
    if r.state == "working" and (not turn or turn.ending or turn.pid ~= r.owner.pid) then
        turn = {pid = r.owner.pid, first = true, ctx = ctx, waiting = true, baseline = baseline}
        turns[id] = turn
        -- The status escape can precede the corresponding redraw.
        rex.after(0.18, function()
            turn.waiting = false
            if turns[id] == turn then sample(ctx, turn, false) end
        end)
    elseif turn and r.state ~= "working" and r.state ~= "blocked" then
        turn.ending = true
        rex.after(0.35, function()
            if turns[id] == turn then
                sample(ctx, turn, true)
                turns[id] = nil
            end
        end)
    end
end

rex.on("terminal.program_status_changed", function(ctx, ev)
    status(ctx, ev.record, false)
end)

-- A restart can land halfway through a turn. Wait for Rex to attach the
-- sessions, then seed deduplication without replaying older visible links.
rex.after(0.3, function()
    local sessions = rex.call("session.list", {})
    for _, session in ipairs(sessions and sessions.sessions or {}) do
        local sid = session.session_id
        local view = rex.call("session.list_blocks", {session_id = sid})
        for _, b in ipairs(view and view.blocks or {}) do
            if b.creator_name == "com.superlogical.terminal" and not turns[b.block_id] then
                local ctx = {session_id = sid, block_id = b.block_id}
                reader_title(ctx, call(ctx, "title", {}))
                local st = call(ctx, "program_status", {})
                for _, r in ipairs(st and st.records or {}) do
                    if r.state == "working" then status(ctx, r, true) end
                end
            end
        end
    end
end)

rex.on("terminal.program_status_removed", function(ctx)
    turns[ctx.block_id] = nil
end)
rex.every(0.7, function()
    for _, turn in pairs(turns) do
        if not turn.waiting and not turn.ending then sample(turn.ctx, turn, false) end
    end
end)
