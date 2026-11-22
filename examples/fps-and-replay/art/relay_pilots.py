"""The five pilot models, their first-person emitters, cargo and shot effects.

Each model sits on its body's centre (0.86 m over the deck, 0.48 m under the eye) and faces -z.
"""

import math

import bpy

from relay_kit import (block, chamfer_box, beam, lathe, luna_turn, polygons, prism, register, ring,
                       smooth_hull, sphere, torus, tube)
from relay_palette import (amber, glass, lens_glass, mint, paint, red, rubber, shell, shell_dark,
                           shell_mid, steel, teal, violet, white, enamel_clean, frame, orange)

green = paint("Skimmer green", (0.30, 1.0, 0.34), glow=8.0)
# Class markings, painted so each type reads at a distance even with its lights out.
sentinel_paint = paint("Sentinel marking", (0.86, 0.36, 0.04), 0.0, 0.32)
skimmer_paint = paint("Skimmer marking", (0.12, 0.62, 0.16), 0.0, 0.32)
lancer_paint = paint("Lancer marking", (0.32, 0.14, 0.72), 0.0, 0.32)
warden_paint = paint("Warden marking", (0.62, 0.05, 0.03), 0.0, 0.30)
operator_paint = paint("Operator marking", (0.04, 0.55, 0.45), 0.0, 0.32)


def lens(g, at, radius, glow, depth=None):
    """A forward-facing sensor: a machined bezel, dark glass and a glowing iris."""
    depth = depth or radius * 0.5
    x, y, z = at
    ring(g, (x, y, z + depth * 0.2), radius, depth, radius * 0.28, steel, axis="z", sides=40)
    lathe(g, (x, y, z), [(-depth * 0.1, radius * 0.74), (0.0, radius * 0.76), (depth * 0.4, radius * 0.76)],
          lens_glass, axis="z", sides=40)
    ring(g, (x, y, z - depth * 0.08), radius * 0.46, depth * 0.12, radius * 0.16, glow, axis="z", sides=32)
    sphere(g, (x, y, z - depth * 0.05), radius * 0.16, glow, scale=(1, 1, 0.5), segments=16, rings=8)


def hover(g, at, radius, glow):
    """A downward hover emitter: a flared nozzle with a glowing throat."""
    x, y, z = at
    lathe(g, at, [(0.0, radius * 0.55), (-radius * 0.15, radius * 0.9), (-radius * 0.45, radius),
                  (-radius * 0.5, radius * 0.86), (-radius * 0.2, radius * 0.6)], shell_dark,
          sides=32, closed=True)
    lathe(g, (x, y - radius * 0.32, z), [(0.0, radius * 0.62), (0.0, 0.0)], glow, sides=32)
    torus(g, (x, y - radius * 0.47, z), radius * 0.93, radius * 0.05, glow, major_segments=32,
          minor_segments=6)


