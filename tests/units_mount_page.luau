-- Drives tests/units_mount_page.plm (tests/units_mount.rs): the first `step` opens the page, the
-- second closes it.
local at = 0
on("step", function()
    at = at + 1
    fact["shown"] = at == 1 and 1 or 0
end)
