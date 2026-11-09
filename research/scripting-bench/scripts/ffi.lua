-- LuaJIT only: `integrate` over the host's chunk columns through the FFI, without copies.
local ffi = require("ffi")

function integrate_ffi(n, dt, p, v)
  local pos = ffi.cast("float*", p)
  local vel = ffi.cast("const float*", v)
  for i = 0, 3 * n - 1, 3 do
    pos[i] = pos[i] + vel[i] * dt
    pos[i + 1] = pos[i + 1] + vel[i + 1] * dt
    pos[i + 2] = pos[i + 2] + vel[i + 2] * dt
  end
end
