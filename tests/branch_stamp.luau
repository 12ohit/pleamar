-- Drives tests/branch_stamp.plm (tests/branch_stamp.rs): 8 keyed rows, row 2 shows kind 1 (with its
-- inner part), row 5 kind 2; `flip`: row 3 shows kind 1; `hit`: a press inside an instance counts;
-- `close`: row 2 hides it; `more`: a row of kind 2 at the top; `again`: row 2 shows kind 1 again.
local inner = {}
for i = 1, 30 do inner[i] = { v = i } end
model.inner = inner
local said = {}
for i = 1, 8 do
    said[i] = { id = i, n = i, kind = (i == 2) and 1 or ((i == 5) and 2 or 0), sub = (i == 2) and 1 or 0, hits = 0 }
end
model.said = said
local function find(id)
    for _, r in ipairs(said) do if r.id == id then return r end end
end
on("hit", function(id) local r = find(id); if r then r.hits = r.hits + 1 end; model.said = said end)
on("flip", function() find(3).kind = 1; model.said = said end)
on("close", function() find(2).kind = 0; model.said = said end)
on("more", function() table.insert(said, 1, { id = 100, n = 100, kind = 2, sub = 0, hits = 0 }); model.said = said end)
on("again", function() find(2).kind = 1; model.said = said end)
