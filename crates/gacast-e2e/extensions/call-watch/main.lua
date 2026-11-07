-- Shows how many are in the call of a room and who, each time the members change.
local function show(count, active, who)
  panel.set {
    title = "Calls",
    items = {
      { kind = "text", text = "Members: " .. count },
      { kind = "text", text = "Active: " .. active },
      { kind = "text", text = "Who: " .. who },
    },
  }
end

show(0, 0, "nobody")

gacast.on("call", function(c)
  local who = {}
  for i, m in ipairs(c.members) do
    who[i] = m.user
  end
  show(#c.members, #calls.active(c.room), table.concat(who, ","))
end)
