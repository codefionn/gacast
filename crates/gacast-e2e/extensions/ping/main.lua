-- Answers "!ping" with "pong" in the room it came from.
gacast.on("message", function(m)
  if m.body == "!ping" then
    messages.send(m.room, "pong")
  end
end)
