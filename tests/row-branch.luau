-- 40 records, three of them (5, 20, 35) showing their heavy branch; `flip`: 20 hides it and 10
-- shows it; `more`: ten records more, the 45th showing it.
local inner = {}
for i = 1, 60 do inner[i] = { v = i } end
model.inner = inner
local said = {}
local function big(i) return (i == 5 or i == 20 or i == 35) and 1 or 0 end
for i = 1, 40 do said[i] = { id = i, n = i, big = big(i) } end
model.said = said
on("flip", function()
    said[20].big = 0
    said[10].big = 1
    model.said = said
end)
on("more", function()
    for i = 41, 50 do said[i] = { id = i, n = i, big = (i == 45) and 1 or 0 } end
    model.said = said
end)
