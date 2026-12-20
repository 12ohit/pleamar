-- The logic of sidebar-plm.plm: what sidebar.js does, in Luau.
sys.watch("workspaces", function(w)
    local there, busy = {}, {}
    for _, d in ipairs(w.list) do
        there[d.id] = true
        busy[d.id] = d.windows > 0
    end
    for i = 1, 10 do
        fact["ws." .. i .. ".there"] = there[i] or i == w.active
        fact["ws." .. i .. ".busy"] = busy[i] or false
    end
    fact.active = w.active
end)
on("go", function(i) sys.call("workspaces.focus", i) end)

sys.watch("audio", function(a)
    fact.volume = a.volume
    fact.muted = a.muted
end)
on("volume_set", function(v) sys.call("audio.volume", v) end)
on("mute", function() sys.call("audio.mute") end)

sys.watch("battery", function(b)
    fact["battery.there"] = b.present
    if b.present then
        fact["battery.percent"] = b.percent
        fact["battery.charging"] = b.charging
    end
end)

on("power", function() run("wlogout", {}, function() end) end)
