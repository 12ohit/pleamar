-- 30 records; 160 (record 150 with nine options); a new chat of 20 (ids from 1000), each with
-- one or two options, and the plain list back to 20.
local function chat(first, n, opts)
    local said, plain = {}, {}
    for i = 1, n do
        local o = {}
        for k = 1, opts(i) do o[k] = { t = "o" } end
        said[i] = { id = first + i, n = first + i, opts = o }
        plain[i] = { n = first + i }
    end
    model.said = said
    model.plain = plain
end
chat(0, 30, function(i) return i % 3 end)
on("g1", function() chat(0, 160, function(i) return if i == 150 then 9 else i % 3 end) end)
on("g2", function() chat(1000, 20, function(i) return 1 + i % 2 end) end)
