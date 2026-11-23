"""Relay 09: a coolant relay on a harbour pier at dusk.

The collision boxes (`solid=True` and `collide`) are the playable layout that the drones' patrol routes
are planned around; the dressing around them never collides.
"""

import math

from relay_kit import (beam, block, chamfer_box, collide, flange, lathe, luna_turn, paint, pipe, prism, ring,
                       sign, sphere, torus, tube)
from relay_palette import (amber, amber_screen, concrete, copper, enamel, enamel_clean, frame, glass, graphite,
                           grille, hazard, line_yellow, mint, mint_screen, mint_soft, orange, plate, plinth,
                           red, steel, stencil, teal, white)

sea = paint("Harbour water", (0.006, 0.020, 0.030), 0.0, 0.07, pattern="paint", uv=0.05, normal=0.4)
container_colors = [paint(f"Container {i}", c, 0.3, 0.5, pattern="grille", uv=0.5)
                    for i, c in enumerate([(0.45, 0.07, 0.03), (0.04, 0.16, 0.30), (0.55, 0.38, 0.05),
                                           (0.10, 0.26, 0.20), (0.50, 0.50, 0.48)])]
windows = paint("Lit windows", (1.0, 0.70, 0.40), glow=3.0)


# ---------------------------------------------------------------------------------------------
# Reusable dressing

def fixture(g, at, size, glow, normal):
    """A lamp: a dark housing with its lit face on the side `normal` points to (a Luna axis)."""
    nx, ny, nz = normal
    sx, sy, sz = size
    block(g, at, (sx + 0.08, sy + 0.08, sz + 0.08), frame, bevel=0.02)
    lit = (at[0] + nx * (sx / 2 + 0.03), at[1] + ny * (sy / 2 + 0.03), at[2] + nz * (sz / 2 + 0.03))
    thin = (sx if not nx else 0.03, sy if not ny else 0.03, sz if not nz else 0.03)
    block(g, lit, thin, glow, bevel=0.008)


def railing(g, a, b, y, posts=1.6, colour=None):
    """Guard rail from (x, z) a to b on a floor at height y: posts, top and knee rails, toe board."""
    colour = colour or orange
    (ax, az), (bx, bz) = a, b
    length = math.hypot(bx - ax, bz - az)
    count = max(1, round(length / posts))
    for i in range(count + 1):
        t = i / count
        x, z = ax + (bx - ax) * t, az + (bz - az) * t
        block(g, (x, y + 0.53, z), (0.06, 1.06, 0.06), colour, bevel=0.012)
    for h, w in ((1.06, 0.07), (0.55, 0.045)):
        beam(g, (ax, y + h, az), (bx, y + h, bz), w, colour, bevel=0.012)
    beam(g, (ax, y + 0.06, az), (bx, y + 0.06, bz), 0.03, frame, bevel=0.004, height=0.12)


def truss(g, a, b, height, chord=0.22, web=0.12, panels=None, material=None):
    """A flat Warren truss between points a and b (its bottom chord), `height` tall."""
    material = material or frame
    ax, ay, az = a
    bx, by, bz = b
    length = math.dist(a, b)
    panels = panels or max(2, round(length / max(height, 0.8)))
    beam(g, a, b, chord, material)
    beam(g, (ax, ay + height, az), (bx, by + height, bz), chord, material)
    for i in range(panels + 1):
        t = i / panels
        p = (ax + (bx - ax) * t, ay + (by - ay) * t, az + (bz - az) * t)
        beam(g, p, (p[0], p[1] + height, p[2]), web, material)
        if i < panels:
            t2 = (i + 1) / panels
            q = (ax + (bx - ax) * t2, ay + (by - ay) * t2, az + (bz - az) * t2)
            low, high = (p, q) if i % 2 == 0 else (q, p)
            beam(g, low, (high[0], high[1] + height, high[2]), web, material)


