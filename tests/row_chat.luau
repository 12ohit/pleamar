local rows = {}
local function row(id)
    return {id = id, piece = if id == 89 or id == 90 then 1 else 0,
        body = if id >= 89 then "Row " .. id else "Answer **" .. id .. "** · hello 🙂 this is a long answer that wraps.\n\n```rust\nlet a = 1;\n```"}
end
for i = 1, 90 do rows[i] = row(i) end
model.said = rows
on("append", function()
    table.insert(rows, row(91))
    model.said = rows
end)
on("stream", function()
    rows[#rows].body ..= " some more words at the end of the last row"
    model.said = rows
end)
on("prepend", function()
    table.insert(rows, 1, row(0))
    model.said = rows
end)
on("grow", function()
    rows[3].body ..= string.rep(" more words", 50)
    model.said = rows
end)
