-- Drives tests/mount_while.plm (tests/mount_leftover.rs): each `step` chooses the next tab: 2, 1, 3 (none).
local order = { 2, 1, 3 }
local at = 0
on("step", function()
    at = at + 1
    fact["screen"] = order[(at - 1) % #order + 1]
end)
