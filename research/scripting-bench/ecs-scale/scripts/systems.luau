--!strict
-- The large-scale ECS systems in Luau. The host copies each chunk's term columns into buffers
-- (Luau cannot view host memory), calls `run(sys, n, a, b, c)` and copies written columns back.
-- `host_get(lo, hi)` returns an entity's Pos as three numbers (nil if missing); `host_send`,
-- `host_spawn` and `host_despawn` record commands. Entities are two u32s, low then high.

local DT: number
do
  local t = buffer.create(4)
  buffer.writef32(t, 0, 1 / 60)
  DT = buffer.readf32(t, 0)
end
local STEER_GAIN, COHESION, BOUND, VIEW_R2, ANCHORS = 2, 0.5, 120, 3600, 8
local frame, every = 0, 100
local AX = buffer.create(12 * 8)

function set_frame(f: number, e: number)
  frame, every = f, e
end

local function integrate(n: number, p: buffer, v: buffer): number
  for i = 0, n - 1 do
    local o = i * 12
    buffer.writef32(p, o, buffer.readf32(p, o) + buffer.readf32(v, o) * DT)
    buffer.writef32(p, o + 4, buffer.readf32(p, o + 4) + buffer.readf32(v, o + 4) * DT)
    buffer.writef32(p, o + 8, buffer.readf32(p, o + 8) + buffer.readf32(v, o + 8) * DT)
  end
  return 0
end

local function steer(n: number, t: buffer, p: buffer, v: buffer): number
  local k = STEER_GAIN * DT
  for i = 0, n - 1 do
    local x, y, z = host_get(buffer.readu32(t, i * 8), buffer.readu32(t, i * 8 + 4))
    if x then
      local o = i * 12
      local dx = x - buffer.readf32(p, o)
      local dy = y - buffer.readf32(p, o + 4)
      local dz = z - buffer.readf32(p, o + 8)
      local s = k / math.sqrt(dx * dx + dy * dy + dz * dz + 1)
      buffer.writef32(v, o, buffer.readf32(v, o) + dx * s)
      buffer.writef32(v, o + 4, buffer.readf32(v, o + 4) + dy * s)
      buffer.writef32(v, o + 8, buffer.readf32(v, o + 8) + dz * s)
    end
  end
  return 0
end

local function flock(n: number, p: buffer, v: buffer): number
  for k = 0, ANCHORS - 1 do
    local x, y, z = host_get(k, 1)
    buffer.writef32(AX, k * 12, x)
    buffer.writef32(AX, k * 12 + 4, y)
    buffer.writef32(AX, k * 12 + 8, z)
  end
  local c = COHESION * DT
  for i = 0, n - 1 do
    local o = i * 12
    local x, y, z = buffer.readf32(p, o), buffer.readf32(p, o + 4), buffer.readf32(p, o + 8)
    local best, bi = math.huge, 0
    for k = 0, ANCHORS - 1 do
      local dx = buffer.readf32(AX, k * 12) - x
      local dy = buffer.readf32(AX, k * 12 + 4) - y
      local dz = buffer.readf32(AX, k * 12 + 8) - z
      local d2 = dx * dx + dy * dy + dz * dz
      if d2 < best then
        best, bi = d2, k
      end
    end
    local a = bi * 12
    buffer.writef32(v, o, buffer.readf32(v, o) + (buffer.readf32(AX, a) - x) * c)
    buffer.writef32(v, o + 4, buffer.readf32(v, o + 4) + (buffer.readf32(AX, a + 4) - y) * c)
    buffer.writef32(v, o + 8, buffer.readf32(v, o + 8) + (buffer.readf32(AX, a + 8) - z) * c)
  end
  return 0
end

local function bounds(n: number, p: buffer, v: buffer): number
  for i = 0, 3 * n - 1 do
    local o = i * 4
    local x = buffer.readf32(p, o)
    if x > BOUND then
      buffer.writef32(p, o, BOUND)
      buffer.writef32(v, o, -buffer.readf32(v, o))
    elseif x < -BOUND then
      buffer.writef32(p, o, -BOUND)
      buffer.writef32(v, o, -buffer.readf32(v, o))
    end
  end
  return 0
end

local function cull(n: number, p: buffer, f: buffer): number
  for i = 0, n - 1 do
    local o = i * 12
    local x, y, z = buffer.readf32(p, o), buffer.readf32(p, o + 4), buffer.readf32(p, o + 8)
    buffer.writeu32(f, i * 8, if x * x + y * y + z * z < VIEW_R2 then 1 else 0)
  end
  return 0
end

local function regen(n: number, h: buffer): number
  for i = 0, n - 1 do
    local o = i * 12
    local hp = buffer.readf32(h, o) + buffer.readf32(h, o + 8) * DT
    local max = buffer.readf32(h, o + 4)
    buffer.writef32(h, o, if hp < 0 then 0 elseif hp > max then max else hp)
  end
  return 0
end

local function cooldown(n: number, c: buffer): number
  for i = 0, n - 1 do
    local o = i * 8
    local t = buffer.readf32(c, o) - DT
    if t <= 0 then
      t += buffer.readf32(c, o + 4)
    end
    buffer.writef32(c, o, t)
  end
  return 0
end

local function count(n: number, h: buffer, f: buffer): number
  local k = 0
  for i = 0, n - 1 do
    if buffer.readu32(f, i * 8) ~= 0 and buffer.readf32(h, i * 12) < 0.5 * buffer.readf32(h, i * 12 + 4) then
      k += 1
    end
  end
  return k
end

local function random(n: number, t: buffer, a: buffer): number
  for i = 0, n - 1 do
    local x, y, z = host_get(buffer.readu32(t, i * 8), buffer.readu32(t, i * 8 + 4))
    if x then
      local o = i * 12
      buffer.writef32(a, o, buffer.readf32(a, o) + x)
      buffer.writef32(a, o + 4, buffer.readf32(a, o + 4) + y)
      buffer.writef32(a, o + 8, buffer.readf32(a, o + 8) + z)
    end
  end
  return 0
end

local function send(n: number, e: buffer, h: buffer): number
  for i = 0, n - 1 do
    local lo = buffer.readu32(e, i * 8)
    if (lo + frame) % every == 0 then
      host_send(lo, buffer.readu32(e, i * 8 + 4), buffer.readf32(h, i * 12))
    end
  end
  return 0
end

-- Event records: entity (two u32s), amount (f32), padding.
local function read(n: number, r: buffer): number
  local sum = 0
  for i = 0, n - 1 do
    sum += buffer.readf32(r, i * 16 + 8)
  end
  return sum
end

local function churn(n: number, e: buffer, p: buffer, v: buffer): number
  for i = 0, n - 1 do
    local lo = buffer.readu32(e, i * 8)
    if (lo + frame) % every == 0 then
      host_despawn(lo, buffer.readu32(e, i * 8 + 4))
      local o = i * 12
      host_spawn(
        buffer.readf32(p, o) + 1, buffer.readf32(p, o + 4) + 1, buffer.readf32(p, o + 8) + 1,
        buffer.readf32(v, o), buffer.readf32(v, o + 4), buffer.readf32(v, o + 8)
      )
    end
  end
  return 0
end

local SYSTEMS = { [0] = integrate, steer, flock, bounds, cull, regen, cooldown, count, random, send, read, churn }

function run(s: number, n: number, a: buffer, b: buffer?, c: buffer?): number
  return (SYSTEMS[s] :: any)(n, a, b, c)
end