def operator():
    g = "Operator"
    # Chest and abdomen.
    smooth_hull(g, (0, 0.05, 0.02), [(-0.30, -0.16), (0.30, -0.16), (0.34, 0.06), (0.24, 0.22),
                                     (-0.24, 0.22), (-0.34, 0.06)], 0.46, shell, crease=0.45)
    smooth_hull(g, (0, -0.25, 0.04), [(-0.20, -0.12), (0.20, -0.12), (0.22, 0.10), (-0.22, 0.10)],
                0.24, shell_dark, crease=0.3)
    block(g, (0, 0.10, -0.165), (0.36, 0.05, 0.03), mint, bevel=0.012)
    block(g, (0, 0.18, -0.155), (0.44, 0.12, 0.05), shell_mid, bevel=0.02)
    # Helmet with a wraparound visor.
    sphere(g, (0, 0.44, 0.0), 0.17, shell, scale=(1.0, 1.08, 1.12))
    sphere(g, (0, 0.44, -0.035), 0.155, lens_glass, scale=(1.06, 0.55, 1.08))
    torus(g, (0, 0.44, -0.04), 0.163, 0.008, mint, major_segments=40, minor_segments=6, arc=math.pi,
          turn=luna_turn(math.pi))
    block(g, (0, 0.59, 0.02), (0.05, 0.05, 0.26), shell_mid, bevel=0.02)
    tube(g, (0, 0.27, 0.0), 0.09, 0.1, shell_dark, sides=24)
    for side in (-1, 1):
        # Shoulders and arms reaching to a forward grip.
        sphere(g, (side * 0.37, 0.18, 0.02), 0.13, shell, scale=(1.0, 0.85, 1.0))
        sphere(g, (side * 0.37, 0.185, 0.02), 0.132, operator_paint, scale=(1.0, 0.85, 1.0), cut=0.55)
        smooth_hull(g, (side * 0.40, 0.25, 0.02), [(-0.10, -0.13), (0.10, -0.13), (0.12, 0.12),
                                                   (-0.12, 0.12)], 0.06, shell_mid, crease=0.2)
        tube(g, (side * 0.40, 0.02, 0.0), 0.065, 0.28, shell_dark, sides=20)
        beam(g, (side * 0.40, -0.10, 0.0), (side * 0.20, -0.06, -0.30), 0.10, shell, bevel=0.035)
        block(g, (side * 0.40, -0.06, -0.01), (0.03, 0.10, 0.06), mint, bevel=0.01)
        # Backpack thrusters.
        hover(g, (side * 0.16, -0.06, 0.30), 0.09, mint)
    chamfer_box(g, (0, 0.06, 0.25), (0.42, 0.40, 0.16), 0.05, shell_dark, bevel=0.02)
    block(g, (0, 0.14, 0.335), (0.22, 0.04, 0.02), mint, bevel=0.008)
    # A held emitter across the body, and the hover skirt.
    block(g, (0.08, -0.05, -0.34), (0.09, 0.10, 0.48), shell_dark, bevel=0.025)
    block(g, (0.08, 0.005, -0.32), (0.07, 0.03, 0.40), shell, bevel=0.012)
    tube(g, (0.08, -0.04, -0.62), 0.032, 0.14, steel, axis="z", sides=16)
    block(g, (0.125, -0.05, -0.38), (0.012, 0.03, 0.24), mint, bevel=0.004)
    lathe(g, (0, -0.40, 0.03), [(0.06, 0.20), (0.0, 0.24), (-0.10, 0.19), (-0.16, 0.12)], shell_dark, sides=32)
    torus(g, (0, -0.55, 0.03), 0.12, 0.012, mint, major_segments=32, minor_segments=6)


def sentinel():
    g = "Sentinel"
    sphere(g, (0, -0.02, 0), 0.375, shell_dark, scale=(1, 0.92, 1))
    sphere(g, (0, 0.0, 0), 0.40, shell, scale=(1, 0.9, 1), cut=-0.05)
    sphere(g, (0, 0.004, 0.0), 0.402, sentinel_paint, scale=(1, 0.9, 1), cut=0.80)
    torus(g, (0, -0.02, 0), 0.392, 0.011, amber, major_segments=64, minor_segments=6)
    # A recessed visor slot with the main lens.
    smooth_hull(g, (0, 0.03, -0.31), [(-0.25, -0.08), (0.25, -0.08), (0.28, 0.08), (-0.28, 0.08)],
                0.14, shell_dark, axis="z", crease=0.5)
    lens(g, (0, 0.03, -0.40), 0.10, amber)
    for side in (-1, 1):
        x = side * 0.07
        block(g, (side * 0.19, 0.03, -0.385), (0.06, 0.018, 0.012), amber, bevel=0.004)
        # Gun pods on short pylons.
        block(g, (side * 0.43, -0.03, 0.0), (0.16, 0.10, 0.18), shell_mid, bevel=0.03)
        tube(g, (side * 0.52, -0.03, -0.06), 0.085, 0.50, shell, axis="z", sides=28, tip=0.07)
        ring(g, (side * 0.52, -0.03, -0.30), 0.075, 0.05, 0.03, steel, axis="z", sides=24)
        tube(g, (side * 0.52, -0.03, -0.33), 0.036, 0.06, amber, axis="z", sides=16)
        for z in (0.06, 0.11):
            ring(g, (side * 0.52, -0.03, z), 0.088, 0.018, 0.02, shell_dark, axis="z", sides=24)
        # Dorsal fins and antennae.
        prism(g, (side * 0.14, 0.33, 0.12), [(-0.06, 0.0), (0.12, 0.10), (0.12, 0.18), (-0.06, 0.12)],
              0.025, shell_mid, bevel=0.006, axis="x")
        tube(g, (x * 3.2, 0.40, 0.18), 0.008, 0.18, steel, sides=8)
        sphere(g, (x * 3.2, 0.495, 0.18), 0.014, amber, segments=10, rings=6)
    hover(g, (0, -0.36, 0), 0.17, amber)


