-- Drives tests/canvas_draw.plm (tests/canvas_draw.rs): at `draw`, a pixel, a line, and a fill that stops at a wall.
on("draw", function()
    canvas.new("hero", 10, 10, 4)
    canvas.set("hero", 1, 1, "#f00")                       -- frame 1: one red pixel
    canvas.frame("hero", 2)
    canvas.line("hero", 0, 5, 9, 5, "#0000ff")             -- frame 2: a blue line across
    canvas.frame("hero", 3)
    canvas.rect("hero", 0, 0, 10, 10, "#ffffff")           -- frame 3: a white wall, filled green inside
    canvas.fill("hero", 5, 5, "#00ff00")
    -- (frame 4 stays empty). The whole sheet, as a PNG, into another canvas.
    canvas.load("copy", canvas.png("hero"), 4)
end)
