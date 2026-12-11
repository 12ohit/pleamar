-- Drives tests/units_mount.plm and tests/units_mount_inline.plm (tests/units_mount.rs): the piece's
-- list filled, and each time the piece tells, its title says how many times.
local items = {}
for i = 1, 30 do items[i] = { v = i } end
model["Pc.items"] = items
local told = 0
on("Pc.tell", function()
    told = told + 1
    text["Pc.title"] = "told " .. told
end)
