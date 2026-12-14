-- Drives `tests/units_parts.plm` (`tests/row_parts.rs`): 30 records, some with a piece.
local rows = {}
for i = 1, 30 do
    rows[i] = { id = i, body = "Message " .. i .. " with a line of words", piece = if i % 5 == 0 then 1 elseif i % 7 == 0 then 2 else 0 }
end
model.said = rows
