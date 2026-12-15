-- Copy this action to ~/.config/rex/init.lua and set the four repositories.
rex.action{
    name = "prs",
    title = "Pull requests and deployments",
    run = function(ctx)
        local function pane(repo)
            return rex.layout.block{
                flavor = "com.superlogical.terminal.shell",
                label = repo,
                options = { command = { "begira", "board", repo } },
            }
        end
        local window, err = rex.session.new_window{
            session_id = ctx.session_id,
            window_label = "Pull requests",
            layout = rex.layout.vertical(0.5,
                rex.layout.horizontal(0.5, pane("acme/api"), pane("acme/web")),
                rex.layout.horizontal(0.5, pane("acme/worker"), pane("acme/mobile"))),
        }
        if err then error(err, 0) end
        return window
    end,
}
