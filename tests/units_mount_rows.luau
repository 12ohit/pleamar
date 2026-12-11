-- Drives tests/units_mount_rows.plm and units_mount_rows_inline.plm (tests/units_mount.rs): three
-- rows; each `step` shows the piece in some rows and hides it in others.
local rows = {}
for i = 1, 3 do rows[i] = { id = i, on = 0 } end
model.rows = rows
local steps = { { 1, 0, 1 }, { 0, 1, 1 }, { 1, 1, 0 }, { 0, 0, 0 } }
local at = 0
on("step", function()
    at = at + 1
    local s = steps[at]
    if not s then return end
    for i = 1, 3 do rows[i].on = s[i] end
    model.rows = rows
end)