def stairs(g, x, z_low, z_high, width, top, steps, solid_steps=None):
    """A flight rising along z (from z_low to z_high), treads of plate with hazard noses."""
    direction = 1 if z_high > z_low else -1
    run = abs(z_high - z_low) / steps
    for i in range(steps):
        h = (i + 1) * top / steps
        z = z_low + direction * (i + 0.5) * run
        block(g, (x, h - 0.06, z), (width - 0.24, 0.12, run + 0.02), plate, bevel=0.01)
        block(g, (x, h / 2 - 0.06, z), (width - 0.30, h - 0.12, run - 0.04), graphite, bevel=0.01)
        block(g, (x, h - 0.035, z - direction * (run / 2 - 0.05)), (width - 0.26, 0.075, 0.09), hazard,
              bevel=0.008)
    for side in (-1, 1):
        sx = x + side * (width / 2 - 0.06)
        beam(g, (sx, 0.0, z_low - direction * 0.3), (sx, top, z_high), 0.12, frame, height=0.32)
        beam(g, (sx, 1.02, z_low - direction * 0.3), (sx, top + 1.02, z_high), 0.06, orange)
        for i in (0, steps // 2, steps):
            t = i / steps
            block(g, (sx, t * top + 0.52, z_low + direction * abs(z_high - z_low) * t), (0.055, 1.0, 0.055),
                  orange, bevel=0.01)


def stairs_x(g, x_low, x_high, z, width, top, steps):
    """A flight rising along x."""
    direction = 1 if x_high > x_low else -1
    run = abs(x_high - x_low) / steps
    for i in range(steps):
        h = (i + 1) * top / steps
        x = x_low + direction * (i + 0.5) * run
        block(g, (x, h - 0.06, z), (run + 0.02, 0.12, width - 0.24), plate, bevel=0.01)
        block(g, (x, h / 2 - 0.06, z), (run - 0.04, h - 0.12, width - 0.30), graphite, bevel=0.01)
        block(g, (x - direction * (run / 2 - 0.05), h - 0.035, z), (0.09, 0.075, width - 0.26), hazard,
              bevel=0.008)
    for side in (-1, 1):
        sz = z + side * (width / 2 - 0.06)
        beam(g, (x_low - direction * 0.3, 0.0, sz), (x_high, top, sz), 0.12, frame, height=0.32)
        beam(g, (x_low - direction * 0.3, 1.02, sz), (x_high, top + 1.02, sz), 0.06, orange)
        for i in (0, steps // 2, steps):
            t = i / steps
            block(g, (x_low + direction * abs(x_high - x_low) * t, t * top + 0.52, sz), (0.055, 1.0, 0.055),
                  orange, bevel=0.01)


def column(g, at, height, width, accent=None, solid_size=None):
    """A structural column: dark chamfered shaft, enamel inset, lit strip, base and cap."""
    x, _, z = at
    chamfer_box(g, (x, height / 2, z), (width, height, width), width * 0.18, frame, bevel=0.02)
    for face in (-1, 1):
        block(g, (x, height / 2, z + face * (width / 2 + 0.01)), (width * 0.5, height * 0.8, 0.02), enamel,
              bevel=0.006)
        if accent is not None:
            block(g, (x, height * 0.55, z + face * (width / 2 + 0.03)), (0.06, height * 0.42, 0.025), accent,
                  bevel=0.006)
    block(g, (x, 0.18, z), (width + 0.3, 0.36, width + 0.3), plinth, bevel=0.04)
    block(g, (x, height - 0.1, z), (width + 0.16, 0.2, width + 0.16), frame, bevel=0.03)


def hazard_floor(g, at, size):
    block(g, (at[0], 0.004, at[1]), (size[0], 0.008, size[1]), hazard, bevel=0.0)


def lane(g, a, b, width=0.12):
    beam(g, (a[0], 0.004, a[1]), (b[0], 0.004, b[1]), width, line_yellow, bevel=0.0, height=0.008)


# ---------------------------------------------------------------------------------------------
# Ground

def ground():
    g = "Deck"
    block(g, (0, -0.31, 0), (72, 0.6, 56), concrete, bevel=0.04, solid=True)
    block("Pier", (0, -3.4, 0), (73.2, 6.0, 57.2), plinth, bevel=0.08)
    for x in range(-36, 37, 6):
        for z, face in ((-28.6, -1), (28.6, 1)):
            block("Pier", (x, -3.0, z + face * 0.3), (0.9, 6.6, 0.7), plinth, bevel=0.06)
    for z in range(-24, 25, 6):
        for x, face in ((-36.6, -1), (36.6, 1)):
            block("Pier", (x + face * 0.3, -3.0, z), (0.7, 6.6, 0.9), plinth, bevel=0.06)
    block("Pier", (47, -3.4, 7), (22.4, 6.0, 25), plinth, bevel=0.08)
    block("Pier", (37.1, -0.65, 7), (2.4, 0.5, 6.0), plate, bevel=0.02)
    block("Harbour", (0, -4.6, 0), (900, 0.2, 900), sea, bevel=0.0)

    # Painted walkways, hazard bands and drains.
    for x in (-2.4, 2.4):
        lane(g, (x, 22.0), (x, 0.4))
    for x in (-13.6, 13.6):
        lane(g, (x, 20.0), (x, -20.0))
    lane(g, (-13.6, 20.0), (13.6, 20.0))
    lane(g, (-13.6, -20.0), (-8.2, -20.0))
    lane(g, (8.2, -20.0), (13.6, -20.0))
    for k in range(8):
        a, b = k * math.tau / 8 + math.pi / 8, (k + 1) * math.tau / 8 + math.pi / 8
        r = 5.15
        beam(g, (r * math.cos(a), 0.004, -6 + r * math.sin(a)), (r * math.cos(b), 0.004, -6 + r * math.sin(b)),
             0.38, hazard, bevel=0.0, height=0.008)
    for x in (-5.9, 5.9):
        block(g, (x, 0.006, 0.0), (0.5, 0.012, 44.0), graphite, bevel=0.0)
        for rail in (-0.16, 0.16):
            block(g, (x + rail, 0.014, 0.0), (0.06, 0.03, 44.0), steel, bevel=0.0)
        for z in range(-21, 22, 3):
            block(g, (x, 0.02, z), (0.3, 0.02, 0.08), mint if x < 0 else amber, bevel=0.004)
    for x in (-23.5, 23.5):
        block(g, (x, 0.006, 16.0), (0.5, 0.012, 21.0), graphite, bevel=0.0)
        for rail in (-0.16, 0.16):
            block(g, (x + rail, 0.014, 16.0), (0.06, 0.03, 21.0), steel, bevel=0.0)
    for x, z in [(-8.5, 15.0), (8.5, 15.0), (-20.0, 4.0), (20.0, 4.0), (0.0, -20.5), (-13.6, -6.0),
                 (13.6, -6.0)]:
        block(g, (x, 0.004, z), (1.6, 0.012, 0.9), grille, bevel=0.0)
    for x, z, text in [(-8.0, 13.4, "INTAKE YARD"), (-25.0, 6.2, "COOLANT"), (25.0, 6.2, "CARGO"),
                       (0, -21.6, "VAULT")]:
        sign(g, (x, 0.012, z), text, 0.5, stencil, floor=True, depth=0.002)


# ---------------------------------------------------------------------------------------------
# Perimeter

def perimeter_wall(g, axis, fixed, lo, hi, inward, height, accent, solid):
    """A wall running along `axis` ('x' or 'z') at `fixed`, its face toward `inward` (+1 or -1)."""
    thick = 0.9

    def at(u, y, depth):
        """A point `u` along the wall, `depth` metres in front of the wall's centre plane."""
        return (u, y, fixed + inward * depth) if axis == "x" else (fixed + inward * depth, y, u)

    def size(length, h, depth):
        return (length, h, depth) if axis == "x" else (depth, h, length)

    mid = (lo + hi) / 2
    span = hi - lo
    block(g, at(mid, height / 2, 0.0), size(span, height, thick), enamel, bevel=0.03, solid=False)
    collide(at(mid, solid[0], 0.0), size(span, solid[1], thick))
    block(g, at(mid, 0.35, 0.52), size(span, 0.7, 0.16), plinth, bevel=0.03)
    block(g, at(mid, height - 0.2, 0.55), size(span, 0.4, 0.22), frame, bevel=0.03)
    block(g, at(mid, height + 0.35, 0.1), size(span, 0.7, 1.0), frame, bevel=0.03)
    block(g, at(mid, height - 0.55, 0.78), size(span, 0.06, 0.3), steel, bevel=0.01)
    pipe_material = teal if accent is mint else copper
    pipe(g, [at(lo + 0.6, height - 1.05, 0.85), at(hi - 0.6, height - 1.05, 0.85)], 0.16, pipe_material)
    bays = list(range(int(lo) + 3, int(hi) - 2, 6))
    for n, u in enumerate(bays):
        # Pilasters carrying a lamp; bays alternate between vents, panels and screens.
        block(g, at(u, height / 2 + 0.6, 0.62), size(0.7, height + 1.2, 0.34), frame, bevel=0.04)
        block(g, at(u, height * 0.55, 0.81), size(0.08, height * 0.5, 0.03), accent, bevel=0.008)
        fixture(g, at(u, height - 0.85, 0.95), size(0.5, 0.18, 0.2), white, (0, -1, 0))
        block(g, at(u, height - 1.05, 0.83), size(0.16, 0.5, 0.1), frame, bevel=0.01)
        bay = u + 3.0
        if bay > hi - 1.5:
            continue
        kind = n % 3
        if kind == 0:
            block(g, at(bay, 1.9, 0.48), size(3.2, 1.6, 0.06), grille, bevel=0.01)
            block(g, at(bay, 1.9, 0.46), size(3.4, 1.8, 0.04), frame, bevel=0.01)
        elif kind == 1:
            block(g, at(bay, 2.2, 0.48), size(1.4, 0.8, 0.05), mint_screen if accent is mint else amber_screen,
                  bevel=0.005)
            block(g, at(bay, 2.2, 0.46), size(1.6, 1.0, 0.05), frame, bevel=0.01)
            block(g, at(bay, 1.25, 0.5), size(2.6, 0.05, 0.08), accent, bevel=0.008)
        else:
            block(g, at(bay, 1.55, 0.48), size(2.2, 2.6, 0.05), graphite, bevel=0.01)
            block(g, at(bay, 2.95, 0.5), size(2.4, 0.2, 0.08), hazard, bevel=0.008)
            fixture(g, at(bay, 3.25, 0.6), size(0.24, 0.24, 0.12), amber,
                    (0, 0, inward) if axis == "x" else (inward, 0, 0))


def outer_shell():
    perimeter_wall("North wall", "x", -28, -36, 36, 1, 6.2, amber, (2.8, 5.6))
    perimeter_wall("South wall", "x", 28, -36, 36, -1, 5.4, mint, (2.4, 4.8))
    perimeter_wall("West wall", "z", -36, -28, 28, 1, 6.2, mint, (2.8, 5.6))
    perimeter_wall("East wall", "z", 36, -28, 28, -1, 6.2, amber, (2.8, 5.6))
    # Corner towers.
    # Outside the corners, so their inner faces stay behind the walls a pilot can reach.
    for x in (-37.4, 37.4):
        for z in (-29.4, 29.4):
            g = "Corner towers"
            chamfer_box(g, (x, 4.4, z), (3.2, 8.8, 3.2), 0.6, frame, bevel=0.04)
            block(g, (x, 4.0, z), (3.0, 6.0, 3.3), enamel, bevel=0.03)
            block(g, (x, 8.95, z), (3.5, 0.3, 3.5), graphite, bevel=0.04)
            tube(g, (x, 9.6, z), 0.08, 1.2, steel, sides=12)
            sphere(g, (x, 10.25, z), 0.12, red, segments=12, rings=8)
            for face in (-1, 1):
                block(g, (x + face * 1.62, 6.0, z), (0.04, 2.4, 0.12), amber if x > 0 else mint, bevel=0.01)
    # The intake door behind the arrival gate.
    g = "South wall"
    block(g, (0, 2.5, 27.4), (11.0, 5.0, 0.3), frame, bevel=0.03)
    for i in range(10):
        block(g, (0, 0.25 + i * 0.47, 27.22), (10.4, 0.42, 0.08), graphite, bevel=0.02)
    for x in (-5.5, 5.5):
        block(g, (x, 2.5, 27.3), (0.42, 5.0, 0.32), hazard, bevel=0.02)
    block(g, (0, 5.15, 27.3), (11.4, 0.3, 0.32), hazard, bevel=0.02)


# ---------------------------------------------------------------------------------------------
# The reactor and its coolant stacks

def reactor():
    g = "Reactor"
    x0, z0 = 0.0, -6.0
    collide((0, 0.37, -6), (7.5, 0.74, 7.16))
    collide((0, 3.41, -6), (4.54, 6.78, 4.54))
    chamfer_box(g, (x0, 0.37, z0), (7.5, 0.74, 7.16), 1.7, graphite, bevel=0.06)
    chamfer_box(g, (x0, 0.76, z0), (6.9, 0.06, 6.6), 1.55, plate, bevel=0.01)
    lathe(g, (x0, 0, z0), [(0.74, 3.35), (1.05, 3.35), (1.35, 3.0), (1.6, 2.95)], frame, sides=64)
    # The drum stays inside 2.62 m of its axis: a pilot on the plinth keeps its eye 2.71 m out.
    lathe(g, (x0, 0, z0), [(1.6, 2.55), (3.4, 2.55), (3.55, 2.45)], enamel, sides=64)
    lathe(g, (x0, 0, z0), [(3.4, 2.2), (6.3, 2.2)], mint_soft, sides=48)
    lathe(g, (x0, 0, z0), [(6.2, 2.45), (6.35, 2.58), (7.6, 2.58), (7.7, 2.53)], enamel, sides=64)
    lathe(g, (x0, 0, z0), [(7.7, 2.53), (8.2, 2.36), (8.7, 1.97), (9.05, 1.4), (9.2, 1.1)], enamel_clean, sides=64)
    ring(g, (x0, 1.62, z0), 3.04, 0.2, 0.3, frame, sides=64)
    for y, r in [(3.48, 2.5), (4.85, 2.36), (6.25, 2.5), (7.0, 2.56), (7.68, 2.56)]:
        ring(g, (x0, y, z0), r + 0.06, 0.2, 0.3, frame, sides=64)
    torus(g, (x0, 7.35, z0), 2.6, 0.035, amber, major_segments=96, minor_segments=6)
    torus(g, (x0, 3.15, z0), 2.57, 0.03, mint, major_segments=96, minor_segments=6)
    for i in range(16):
        a = i * math.tau / 16
        c, s = math.cos(a), math.sin(a)
        # Ribs frame the glowing core; between them the core shows.
        block(g, (2.38 * c, 4.85, z0 + 2.38 * s), (0.36, 3.0, 0.42), frame, bevel=0.05, yaw=-a)
        block(g, (2.55 * c, 2.5, z0 + 2.55 * s), (0.14, 1.6, 0.12), frame, bevel=0.02, yaw=-a)
        if i % 2 == 0:
            block(g, (3.0 * c, 1.15, z0 + 3.0 * s), (0.5, 0.5, 0.42), graphite, bevel=0.06, yaw=-a)
            sphere(g, (3.27 * c, 1.15, z0 + 3.27 * s), 0.08, steel, segments=12, rings=6)
    # Heat exchanger crown and beacon.
    for i in range(7):
        ring(g, (x0, 9.25 + i * 0.13, z0), 1.25, 0.06, 0.35, copper, sides=48)
    lathe(g, (x0, 0, z0), [(9.2, 0.95), (10.25, 0.95), (10.45, 0.6), (10.6, 0.0)], frame, sides=48)
    tube(g, (x0, 11.3, z0), 0.06, 1.5, steel, sides=12)
    sphere(g, (x0, 12.1, z0), 0.16, red, segments=16, rings=8)
    sphere(g, (x0, 10.7, z0), 0.3, mint, scale=(1, 0.4, 1), segments=24, rings=10)
    # Name plate facing the yard.
    block(g, (x0, 2.45, z0 + 2.545), (3.0, 0.9, 0.1), frame, bevel=0.03)
    block(g, (x0, 2.45, z0 + 2.6), (2.8, 0.72, 0.01), glass, bevel=0.0)
    sign(g, (x0, 2.45, z0 + 2.61), "RELAY 09", 0.46, white, depth=0.01)
    # Floor lamps at the plinth's corners.
    for k in range(4):
        a = math.pi / 4 + k * math.pi / 2
        fixture(g, (3.3 * math.cos(a), 0.9, z0 + 3.2 * math.sin(a)), (0.3, 0.12, 0.3), mint, (0, 1, 0))


def coolant_lines():
    g = "Conduits"
    for x in (-10.0, 10.0):
        for z in (-16.0, 4.0):
            collide((x, 2.89, z), (1.42, 5.78, 1.42))
            chamfer_box(g, (x, 2.89, z), (1.42, 5.78, 1.42), 0.26, frame, bevel=0.03)
            for face in (-1, 1):
                block(g, (x, 3.0, z + face * 0.72), (0.5, 4.2, 0.04), enamel, bevel=0.008)
                block(g, (x + face * 0.72, 3.0, z), (0.04, 4.2, 0.5), enamel, bevel=0.008)
                block(g, (x, 3.4, z + face * 0.75), (0.08, 3.0, 0.03), mint if x < 0 else amber, bevel=0.006)
            chamfer_box(g, (x, 0.25, z), (2.2, 0.5, 2.2), 0.4, plinth, bevel=0.04)
            chamfer_box(g, (x, 5.9, z), (1.7, 0.24, 1.7), 0.3, graphite, bevel=0.03)
            block(g, (x, 1.7, z + 0.76), (0.6, 0.4, 0.04), mint_screen if x < 0 else amber_screen, bevel=0.004)
            torus(g, (x + 0.78, 1.5, z), 0.2, 0.025, orange, axis="x", major_segments=24, minor_segments=8)
            tube(g, (x + 0.75, 1.5, z), 0.03, 0.1, steel, axis="x", sides=12)
        # Overhead line between the stacks, and drops into the reactor.
        line = teal if x < 0 else copper
        pipe(g, [(x, 6.1, -16.0), (x, 6.1, 4.0)], 0.27, line)
        for z in range(-14, 3, 3):
            ring(g, (x, 6.1, z), 0.34, 0.16, 0.08, steel, axis="z", sides=32)
            block(g, (x, 6.6, z), (0.12, 0.7, 0.12), frame, bevel=0.01)
        for zs in (-16.0, 4.0):
            # Feeds from each stack into the reactor's upper drum.
            dx, dz = -x, -6.0 - zs
            length = math.hypot(dx, dz)
            ux, uz = dx / length, dz / length
            ex, ez = -ux * 2.65, -6.0 - uz * 2.65
            pipe(g, [(x, 6.1, zs), (x + ux * 1.4, 6.9, zs + uz * 1.4), (ex, 6.9, ez)], 0.24, line, bend=0.8)
            flange(g, (ex + ux * 0.1, 6.9, ez + uz * 0.1), (ux, 0, uz), 0.24, steel)
            flange(g, (x + ux * 3.0, 6.9, zs + uz * 3.0), (ux, 0, uz), 0.24, steel)


def equipment_units():
    g = "Equipment"
    spots = [(-14, 12), (14, 12), (-12, -15), (12, -15), (-30, 19), (30, 19), (-9, 19), (9, 19), (-29, -20),
             (29, -20), (-15, 2), (15, 2)]
    for n, (x, z) in enumerate(spots):
        collide((x, 0.9, z), (3.5, 1.8, 2.0))
        accent = mint if x < 0 else amber
        kind = n % 3
        block(g, (x, 0.12, z), (3.6, 0.24, 2.1), frame, bevel=0.03)
        if kind == 0:
            # Transformer: louvred cabinet with fins and insulators.
            chamfer_box(g, (x, 0.95, z), (3.4, 1.42, 1.9), 0.18, enamel, bevel=0.03)
            for side in (-1, 1):
                block(g, (x + side * 0.85, 0.95, z + 0.96), (1.3, 0.9, 0.04), grille, bevel=0.008)
            for i in range(11):
                block(g, (x - 1.5 + i * 0.3, 1.72, z), (0.05, 0.14, 1.7), frame, bevel=0.006)
            for i in (-0.9, 0.0, 0.9):
                for k in range(4):
                    ring(g, (x + i, 1.75 + k * 0.07, z - 0.55), 0.1, 0.05, 0.07, enamel_clean, sides=16)
                tube(g, (x + i, 2.1, z - 0.55), 0.03, 0.2, copper, sides=10)
            block(g, (x - 1.2, 1.2, z + 0.97), (0.4, 0.3, 0.02), hazard, bevel=0.004)
        elif kind == 1:
            # Coolant pump: a tank on saddles with valves and a gauge.
            block(g, (x, 0.45, z), (3.3, 0.5, 1.8), graphite, bevel=0.04)
            tube(g, (x, 1.18, z), 0.66, 3.1, teal if x < 0 else orange, axis="x", sides=40)
            for end in (-1, 1):
                sphere(g, (x + end * 1.55, 1.18, z), 0.66, teal if x < 0 else orange, scale=(0.28, 1, 1))
            for s in (-1.0, 1.0):
                block(g, (x + s, 0.75, z), (0.25, 0.5, 1.5), frame, bevel=0.02)
                ring(g, (x + s, 1.18, z), 0.69, 0.12, 0.05, frame, axis="x", sides=40)
            torus(g, (x + 0.3, 1.95, z), 0.18, 0.025, orange, major_segments=24, minor_segments=8)
            tube(g, (x + 0.3, 1.85, z), 0.05, 0.2, steel, sides=12)
            block(g, (x - 0.6, 1.2, z + 0.69), (0.5, 0.3, 0.04), accent, bevel=0.006)
        else:
            # Control console: sloped desk with displays.
            block(g, (x, 0.7, z), (3.4, 1.15, 1.9), enamel, bevel=0.04)
            prism(g, (x, 0, z), [(1.275, 0.95), (1.275, -0.95), (1.72, -0.95), (1.5, 0.95)], 3.4, frame,
                  bevel=0.03, axis="x")
            for i in (-1.05, 0.0, 1.05):
                block(g, (x + i, 1.625, z), (0.9, 0.03, 0.62), mint_screen if x < 0 else amber_screen,
                      bevel=0.004, turn=luna_turn(0, 0.115))
            for i in range(6):
                block(g, (x - 1.2 + i * 0.48, 1.2, z + 0.96), (0.16, 0.06, 0.03), accent if i % 2 else red,
                      bevel=0.006)
        block(g, (x, 1.82, z), (3.56, 0.05, 2.06), frame, bevel=0.01)


# ---------------------------------------------------------------------------------------------
# Gantries, crosswalk, galleries

def gantry(side):
    g = "West gantry" if side < 0 else "East gantry"
    accent = mint if side < 0 else amber
    x = side * 22
    collide((x, 1.28, -10), (13, 2.56, 14))
    collide((x, 2.56, -10), (13.2, 0.22, 14.2))
    block(g, (x, 1.28, -10), (12.8, 2.56, 13.8), enamel, bevel=0.04)
    block(g, (x, 2.56, -10), (13.2, 0.22, 14.2), frame, bevel=0.03)
    block(g, (x, 2.675, -10), (13.0, 0.02, 14.0), plate, bevel=0.0)
    block(g, (x, 0.2, -10), (13.0, 0.4, 14.0), plinth, bevel=0.03)
    for u in (-6.4, -3.2, 0.0, 3.2, 6.4):
        for face in (-1, 1):
            block(g, (x + u, 1.3, -10 + face * 6.95), (0.4, 2.2, 0.16), frame, bevel=0.03)
            block(g, (x + face * 6.45, 1.3, -10 + u), (0.16, 2.2, 0.4), frame, bevel=0.03)
    # A lit service door and vents on the yard side.
    door_x = x - side * 3.8
    block(g, (door_x, 1.1, -2.93), (1.6, 2.2, 0.06), graphite, bevel=0.01)
    block(g, (door_x, 2.3, -2.9), (1.8, 0.12, 0.1), accent, bevel=0.01)
    block(g, (door_x - side * 1.3, 1.3, -2.9), (0.36, 0.5, 0.04), mint_screen if side < 0 else amber_screen, bevel=0.004)
    inner = x - side * 6.45
    for zz in (-14.5, -6.0):
        block(g, (inner - side * 0.06, 1.3, zz), (0.04, 1.2, 2.4), grille, bevel=0.008)
    for zz in (-12.0, -8.0):
        fixture(g, (inner - side * 0.12, 2.25, zz), (0.12, 0.14, 0.9), accent, (-side, 0, 0))
    block(g, (x, 2.69, -2.98), (13.0, 0.03, 0.18), hazard, bevel=0.0)
    # Stairs down to the yard (the solid steps are the collision).
    for i in range(8):
        h = (i + 1) * (2.66 / 8)
        collide((x, h / 2, 4 - i), (5.6, h, 1.05))
    stairs(g, x, 4.525, -3.525, 5.6, 2.66, 8)
    # Rails around the deck, open at the stairs and the crosswalk.
    y = 2.68
    railing(g, (x + 6.5, -16.95), (x - 6.5, -16.95), y)
    outer, inner_edge = x + side * 6.5, x - side * 6.5
    railing(g, (outer, -16.95), (outer, -3.05), y)
    railing(g, (inner_edge, -14.4), (inner_edge, -3.05), y)
    railing(g, (x - side * 6.5, -3.05), (x - side * 2.9, -3.05), y)
    railing(g, (x + side * 2.9, -3.05), (x + side * 6.5, -3.05), y)
    # Cargo pods on the deck.
    for z in (-14, -9):
        x2 = x + 3.8 * side
        collide((x2, 3.39, z), (2.3, 1.43, 2.6))
        chamfer_box(g, (x2, 3.39, z), (2.2, 1.40, 2.5), 0.2, enamel_clean, bevel=0.03)
        for dz in (-1.2, 1.2):
            block(g, (x2, 3.39, z + dz), (2.32, 1.46, 0.14), frame, bevel=0.02)
        block(g, (x2, 3.6, z), (2.24, 0.16, 2.0), teal if side < 0 else orange, bevel=0.01)
        block(g, (x2, 4.13, z), (2.0, 0.08, 2.2), frame, bevel=0.02)
        fixture(g, (x2 - side * 1.12, 3.3, z), (0.04, 0.12, 0.3), accent, (-side, 0, 0))
    sign(g, (x - side * 0.2, 2.69, -6.0), "MAINTENANCE", 0.5, stencil, floor=True, depth=0.002)
    # Mast lights over the deck.
    for z in (-16.4, -3.6):
        mx = x + side * 6.2
        block(g, (mx, 4.3, z), (0.18, 3.2, 0.18), frame, bevel=0.02)
        beam(g, (mx, 5.8, z), (mx - side * 1.2, 6.0, z), 0.1, frame)
        fixture(g, (mx - side * 1.2, 5.9, z), (0.6, 0.1, 0.3), white, (0, -1, 0))


def crosswalk():
    g = "Crosswalk"
    collide((0, 2.56, -15.9), (31.0, 0.24, 2.65))
    block(g, (0, 2.56, -15.9), (31.0, 0.24, 2.65), frame, bevel=0.03)
    block(g, (0, 2.685, -15.9), (30.8, 0.02, 2.4), plate, bevel=0.0)
    for side in (-1, 1):
        z = -15.9 + side * 1.28
        truss(g, (-15.4, 1.55, z), (15.4, 1.55, z), 1.0, chord=0.16, web=0.09, panels=16)
        railing(g, (-15.4, z), (15.4, z), 2.68)
        for k in range(-14, 15, 4):
            fixture(g, (k, 2.38, z - side * 0.3), (0.8, 0.06, 0.12), mint if k < 0 else amber, (0, -1, 0))
    for x in (-15.6, 15.6):
        block(g, (x, 2.62, -15.9), (0.3, 0.12, 2.7), hazard, bevel=0.01)


def gallery(side):
    west = side < 0
    g = "Coolant gallery" if west else "Logistics mezzanine"
    accent = mint if west else amber
    x, z = 26.6 * side, 15.5
    for n in range(10):
        height = (n + 1) * 0.32
        collide((side * (15.9 + n * 0.60), height / 2, z), (0.60, height, 4.1))
    stairs_x(g, side * 15.6, side * 21.6, z, 4.1, 3.2, 10)
    collide((x, 3.03, z), (10.0, 0.34, 9.2))
    block(g, (x, 3.03, z), (10.0, 0.34, 9.2), frame, bevel=0.04)
    block(g, (x, 3.205, z), (9.8, 0.02, 9.0), plate, bevel=0.0)
    for dz in (-4.5, 4.5):
        block(g, (x, 2.75, z + dz), (10.0, 0.5, 0.2), enamel, bevel=0.02)
    for dx in (-4.3, 4.3):
        for dz in (-3.83, 3.83):
            at = (x + dx, 1.90, z + dz)
            collide(at, (0.47, 3.80, 0.48))
            chamfer_box(g, at, (0.47, 3.80, 0.48), 0.08, frame, bevel=0.02)
            block(g, (at[0], 0.15, at[2]), (0.8, 0.3, 0.8), plinth, bevel=0.03)
            beam(g, (at[0], 2.2, at[2]), (at[0] - math.copysign(1.5, dx), 2.86, at[2]), 0.16, frame)
    for i in range(6):
        fixture(g, (x - 3.7 + 1.48 * i, 2.78, z), (0.7, 0.05, 0.3), white, (0, -1, 0))
    y = 3.22
    railing(g, (x - 5.0, z + 4.55), (x + 5.0, z + 4.55), y)
    railing(g, (x - 5.0, z - 4.55), (x + 5.0, z - 4.55), y)
    railing(g, (x + side * 5.0, z - 4.55), (x + side * 5.0, z + 4.55), y)
    railing(g, (x - side * 5.0, z + 2.1), (x - side * 5.0, z + 4.55), y)
    railing(g, (x - side * 5.0, z - 4.55), (x - side * 5.0, z - 2.1), y)
    block(g, (x, 3.6, z + 4.75), (6.4, 0.5, 0.12), frame, bevel=0.02)
    sign(g, (x, 3.6, z + 4.82), "COOLANT GALLERY" if west else "CARGO MEZZANINE", 0.3, accent, depth=0.008)
    for n in range(3):
        tank_x = x + side * (3.29 if west else 2.86)
        tank_z = 11.89 + n * 1.72
        if west:
            collide((tank_x, 4.30, tank_z), (1.08, 2.24, 1.08))
            lathe(g, (tank_x, 3.2, tank_z), [(0.0, 0.48), (0.1, 0.56), (2.0, 0.56), (2.25, 0.42), (2.4, 0.18)],
                  teal, sides=40)
            for y2 in (3.5, 4.5, 5.0):
                ring(g, (tank_x, y2, tank_z), 0.6, 0.12, 0.08, steel, sides=40)
            block(g, (tank_x - side * 0.57, 4.3, tank_z), (0.04, 1.2, 0.12), mint, bevel=0.01)
            pipe(g, [(tank_x, 5.6, tank_z), (tank_x, 6.4, tank_z), (tank_x - side * 1.6, 6.4, tank_z)], 0.12,
                 copper)
        else:
            collide((tank_x, 3.89, tank_z), (1.52, 1.35, 1.45))
            chamfer_box(g, (tank_x, 3.89, tank_z), (1.5, 1.33, 1.42), 0.14, orange, bevel=0.03)
            for dx in (-0.6, 0.6):
                block(g, (tank_x + dx, 3.89, tank_z), (0.1, 1.38, 1.48), frame, bevel=0.015)
            block(g, (tank_x, 4.2, tank_z - 0.72), (0.5, 0.2, 0.02), amber_screen, bevel=0.003)
    # A canopy on a truss, lit from below.
    top = 7.2 if west else 6.6
    for dz in (-3.81, 3.81):
        for dx in (-4.3, 4.3):
            beam(g, (x + dx, 3.2, z + dz), (x + dx * 0.9, top, z + dz), 0.3, frame)
        truss(g, (x - 5.1, top - 0.9, z + dz), (x + 5.1, top - 0.9, z + dz), 0.9, chord=0.18, web=0.1, panels=6)
    block(g, (x, top + 0.12, z), (10.6, 0.14, 8.4), graphite, bevel=0.04)
    for k in range(4):
        block(g, (x - 3.6 + k * 2.4, top + 0.21, z), (1.2, 0.06, 7.6), glass, bevel=0.01)
        block(g, (x - 3.6 + k * 2.4, top - 0.03, z), (0.12, 0.05, 6.8), white, bevel=0.01)
    if west:
        for dx in (-3.7, -2.8):
            pipe(g, [(x + dx, 6.3, z - 4.6), (x + dx, 6.3, z + 4.6)], 0.25, teal)
            for off in (-3.6, -1.2, 1.2, 3.6):
                ring(g, (x + dx, 6.3, z + off), 0.32, 0.16, 0.1, steel, axis="z", sides=32)
    else:
        beam(g, (x - 4.0, top - 1.0, z), (x + 4.0, top - 1.0, z), 0.3, orange)
        block(g, (x + 1.0, top - 1.35, z), (0.6, 0.5, 0.5), frame, bevel=0.04)
        tube(g, (x + 1.0, top - 2.3, z), 0.015, 1.6, steel, sides=8)


def service_bays():
    for side, title, accent in [(-1, "WEST SERVICE", mint), (1, "EAST SERVICE", amber)]:
        x = side * 30.4
        g = title.title()
        for z in (-5.5, 4.0, 13.5):
            collide((x - side * 1.75, 2.34, z), (0.5, 4.68, 0.65))
            collide((x + side * 4.18, 2.34, z), (0.58, 4.68, 0.62))
            block(g, (x - side * 1.75, 2.34, z), (0.5, 4.68, 0.65), frame, bevel=0.03)
            block(g, (x - side * 1.75, 2.34, z), (0.24, 4.4, 0.7), enamel, bevel=0.01)
            block(g, (x + side * 4.18, 2.34, z), (0.58, 4.68, 0.62), frame, bevel=0.03)
            block(g, (x + side * 1.2, 4.62, z), (6.6, 0.3, 0.4), frame, bevel=0.03)
            beam(g, (x - side * 1.75, 3.6, z), (x - side * 0.6, 4.5, z), 0.12, frame)
        collide((x + side * 1.15, 4.86, 4), (6.45, 0.21, 20.4))
        block(g, (x + side * 1.15, 4.86, 4), (6.45, 0.21, 20.4), graphite, bevel=0.03)
        block(g, (x + side * 1.15, 5.0, 4), (6.6, 0.1, 20.6), frame, bevel=0.03)
        for z in (-4.0, -0.5, 3.0, 6.5, 10.0, 13.0):
            block(g, (x + side * 1.15, 4.72, z), (4.6, 0.05, 0.3), white, bevel=0.01)
        block(g, (x - side * 1.95, 4.4, 4), (0.08, 0.5, 20.2), accent, bevel=0.01)
        block(g, (x + side * 1.3, 4.25, 14.35), (6.0, 0.6, 0.12), frame, bevel=0.02)
        sign(g, (x + side * 1.3, 4.25, 14.42), title, 0.34, accent, depth=0.008)
        for z in (-1, 8.5):
            for i in range(3):
                at = (side * 34.14, 0.78, z + i * 1.16)
                collide(at, (1.03, 1.55, 1.01))
                block(g, at, (1.0, 1.55, 1.0), enamel_clean, bevel=0.03)
                block(g, (side * 33.62, 0.8, at[2]), (0.04, 1.3, 0.9), frame, bevel=0.005)
                for k in range(4):
                    block(g, (side * 33.6, 1.25 - k * 0.06, at[2]), (0.03, 0.025, 0.5), graphite, bevel=0.0)
                block(g, (side * 33.6, 0.5, at[2] - 0.3), (0.04, 0.08, 0.12), accent, bevel=0.005)
        for z in (-15.0, 17.0):
            lathe(g, (side * 34.3, 0, z), [(0.05, 0.42), (2.9, 0.42), (3.2, 0.3), (3.35, 0.1)],
                  orange if side > 0 else teal, sides=32)
            for h in (0.4, 1.6, 2.8):
                ring(g, (side * 34.3, h, z), 0.46, 0.12, 0.06, frame, sides=32)
            tube(g, (side * 34.3, 3.45, z), 0.06, 0.25, steel, sides=12)


def intake_truss():
    g = "Intake truss"
    for z in (9.0, 24.55):
        for x in (-12.4, 12.4):
            collide((x, 4.64, z), (0.91, 9.28, 0.94))
            column(g, (x, 0, z), 9.28, 0.92, mint if x < 0 else amber)
        truss(g, (-12.4, 8.7, z), (12.4, 8.7, z), 1.3, chord=0.28, web=0.14, panels=10)
        for i in range(8):
            fixture(g, ((i - 3.5) * 2.9, 8.42, z), (1.6, 0.06, 0.32), white, (0, -1, 0))
    for x in (-11.6, 11.6):
        pipe(g, [(x, 8.25, 9.3), (x, 8.25, 24.25)], 0.26, copper)
        for zz in (11.0, 14.0, 17.0, 20.0, 23.0):
            ring(g, (x, 8.25, zz), 0.33, 0.16, 0.09, frame, axis="z", sides=32)
    # The arrival gate at the spawn.
    g = "Arrival"
    for x in (-7.5, 7.5):
        collide((x, 2.65, 23), (1.2, 5.3, 1.15))
        chamfer_box(g, (x, 2.65, 23), (1.2, 5.3, 1.15), 0.24, frame, bevel=0.03)
        block(g, (x, 2.5, 23), (0.6, 4.4, 1.2), enamel, bevel=0.01)
        for face in (-1, 1):
            block(g, (x, 2.6, 23 + face * 0.61), (0.08, 3.8, 0.03), mint, bevel=0.008)
        block(g, (x, 0.2, 23), (1.8, 0.4, 1.7), plinth, bevel=0.04)
    truss(g, (-7.8, 5.0, 23), (7.8, 5.0, 23), 0.9, chord=0.24, web=0.12, panels=8)
    block(g, (0, 5.45, 22.55), (7.0, 0.9, 0.14), frame, bevel=0.03)
    sign(g, (0, 5.45, 22.47), "RELAY 09", 0.6, mint, depth=0.01, yaw=math.pi)
    for x in (-3.0, 3.0):
        fixture(g, (x, 4.85, 23), (1.6, 0.06, 0.3), white, (0, -1, 0))


def vault():
    for x in (-11.5, 11.5):
        g = "Vault"
        collide((x, 2.37, -25.35), (5.5, 4.73, 4.45))
        block(g, (x, 2.37, -25.35), (5.5, 4.73, 4.45), enamel, bevel=0.04)
        block(g, (x, 4.85, -25.35), (5.8, 0.3, 4.7), frame, bevel=0.04)
        block(g, (x, 0.2, -25.35), (5.7, 0.4, 4.6), plinth, bevel=0.03)
        for dx in (-2.4, 0.0, 2.4):
            block(g, (x + dx, 2.4, -23.08), (0.3, 4.5, 0.1), frame, bevel=0.02)
        block(g, (x, 3.6, -23.06), (3.6, 0.7, 0.06), frame, bevel=0.02)
        sign(g, (x, 3.6, -23.02), "COOLANT STACK", 0.26, amber, depth=0.006)
        for n in range(4):
            vx = x - 1.42 + n * 0.93
            tube(g, (vx, 1.5, -22.85), 0.2, 2.2, orange, sides=24)
            ring(g, (vx, 2.62, -22.85), 0.24, 0.1, 0.07, frame, sides=24)
            tube(g, (vx, 2.72, -22.85), 0.12, 0.1, amber, sides=16)
    g = "Vault"
    for z in (-25.0, -20.0):
        hazard_floor(g, (-4.0, z), (0.6, 3.5))
        hazard_floor(g, (4.0, z), (0.6, 3.5))
    g = "Vault bulkhead"
    for side in (-1, 1):
        x = side * 6.65
        collide((x, 4.37, -26.7), (2.50, 8.73, 2.48))
        chamfer_box(g, (x, 4.37, -26.7), (2.5, 8.73, 2.48), 0.45, frame, bevel=0.04)
        block(g, (x, 4.2, -25.44), (1.6, 7.0, 0.06), enamel, bevel=0.01)
        for y in (2.4, 3.5, 4.6, 5.7, 6.8):
            block(g, (x, y, -25.38), (1.3, 0.08, 0.06), red, bevel=0.01)
        beam(g, (side * 5.6, 7.2, -26.5), (side * 3.6, 9.2, -26.5), 0.7, frame)
    block(g, (0, 9.0, -26.5), (9.4, 1.5, 1.9), frame, bevel=0.06)
    block(g, (0, 9.0, -25.53), (8.0, 0.9, 0.04), glass, bevel=0.0)
    sign(g, (0, 9.0, -25.5), "WARDEN VAULT", 0.56, red, depth=0.01)
    # The blast door, closed. It stays behind z = -27.17, clear of an eye against the wall.
    block(g, (0, 3.9, -27.49), (10.9, 7.8, 0.12), graphite, bevel=0.02)
    for side in (-1, 1):
        block(g, (side * 2.62, 3.7, -27.325), (5.2, 7.3, 0.15), enamel, bevel=0.03)
        for y in (1.5, 3.7, 5.9):
            block(g, (side * 2.62, y, -27.22), (4.4, 0.18, 0.06), frame, bevel=0.02)
        block(g, (side * 4.5, 3.7, -27.22), (0.5, 6.4, 0.06), hazard, bevel=0.01)
    block(g, (0, 3.7, -27.24), (0.12, 7.3, 0.1), red, bevel=0.02)
    fixture(g, (0, 7.6, -26.9), (2.0, 0.12, 0.2), red, (0, -1, 0))


def systems_deck():
    g = "Systems deck"
    collide((47, -0.31, 7), (21.5, 0.62, 24))
    block(g, (47, -0.31, 7), (21.5, 0.62, 24), concrete, bevel=0.04)
    for x in (38, 56):
        collide((x, 0.51, 7), (0.6, 1.02, 22))
        block(g, (x, 0.51, 7), (0.6, 1.02, 22), enamel, bevel=0.03)
        block(g, (x, 1.04, 7), (0.7, 0.06, 22.1), frame, bevel=0.01)
        block(g, (x, 1.08, 7), (0.12, 0.03, 21.8), mint, bevel=0.005)
    collide((47, 2.8, -3.7), (19, 5.6, 0.53))
    block(g, (47, 2.8, -3.7), (19, 5.6, 0.53), enamel, bevel=0.03)
    block(g, (47, 5.75, -3.6), (19.4, 0.35, 0.8), frame, bevel=0.03)
    block(g, (47, 0.3, -3.35), (19, 0.6, 0.2), plinth, bevel=0.02)
    for x in (38, 41, 44, 50, 53, 56):
        block(g, (x, 2.9, -3.32), (0.36, 5.8, 0.24), frame, bevel=0.02)
    for x, screen_material in ((42.5, mint_screen), (51.5, mint_screen)):
        block(g, (x, 2.6, -3.38), (3.4, 1.9, 0.06), frame, bevel=0.01)
        block(g, (x, 2.6, -3.34), (3.2, 1.7, 0.03), screen_material, bevel=0.0)
    block(g, (47, 4.45, -3.36), (6.6, 0.7, 0.08), frame, bevel=0.02)
    sign(g, (47, 4.45, -3.31), "SYSTEMS DECK", 0.5, white, depth=0.008)
    for x in range(40, 55, 2):
        block(g, (x, 0.004, 14.6), (0.69, 0.008, 0.18), hazard, bevel=0.0)
    for x in range(40, 55, 4):
        lane(g, (x, -2.6), (x, 18.0), width=0.05)
    for z in range(-1, 19, 4):
        lane(g, (38.6, z), (55.4, z), width=0.05)
    for x in (40.0, 54.0):
        block(g, (x, 3.2, -3.0), (0.16, 6.4, 0.16), frame, bevel=0.02)
        fixture(g, (x, 6.2, -2.5), (0.5, 0.12, 0.8), white, (0, -1, 0))


# ---------------------------------------------------------------------------------------------
# The harbour skyline

def mast(g, at, height):
    """A tapering lattice radio mast with platforms, dishes and aviation lights."""
    x0, y0, z0 = at
    levels = 12
    for i in range(levels):
        y1, y2 = y0 + height * i / levels, y0 + height * (i + 1) / levels
        r1, r2 = 4.2 * (1 - 0.8 * i / levels), 4.2 * (1 - 0.8 * (i + 1) / levels)
        corners1 = [(x0 + sx * r1, y1, z0 + sz * r1) for sx, sz in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        corners2 = [(x0 + sx * r2, y2, z0 + sz * r2) for sx, sz in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        for k in range(4):
            beam(g, corners1[k], corners2[k], 0.32, orange if i % 4 == 3 else enamel_clean)
            beam(g, corners1[k], corners2[(k + 1) % 4], 0.12, frame)
            beam(g, corners2[k], corners2[(k + 1) % 4], 0.16, frame)
        if i in (5, 9):
            block(g, (x0, y2, z0), (r2 * 2 + 1.2, 0.2, r2 * 2 + 1.2), graphite, bevel=0.04)
            sphere(g, (x0 + r2 + 0.5, y2 + 0.5, z0 + r2 + 0.5), 0.18, red, segments=12, rings=6)
            sphere(g, (x0 - r2 - 0.5, y2 + 0.5, z0 + r2 + 0.5), 0.18, red, segments=12, rings=6)
    for k, (dx, dz, yaw) in enumerate([(1.6, 1.6, 0.6), (-1.6, 1.2, -0.7), (0.0, 1.5, 0.1)]):
        y = y0 + height * (0.48 + 0.12 * k)
        lathe(g, (x0 + dx, y, z0 + dz), [(0.0, 1.5), (0.35, 1.2), (0.55, 0.3)], enamel_clean, axis="z",
              sides=32, turn=luna_turn(yaw))
    tube(g, (x0, y0 + height + 4, z0), 0.25, 8, frame, sides=12)
    sphere(g, (x0, y0 + height + 8.2, z0), 0.35, red, segments=12, rings=6)


def cooling_tower(g, at, height, base):
    profile = []
    for i in range(13):
        t = i / 12
        r = base * (1 - 0.42 * math.sin(t * math.pi * 0.82) ** 1.2) * (1 - 0.1 * t)
        profile.append((t * height, r))
    lathe(g, at, profile, concrete, sides=64, caps=False)
    lathe(g, at, [(h, r - 0.4) for h, r in profile][::-1], plinth, sides=64, caps=False)
    for k in range(6):
        a = k * math.tau / 6
        beam(g, (at[0] + base * 0.98 * math.cos(a), at[1], at[2] + base * 0.98 * math.sin(a)),
             (at[0] + base * 0.9 * math.cos(a + 0.4), at[1] + 3.5, at[2] + base * 0.9 * math.sin(a + 0.4)),
             0.6, plinth)
    top = profile[-1][1]
    for k in range(4):
        a = k * math.tau / 4
        sphere(g, (at[0] + top * math.cos(a), at[1] + height + 0.4, at[2] + top * math.sin(a)), 0.35, red,
               segments=10, rings=6)


def crane(g, x, z, yaw):
    """A ship-to-shore container crane."""
    c, s = math.cos(yaw), math.sin(yaw)

    def p(u, y, w):
        return (x + u * c - w * s, y, z + u * s + w * c)

    for u in (-8, 8):
        for w in (-6, 6):
            beam(g, p(u, -4.5, w), p(u * 0.9, 30, w), 1.2, orange)
        beam(g, p(u, 12, -6), p(u, 12, 6), 0.8, orange)
        beam(g, p(u, -3.5, -6), p(u, -3.5, 6), 1.0, frame)
    for w in (-6, 6):
        beam(g, p(-8, 30, w), p(8, 30, w), 1.0, orange)
        beam(g, p(-30, 28, w), p(42, 28, w), 1.1, enamel_clean)
        beam(g, p(-7.2, 30, w), p(0, 46, w * 0.4), 0.7, orange)
        beam(g, p(7.2, 30, w), p(0, 46, w * 0.4), 0.7, orange)
        beam(g, p(0, 46, w * 0.4), p(40, 29, w), 0.25, steel)
        beam(g, p(0, 46, w * 0.4), p(-28, 29, w), 0.25, steel)
    block(g, p(4, 30.6, 0), (6, 3, 6), enamel_clean, bevel=0.1, yaw=-yaw)
    block(g, p(4, 30.6, -3.1), (3, 1.2, 0.1), windows, bevel=0.0, yaw=-yaw)
    for u in (-30, 42):
        sphere(g, p(u, 28.8, 0), 0.4, red, segments=10, rings=6)


def skyline():
    g = "Skyline"
    mast(g, (0, -4.5, -62), 64)
    block(g, (0, -4.0, -62), (16, 1.2, 16), plinth, bevel=0.1)
    block(g, (0, -4.2, -45), (40, 0.6, 22), plinth, bevel=0.1)
    cooling_tower(g, (-70, -4.6, -58), 34, 15)
    cooling_tower(g, (-104, -4.6, -30), 30, 13)
    crane(g, 92, -20, 0.0)
    crane(g, 96, 30, 0.08)
    block(g, (95, -3.4, 5), (40, 2.4, 90), plinth, bevel=0.1)
    # Container stacks along the east quay.
    for i in range(14):
        for j in range(3):
            for k in range(1 + (i * 7 + j * 3) % 4):
                cx, cz = 72 + j * 2.7, -38 + i * 6.4
                block(g, (cx, -2.2 + k * 2.62, cz), (2.44, 2.59, 6.06),
                      container_colors[(i * 3 + j * 5 + k) % len(container_colors)], bevel=0.04)
    # Spherical tanks and plant blocks to the west and north.
    for x, z in [(-60, 10), (-60, 34), (-82, 18)]:
        sphere(g, (x, 10, z), 9, enamel_clean, segments=48, rings=24)
        for k in range(8):
            a = k * math.tau / 8
            block(g, (x + 8 * math.cos(a), 2.5, z + 8 * math.sin(a)), (0.7, 14, 0.7), frame, bevel=0.06)
        torus(g, (x, 10, z), 9.05, 0.15, frame, major_segments=64, minor_segments=6)
    for x, z, w, h, d in [(-38, -58, 18, 16, 12), (30, -60, 22, 20, 14), (52, -44, 14, 12, 18),
                          (-26, -80, 26, 26, 14), (40, -92, 30, 34, 18)]:
        block(g, (x, -4.5 + h / 2, z), (w, h, d), frame, bevel=0.2)
        block(g, (x, -4.5 + h / 2, z + d / 2 + 0.05), (w * 0.9, h * 0.86, 0.1), enamel, bevel=0.05)
        for row in range(int(h / 3.2)):
            block(g, (x, -2.0 + row * 3.2, z + d / 2 + 0.12), (w * 0.8, 0.5, 0.06),
                  windows if (row * 7 + int(x)) % 3 else graphite, bevel=0.0)
        tube(g, (x + w * 0.3, -4.5 + h + 6, z), 1.0, 12, enamel_clean, sides=24)
        tube(g, (x + w * 0.3, -4.5 + h + 12.2, z), 1.1, 0.5, red, sides=24)
    for x, z in [(-120, 60), (120, 80), (-40, 140), (60, 150)]:
        block(g, (x, -4.0, z), (60, 1.5, 30), plinth, bevel=0.1)


def build():
    ground()
    outer_shell()
    reactor()
    coolant_lines()
    equipment_units()
    gantry(-1)
    gantry(1)
    crosswalk()
    gallery(-1)
    gallery(1)
    service_bays()
    intake_truss()
    vault()
    systems_deck()
    skyline()
