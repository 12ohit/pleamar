-- While the page is deep asleep (the scene is scrolled well away from it), the logic says three things to it: they
-- wait, and come in order when the page is made again.
local said = false
on("slid", function(y)
    if y >= 600 and not said then
        said = true
        for i = 1, 3 do
            html.post("c", "ping", i)
        end
    end
end)
