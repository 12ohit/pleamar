-- The page said `ping` with 7: it is answered with twice that.
on("html:talk", function(event, data)
    if event == "ping" then
        html.post("talk", "pong", data * 2)
    end
end)
