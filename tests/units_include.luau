-- Drives tests/units_include.plm (tests/units_include.rs): the host's list filled, and a fact the
-- panel declared set from the logic (the footer and the host's text read it).
local items = {}
for i = 1, 12 do items[i] = { v = i } end
model["items"] = items
fact["told"] = 5