def skimmer():
    g = "Skimmer"
    body = [(0, -0.64), (0.20, -0.32), (0.32, 0.18), (0.20, 0.48), (-0.20, 0.48), (-0.32, 0.18), (-0.20, -0.32)]
    smooth_hull(g, (0, 0, 0), body, 0.15, shell, crease=0.7)
    smooth_hull(g, (0, -0.07, 0.02), [(x * 0.86, z * 0.9) for x, z in body], 0.06, shell_dark, crease=0.7)
    smooth_hull(g, (0, 0.085, -0.02), [(0, -0.34), (0.12, -0.12), (0.14, 0.20), (-0.14, 0.20), (-0.12, -0.12)],
                0.08, lens_glass, crease=0.5)
    lens(g, (0, -0.005, -0.60), 0.07, green)
    smooth_hull(g, (0, 0.045, -0.40), [(0, -0.22), (0.13, 0.0), (0.16, 0.16), (-0.16, 0.16), (-0.13, 0.0)],
                0.08, skimmer_paint, crease=0.6)
    for side in (-1, 1):
        beam(g, (side * 0.06, 0.035, -0.55), (side * 0.30, 0.035, 0.10), 0.016, green, bevel=0.004)
        for fx, fz in ((0.60, -0.20), (0.56, 0.40)):
            x = side * fx
            beam(g, (side * 0.18, 0, fz * 0.6), (x, 0, fz), 0.07, shell_mid, bevel=0.02)
            ring(g, (x, 0.0, fz), 0.23, 0.10, 0.035, shell, sides=48)
            ring(g, (x, 0.052, fz), 0.232, 0.012, 0.03, skimmer_paint, sides=48)
            ring(g, (x, -0.045, fz), 0.205, 0.012, 0.012, green, sides=48)
            tube(g, (x, 0.0, fz), 0.045, 0.08, shell_dark, sides=20)
            for blade in range(5):
                a = blade * math.tau / 5
                block(g, (x + 0.11 * math.cos(a), 0.0, fz + 0.11 * math.sin(a)), (0.17, 0.008, 0.045),
                      shell_mid, bevel=0.003, turn=luna_turn(-a, 0, 0.35))
            for s in (-1, 1):
                block(g, (x, 0.0, fz + s * 0.12), (0.012, 0.03, 0.16), shell_dark, bevel=0.003)
    prism(g, (0, 0.13, 0.36), [(-0.10, 0.0), (0.14, 0.0), (0.12, 0.16), (0.02, 0.16)], 0.025, shell_mid,
          bevel=0.006, axis="x")
    block(g, (0, 0.25, 0.43), (0.03, 0.02, 0.06), green, bevel=0.006)


