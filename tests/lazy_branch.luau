-- Drives `tests/lazy_branch.plm` (`tests/lazy_branch.rs`):
-- starts with 16 keyed rows (rows 1, 3 and 6 open), then opens row 2, receives a click on
-- row 2's button inside the attached branch, closes row 1 (detaches after grace time), adds
-- a new open row at the top (reuses the freed block), and reopens row 1.
local rows = {}

local function make_row(id, n, open)
    return {
        id = id,
        n = n,
        title = "Row " .. tostring(n),
        detail = "Detail for row " .. tostring(n) .. " with measured layout height",
        open = open,
        hits = 0,
    }
end

local function push()
    model.said = rows
end

for i = 1, 16 do
    rows[i] = make_row(i, i, i == 1 or i == 3 or i == 6)
end
push()

on("flip_open", function()
    for i = 1, #rows do
        if rows[i].id == 2 then
            rows[i].open = true
        end
    end
    push()
end)

on("clicked", function(id)
    for i = 1, #rows do
        if rows[i].id == id then
            rows[i].hits = rows[i].hits + 1
        end
    end
    push()
end)

on("flip_close", function()
    for i = 1, #rows do
        if rows[i].id == 1 then
            rows[i].open = false
        end
    end
    push()
end)

on("add_row", function()
    table.insert(rows, 1, make_row(101, 101, true))
    push()
end)

on("flip_reopen", function()
    for i = 1, #rows do
        if rows[i].id == 1 then
            rows[i].open = true
        end
    end
    push()
end)
