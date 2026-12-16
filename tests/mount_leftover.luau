-- Drives tests/mount_leftover.plm (tests/mount_leftover.rs): the first `step` opens the panel (one card),
-- the second folds it.
model.one = { { on = true } }
model.cards = { { lk = 1, card = 12, text = "Do you?" } }
local at = 0
on("step", function()
    at = at + 1
    fact["open"] = at == 1
end)
