-- The logic of units/pad.plm: the same file runs as the plugin of an imported library (`Pad.title`)
-- and as the logic of a mount (`mount … as X` is `X.title`). It names only `title`, `items`, `tell`.
local items = {}
for i = 1, 4 do items[i] = { v = i } end
model.items = items
text.title = "ready"
local told = 0
on("tell", function()
    told = told + 1
    text.title = "told " .. told
    items[(told - 1) % 4 + 1].v = told + 1
    model.items = items
end)
