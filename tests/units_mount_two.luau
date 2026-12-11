-- Drives tests/units_mount_two.plm: each instance's list filled, and its title says when it told.
local items = {}
for i = 1, 30 do items[i] = { v = i } end
model["a.items"] = items
model["b.items"] = items
on("a.tell", function() text["a.title"] = "a told" end)
on("b.tell", function() text["b.title"] = "b told" end)
