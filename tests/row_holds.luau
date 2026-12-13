-- Drives `tests/row_holds.plm` (`tests/row_holds.rs`): 80 keyed records, each a row with two
-- lines of selectable words, a step, a tab of its own and a field. `turn` opens or closes one
-- record's step; `add_top` puts a record above; `add_bottom` one below; `grow` makes record 3
-- taller (its lines change with `open`).
local rows = {}

local function row(id)
    return { id = id, body = "Message **" .. id .. "** with words that wrap over two lines, a 🙂 and a `code` word.", draft = "", open = 0 }
end

local function push()
    model.said = rows
end

for i = 1, 80 do
    rows[i] = row(i)
end
push()

on("turn", function(id)
    for i = 1, #rows do
        if rows[i].id == id then
            rows[i].open = 1 - rows[i].open
        end
    end
    push()
end)

on("add_top", function()
    table.insert(rows, 1, row(1000 + #rows))
    push()
end)

on("add_bottom", function()
    table.insert(rows, row(2000 + #rows))
    push()
end)

on("grow", function()
    for i = 1, #rows do
        if rows[i].id == 3 then
            rows[i].body = rows[i].body .. string.rep(" more words", 40)
        end
    end
    push()
end)

-- Record 78 leaves; another takes a free copy (the one it had, if that is the first free one).
on("leave", function()
    for i = 1, #rows do
        if rows[i].id == 78 then
            table.remove(rows, i)
            break
        end
    end
    push()
end)

on("take", function()
    table.insert(rows, row(3000 + #rows))
    push()
end)
