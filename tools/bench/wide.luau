-- The records of `wide.plm`: 400, told once. What changes afterwards is the scene's own (its
-- `round`), so a film of it is the same every time.
local said = {}
for i = 1, 400 do
    said[i] = {
        id = i,
        name = "Person number " .. (i % 23),
        body = "Message " .. i .. ": " .. string.rep("some words that go on and wrap over a line or two, ", 1 + i % 4) .. "and that is all.",
    }
end
model.said = said
