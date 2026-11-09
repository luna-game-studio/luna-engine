-- The suite in Lua 5.x (PUC Lua 5.4, 5.5 and LuaJIT). Lua has no typed view of host bytes, so
-- the host copies a chunk's columns into two tables (3n numbers each, 1-based) and the positions
-- back out after `integrate`.

local pos, vel = {}, {}

function set_cols(p, v)
  pos, vel = p, v
end

function integrate(n, dt)
  for i = 0, n - 1 do
    local o = 3 * i + 1
    pos[o] = pos[o] + vel[o] * dt
    pos[o + 1] = pos[o + 1] + vel[o + 1] * dt
    pos[o + 2] = pos[o + 2] + vel[o + 2] * dt
  end
end

function mandel(w, h, maxit)
  local count = 0
  for py = 0, h - 1 do
    local y0 = py / h * 3.0 - 1.5
    for px = 0, w - 1 do
      local x0 = px / w * 3.5 - 2.5
      local x, y, i = 0.0, 0.0, 0
      while i < maxit and x * x + y * y <= 4.0 do
        local xt = x * x - y * y + x0
        y = 2.0 * x * y + y0
        x = xt
        i = i + 1
      end
      count = count + i
    end
  end
  return count
end

function host_loop(n)
  local add = host_add
  local s = 0
  for _ = 1, n do
    s = add(s, 1)
  end
  return s
end

function cb(x)
  return x + 1
end

local live = {}

function gc_frame(f)
  local k, l = 20000, 50000
  for i = 0, k - 1 do
    live[(f * k + i) % l + 1] = { x = i, y = f, z = i * 0.5 }
  end
  local sum = 0.0
  for j = 0, 999 do
    local r = live[j * 50 + 1]
    if r then
      sum = sum + r.x + r.y
    end
  end
  return sum
end
