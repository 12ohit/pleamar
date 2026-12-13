-- The logic of `units/row_hold_live.plm`: answers what it hears in the piece's caption, and counts
-- what it was told, so a far row's piece can be checked to keep what its logic said (tests/row_holds.rs).
text.caption = "live 0"
local heard = 0
on("tell", function()
    heard = heard + 1
    text.caption = "live " .. heard
end)
