local rows = {}
for i = 1, 120 do
    rows[i] = {id = i, card = 0, faint = if i % 5 == 0 then 1 else 0, body = "Row **" .. i .. "**" .. string.rep(" some words", i % 7 * 6)}
end
model.said = rows
on("open", function()
    rows[#rows].card = 1
    model.said = rows
end)
