-- Never returns from a message handler. The watchdog has to stop it.
gacast.on("message", function(m)
  while true do
  end
end)