def lancer():
    g = "Lancer"
    smooth_hull(g, (0, 0.05, 0.08), [(-0.17, -0.10), (0.17, -0.10), (0.20, 0.06), (0.10, 0.17),
                                     (-0.10, 0.17), (-0.20, 0.06)], 1.0, shell, axis="z", crease=0.4)
    smooth_hull(g, (0, -0.06, 0.12), [(-0.14, -0.08), (0.14, -0.08), (0.15, 0.05), (-0.15, 0.05)],
                0.80, shell_dark, axis="z", crease=0.4)
    smooth_hull(g, (0, 0.17, -0.12), [(-0.07, -0.04), (0.07, -0.04), (0.06, 0.05), (-0.06, 0.05)],
                0.40, lens_glass, axis="z", crease=0.6)
    lens(g, (0, 0.08, -0.42), 0.075, violet)
    # The rail cannon below: twin rails with coils and a muzzle brake.
    for side in (-1, 1):
        block(g, (side * 0.075, -0.16, -0.62), (0.045, 0.06, 1.10), shell_mid, bevel=0.012)
        block(g, (side * 0.052, -0.16, -0.68), (0.006, 0.03, 0.96), violet, bevel=0.002)
    for i in range(6):
        ring(g, (0, -0.16, -0.30 - i * 0.16), 0.13, 0.035, 0.035, shell if i % 2 else shell_dark, axis="z",
             sides=32)
        torus(g, (0, -0.16, -0.30 - i * 0.16), 0.112, 0.008, violet, axis="z", major_segments=32,
              minor_segments=6)
    chamfer_box(g, (0, -0.16, -1.20), (0.24, 0.10, 0.10), 0.03, shell_mid, bevel=0.01)
    block(g, (0, -0.16, -1.255), (0.10, 0.04, 0.01), violet, bevel=0.004)
    # Stabiliser ring and side thrusters.
    ring(g, (0, 0.05, 0.60), 0.15, 0.10, 0.06, shell_mid, axis="z", sides=40)
    lathe(g, (0, 0.05, 0.64), [(0.0, 0.10), (0.0, 0.0)], violet, axis="z", sides=32)
    smooth_hull(g, (0, 0.10, -0.05), [(-0.05, -0.30), (0.05, -0.30), (0.06, 0.30), (-0.06, 0.30)], 0.36,
                lancer_paint, axis="y", crease=0.6)
    for side in (-1, 1):
        prism(g, (side * 0.30, 0.03, 0.46), [(-0.18, -0.12), (0.06, -0.12), (0.22, 0.14), (0.12, 0.14)], 0.018,
              lancer_paint, bevel=0.005, axis="y", turn=luna_turn(0, 0, side * 0.12))
        tube(g, (side * 0.28, -0.02, 0.24), 0.07, 0.34, shell, axis="z", sides=24, tip=0.05)
        lathe(g, (side * 0.28, -0.02, 0.42), [(0.0, 0.05), (0.0, 0.0)], violet, axis="z", sides=20)
        prism(g, (side * 0.12, 0.24, 0.40), [(-0.08, 0.0), (0.12, 0.0), (0.14, 0.14), (0.04, 0.14)], 0.02,
              shell_mid, bevel=0.005, axis="x", turn=luna_turn(0, 0, side * 0.35))
    hover(g, (0, -0.30, 0.15), 0.12, violet)


def warden():
    g = "Warden"
    sphere(g, (0, 0, -0.05), 0.42, shell_mid)
    lens(g, (0, 0.02, -0.46), 0.25, red, depth=0.16)
    ring(g, (0, 0.02, -0.40), 0.33, 0.12, 0.09, shell_dark, axis="z", sides=56)
    # Carapace and keel.
    top = [(-0.36, -0.52), (0.36, -0.52), (0.70, -0.08), (0.62, 0.44), (0.26, 0.62), (-0.26, 0.62),
           (-0.62, 0.44), (-0.70, -0.08)]
    smooth_hull(g, (0, 0.30, 0.04), top, 0.30, shell, crease=0.35)
    smooth_hull(g, (0, 0.47, 0.10), [(x * 0.62, z * 0.62 + 0.04) for x, z in top], 0.10, shell_dark, crease=0.4)
    smooth_hull(g, (0, 0.36, -0.36), [(-0.30, -0.05), (0.30, -0.05), (0.40, 0.12), (-0.40, 0.12)], 0.20,
                warden_paint, crease=0.4)
    smooth_hull(g, (0, -0.28, 0.08), [(x * 0.82, z * 0.8) for x, z in top], 0.24, shell_dark, crease=0.35)
    for i in range(5):
        block(g, (-0.20 + i * 0.10, 0.50, 0.20), (0.035, 0.03, 0.30), red if i == 2 else shell_mid, bevel=0.01)
    for side in (-1, 1):
        # Shoulder cannons.
        smooth_hull(g, (side * 0.78, 0.06, -0.02), [(-0.15, -0.33), (0.15, -0.33), (0.17, 0.30), (-0.17, 0.30)],
                    0.30, shell, crease=0.5)
        block(g, (side * 0.78, 0.215, 0.05), (0.18, 0.02, 0.40), warden_paint, bevel=0.006)
        block(g, (side * 0.935, 0.06, -0.02), (0.02, 0.12, 0.40), red, bevel=0.006)
        for dy in (-0.06, 0.08):
            tube(g, (side * 0.78, 0.06 + dy, -0.46), 0.055, 0.32, shell_dark, axis="z", sides=24)
            ring(g, (side * 0.78, 0.06 + dy, -0.62), 0.06, 0.04, 0.02, steel, axis="z", sides=24)
            tube(g, (side * 0.78, 0.06 + dy, -0.635), 0.03, 0.02, red, axis="z", sides=16)
        beam(g, (side * 0.30, 0.10, 0.0), (side * 0.66, 0.08, -0.02), 0.14, shell_mid, bevel=0.03)
        # Crown spines.
        beam(g, (side * 0.22, 0.48, 0.30), (side * 0.30, 0.78, 0.42), 0.05, shell_mid, bevel=0.012)
        sphere(g, (side * 0.30, 0.80, 0.43), 0.03, red, segments=12, rings=6)
        # Thrusters at four corners.
        for z in (-0.30, 0.42):
            hover(g, (side * 0.48, -0.40, z), 0.16, red)
            beam(g, (side * 0.48, -0.36, z), (side * 0.30, -0.14, z * 0.6), 0.09, shell_mid, bevel=0.025)
        block(g, (side * 0.50, 0.30, -0.42), (0.20, 0.02, 0.02), red, bevel=0.006,
              yaw=side * 0.55)


