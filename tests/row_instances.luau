-- Drives `tests/row_instances.plm` (`tests/row_instances.rs`): 300 keyed records; `add_rows`
-- puts 5 records at the top; `grow_one` makes record 4 taller (its row height reads `m.n`).
local rows = {}

local function make_row(id, n)
    return { id = id, n = n, title = "Row " .. tostring(id) }
end

local function push()
    model.said = rows
end

for i = 1, 300 do
    rows[i] = make_row(i, i)
end
push()

local next_id = 1000
on("add_rows", function()
    for _ = 1, 5 do
        next_id = next_id + 1
        table.insert(rows, 1, make_row(next_id, next_id))
    end
    push()
end)

on("grow_one", function()
    for i = 1, #rows do
        if rows[i].id == 4 then
            rows[i].n = rows[i].n + 2
        end
    end
    push()
end)
