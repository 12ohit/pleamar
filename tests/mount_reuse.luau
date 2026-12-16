-- Drives tests/mount_reuse.plm (tests/mount_reuse.rs): each `step` opens it, or closes it.
local at = 0
on("step", function()
    at = at + 1
    fact["open"] = at % 2 == 1
end)