def emitter(g, glow, accent_shell, width, length, barrels):
    """A first-person energy emitter: slim receiver, a shroud over cooled barrels, cell and sight.

    The grip is at the origin; the muzzle points down -z.
    """
    w, l = width, length
    back, front = l * 0.32, -l * 0.62
    # Receiver: a tall, narrow body with a sloped nose.
    smooth_hull(g, (0, -0.005, l * 0.07), [(-w * 0.5, -0.075), (w * 0.5, -0.075), (w * 0.5, 0.05),
                                         (w * 0.36, 0.085), (-w * 0.36, 0.085), (-w * 0.5, 0.05)],
                l * 0.50, shell_dark, axis="z", crease=0.55)
    # Upper shroud running forward over the barrels, in the class colour of the owner's shell.
    smooth_hull(g, (0, 0.075, -l * 0.10), [(-w * 0.54, -0.02), (w * 0.54, -0.02), (w * 0.46, 0.035),
                                          (-w * 0.46, 0.035)], l * 0.78, accent_shell, axis="z", crease=0.6)
    for side in (-1, 1):
        smooth_hull(g, (side * w * 0.47, 0.035, -l * 0.30), [(-0.012, -0.045), (0.012, -0.045), (0.012, 0.03),
                                                             (-0.012, 0.03)], l * 0.36, shell,
                    axis="z", crease=0.6)
        block(g, (side * w * 0.53, 0.06, -l * 0.10), (0.006, 0.012, l * 0.62), glow, bevel=0.002)
        for i in range(5):
            block(g, (side * w * 0.505, 0.012, -l * 0.42 + i * 0.05), (0.012, 0.03, 0.026), shell_dark,
                  bevel=0.004)
    span = w * 0.42 if barrels > 1 else 0.0
    for b in range(barrels):
        x = (b - (barrels - 1) / 2) * span
        z0, z1 = -l * 0.15, front
        half = (z0 - z1) / 2
        lathe(g, (x, 0.0, (z0 + z1) / 2), [(-half, 0.036), (half * 0.85, 0.034), (half, 0.028)], shell_mid,
              axis="z", sides=28)
        for i in range(5):
            z = z0 - 0.05 - i * (z0 - z1 - 0.10) / 4
            ring(g, (x, 0.0, z), 0.043, 0.016, 0.01, shell_dark, axis="z", sides=28)
            torus(g, (x, 0.0, z + 0.02), 0.037, 0.005, glow, axis="z", major_segments=24, minor_segments=6)
        ring(g, (x, 0.0, z1 - 0.012), 0.04, 0.05, 0.02, steel, axis="z", sides=28)
        lathe(g, (x, 0.0, z1 - 0.015), [(0.0, 0.022), (0.0, 0.0)], glow, axis="z", sides=20)
    # Glowing energy cell angled under the receiver.
    block(g, (0, -0.11, -l * 0.05), (w * 0.62, 0.11, 0.085), shell_mid, bevel=0.014, turn=luna_turn(0, 0.12))
    block(g, (w * 0.32, -0.11, -l * 0.05), (0.004, 0.07, 0.05), glow, bevel=0.0015, turn=luna_turn(0, 0.12))
    block(g, (-w * 0.32, -0.11, -l * 0.05), (0.004, 0.07, 0.05), glow, bevel=0.0015, turn=luna_turn(0, 0.12))
    # Sight on a rail, with a lit reticle on its glass.
    block(g, (0, 0.118, l * 0.03), (w * 0.34, 0.012, l * 0.34), shell_mid, bevel=0.003)
    for i in range(6):
        block(g, (0, 0.126, l * 0.03 - l * 0.15 + i * l * 0.06), (w * 0.36, 0.006, 0.012), shell_dark,
              bevel=0.002)
    chamfer_box(g, (0, 0.165, l * 0.0), (w * 0.62, 0.075, 0.10), 0.018, shell_dark, bevel=0.006)
    block(g, (0, 0.17, -l * 0.0 - 0.051), (w * 0.44, 0.045, 0.003), lens_glass, bevel=0.0)
    block(g, (0, 0.17, -l * 0.0 - 0.054), (0.004, 0.004, 0.002), glow, bevel=0.0)
    # Pistol grip, trigger guard and stock.
    block(g, (0, -0.13, l * 0.20), (w * 0.58, 0.18, 0.065), rubber, bevel=0.02, turn=luna_turn(0, -0.30))
    beam(g, (0, -0.07, l * 0.06), (0, -0.10, l * 0.15), 0.012, shell_mid, bevel=0.004)
    smooth_hull(g, (0, -0.01, back + 0.05), [(-w * 0.42, -0.07), (w * 0.42, -0.07), (w * 0.42, 0.06),
                                            (-w * 0.42, 0.06)], 0.10, shell_mid, axis="z", crease=0.5)
    block(g, (0, 0.02, back + 0.104), (w * 0.3, 0.05, 0.004), glow, bevel=0.0)


