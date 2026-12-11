-- Drives tests/units_runtime.plm (tests/units_runtime.rs): 6 keyed rows, none showing a branch at
-- first; each `step` shows and hides them in another order, until none shows one again.
local inner = {}
for i = 1, 30 do inner[i] = { v = i } end
model.inner = inner
local said = {}
for i = 1, 6 do
    said[i] = { id = i, n = i, kind = 0, sub = (i == 3) and 1 or 0, hits = 0 }
end
model.said = said
local steps = {
    { [1] = 1, [3] = 1, [5] = 1 },
    { [3] = 0, [1] = 0 },
    { [2] = 1, [4] = 2, [3] = 1 },
    { [5] = 0, [2] = 0, [1] = 1 },
    { [3] = 0, [4] = 0 },
    { [1] = 0 },
}
local at = 0
on("hit", function(id) for _, r in ipairs(said) do if r.id == id then r.hits = r.hits + 1 end end; model.said = said end)
on("step", function()
    at = at + 1
    local s = steps[at]
    if not s then return end
    for id, kind in pairs(s) do said[id].kind = kind end
    model.said = said
end)
