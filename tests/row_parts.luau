-- Drives `tests/row_parts.plm` (`tests/row_parts.rs`): 160 keyed records; one in four has a card,
-- one in nine a tall block. `bring` gives the last record a card, `take` takes it away; `above`
-- gives one to a record far above.
local rows = {}

local function push()
    model.said = rows
end

for i = 1, 160 do
    rows[i] = {
        id = i,
        body = "Message **" .. i .. "** with words that wrap over two lines when the row is as narrow as here"
            .. if i % 6 == 0 then ", and this one has some more to say, so that it needs a third" else "",
        card = if i % 4 == 1 then i % 10 + 1 else 0,
        title = "Card of " .. i,
        big = if i % 9 == 0 then 1 else 0,
    }
end
push()

on("bring", function()
    rows[160].card = 7
    rows[160].body ..= ", and now it has grown long enough to need one more line than it did"
    push()
end)

on("take", function()
    rows[160].card = 0
    push()
end)

on("above", function()
    rows[100].card = 3
    push()
end)
