--!strict
-- The suite in Luau. Chunk columns live in two `buffer`s the host creates once; per chunk the
-- host copies the columns in and the positions out, and the script reads and writes f32 fields.

local pos: buffer = buffer.create(0)
local vel: buffer = buffer.create(0)

function set_cols(p: buffer, v: buffer)
  pos, vel = p, v
end

function integrate(n: number, dt: number)
  local p, v = pos, vel
  for i = 0, n - 1 do
    local o = i * 12
    buffer.writef32(p, o, buffer.readf32(p, o) + buffer.readf32(v, o) * dt)
    buffer.writef32(p, o + 4, buffer.readf32(p, o + 4) + buffer.readf32(v, o + 4) * dt)
    buffer.writef32(p, o + 8, buffer.readf32(p, o + 8) + buffer.readf32(v, o + 8) * dt)
  end
end

function mandel(w: number, h: number, maxit: number): number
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
        i += 1
      end
      count += i
    end
  end
  return count
end

function host_loop(n: number): number
  local add = host_add
  local s = 0
  for _ = 1, n do
    s = add(s, 1)
  end
  return s
end

function cb(x: number): number
  return x + 1
end

type Rec = { x: number, y: number, z: number }
local live: { Rec? } = table.create(50000)

function gc_frame(f: number): number
  local k, l = 20000, 50000
  for i = 0, k - 1 do
    live[(f * k + i) % l + 1] = { x = i, y = f, z = i * 0.5 }
  end
  local sum = 0.0
  for j = 0, 999 do
    local r = live[j * 50 + 1]
    if r then
      sum += r.x + r.y
    end
  end
  return sum
end
