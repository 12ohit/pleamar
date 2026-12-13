-- Drives `tests/row_values.plm`: 120 keyed records, two value-mounted pieces of different,
-- text-driven heights; long and short bodies so their heights differ per record too.
local rows = {}
local function words(n)
    local t = {}
    for i = 1, n do t[i] = "palabra" .. i end
    return table.concat(t, " ")
end
for i = 1, 120 do
    rows[i] = {
        id = i,
        piece = if i % 5 == 0 then 0 else (i % 3 == 0 and 2 or 1),
        body = words(4 + (i * 7) % 40),
    }
end
model.said = rows
