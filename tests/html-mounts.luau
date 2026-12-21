-- Each mount of tests/html-mounts.plm its own page; what each says is heard by the image's name (with
-- the mount) and by the mount's own, and `html.post` reaches all of them or one.
for name, page in pairs({ a = "a", b = "b", c = "c", d = "live-a", e = "live-b", f = "live-c" }) do
    text[name .. ".page_file"] = "pages/" .. page .. ".html"
end
on("html:PageLive.doc", function(event, data, mount)
    if event == "hello" or event == "got" then print(`heard {mount} {event} {data}`) end
end)
on("html:PageLive.doc@e", function(event, data)
    if event == "hello" then print(`only e {data}`) end
end)
after(600, function()
    print(`posted {html.post("PageLive.doc", "ping", "all")}`)
    print(`posted one {html.post("PageLive.doc@f", "ping", "one")}`)
end)