def emitters():
    # Held a hand's length from the eye, their lights burn softer than the drones'.
    for name, colour, armour, width, length, barrels in [
            ("Emitter", (0.12, 1.0, 0.80), shell_mid, 0.15, 0.86, 1),
            ("SentinelEmitter", (1.0, 0.45, 0.08), sentinel_paint, 0.19, 0.74, 2),
            ("SkimmerEmitter", (0.30, 1.0, 0.34), skimmer_paint, 0.14, 0.70, 1),
            ("LancerEmitter", (0.55, 0.25, 1.0), lancer_paint, 0.14, 1.02, 1),
            ("BossEmitter", (1.0, 0.07, 0.04), warden_paint, 0.24, 0.88, 3)]:
        emitter(name, paint(f"{name} light", colour, glow=2.2), armour, width, length, barrels)


def cargo():
    g = "Cargo"
    chamfer_box(g, (0, 0, 0), (0.90, 0.90, 0.90), 0.08, enamel_clean, bevel=0.02)
    for x in (-1, 1):
        for z in (-1, 1):
            block(g, (x * 0.44, 0, z * 0.44), (0.10, 0.97, 0.10), frame, bevel=0.02)
            block(g, (x * 0.44, z * 0.44, 0), (0.10, 0.10, 0.97), frame, bevel=0.02)
            block(g, (0, x * 0.44, z * 0.44), (0.97, 0.10, 0.10), frame, bevel=0.02)
    for side in (-1, 1):
        block(g, (side * 0.455, 0.05, 0), (0.02, 0.10, 0.60), teal, bevel=0.006)
        block(g, (0, 0.05, side * 0.455), (0.60, 0.10, 0.02), teal, bevel=0.006)
        block(g, (side * 0.47, -0.16, 0), (0.03, 0.05, 0.30), frame, bevel=0.01)
    block(g, (0.22, 0.30, -0.456), (0.10, 0.03, 0.01), amber, bevel=0.004)
    block(g, (-0.10, 0.30, -0.456), (0.34, 0.12, 0.008), orange, bevel=0.003)


def effects():
    tube("Beam", (0, 0, 0), 0.5, 1, white, sides=16)
    torus("Ring", (0, 0, 0), 0.47, 0.025, white, major_segments=64, minor_segments=8)
    sphere("Impact", (0, 0, 0), 1.0, white, segments=16, rings=10)


def build():
    for model in (operator, sentinel, skimmer, lancer, warden, emitters, cargo, effects):
        model()


__all__ = ["build", "glass", "register", "polygons"]
