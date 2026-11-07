-- A counter in a panel. The count survives a restart because it is stored.
local count = tonumber(storage.get("count") or "0") or 0

local function show()
  panel.set {
    title = "Counter",
    items = {
      { kind = "text", text = "Count: " .. tostring(count) },
      { kind = "button", id = "add", label = "Add one" },
    },
  }
end

gacast.on("panel_button", function(id)
  if id == "add" then
    count = count + 1
    storage.set("count", tostring(count))
  end
  show()
end)

show()
