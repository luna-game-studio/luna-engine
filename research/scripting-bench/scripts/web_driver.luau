-- Appended to bench.luau for the official Luau web build (Luau compiled to wasm with
-- Emscripten), which has no host bindings: the script times itself with os.clock and prints
-- one JSON record per benchmark. The columns are resident in two buffers (no host copies).

local function now(): number
  return os.clock() * 1000
end

local function record(bench: string, unit: string, samples: { number }, note: string)
  local parts = table.create(#samples)
  for i, s in samples do
    parts[i] = string.format("%.6f", s)
  end
  print(string.format('{"bench":"%s","unit":"%s","note":"%s","samples":[%s]}', bench, unit, note,
    table.concat(parts, ",")))
end

local N = 100000
local P = buffer.create(N * 12)
local V = buffer.create(N * 12)
for i = 0, 3 * N - 1 do
  buffer.writef32(P, i * 4, (i % 200) - 100)
  buffer.writef32(V, i * 4, ((i * 7) % 20) - 10)
end
set_cols(P, V)
local dt = 1 / 60

do
  for _ = 1, 3 do
    integrate(N, dt)
  end
  local s = {}
  for k = 1, 25 do
    local t = now()
    integrate(N, dt)
    s[k] = now() - t
  end
  record("integrate_nocopy", "ms/frame (100k rows)", s, "columns resident in buffers")
end

do
  local count = mandel(128, 128, 100)
  local s = {}
  for k = 1, 10 do
    local t = now()
    count = mandel(128, 128, 100)
    s[k] = now() - t
  end
  record("mandel", "ms/run", s, tostring(count) .. " iterations")
end

-- No allocation benchmark: the official web build's heap is fixed and cannot hold its live set.
