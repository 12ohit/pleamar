local rows = {}
local function words(n, i)
    local t = {}
    for k = 1, n do t[k] = "palabra" .. ((i * k) % 97) end
    return table.concat(t, " ")
end
local function row(i) return { id = i, body = words(4 + (i * 7) % 60, i) } end
for i = 1, 200 do rows[i] = row(i) end
model.said = rows
on("append", function() table.insert(rows, row(#rows + 1)); model.said = rows end)
