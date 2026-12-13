-- Drives `tests/row_holds_pieces.plm` (`tests/row_holds.rs`): 60 keyed records, every row showing
-- a piece from the record. `switch` changes record 2's piece while it may be far; `prepend` puts a
-- record above; `add_bottom` one below.
local rows = {}

local function row(id, piece)
    return { id = id, body = "Message " .. id .. " with one line of words.", piece = piece or 1 }
end

local function push()
    model.said = rows
end

for i = 1, 60 do
    rows[i] = row(i)
end
rows[2].piece = 3
rows[3].piece = 4
rows[4].piece = 2
push()

on("switch", function()
    for i = 1, #rows do
        if rows[i].id == 5 then
            rows[i].piece = 2
        end
    end
    push()
end)

on("prepend", function()
    table.insert(rows, 1, row(1000 + #rows))
    push()
end)

on("add_bottom", function()
    table.insert(rows, row(2000 + #rows))
    push()
end)
