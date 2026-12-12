-- Drives tests/units_value_rows.plm: two rows, row 1 showing the room piece (`one`) and row 2 the
-- fixed one (`two`); `step` changes which each shows.
local rows = { { id = 1, which = 1 }, { id = 2, which = 2 } }
model.rows = rows
on("step", function()
    rows[1].which, rows[2].which = rows[2].which, rows[1].which
    model.rows = rows
end)
