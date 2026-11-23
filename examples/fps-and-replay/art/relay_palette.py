"""Relay 09's materials: painted industrial surfaces lit by a low evening sun, with mint coolant on
the west side and amber cargo lamps on the east."""

from relay_kit import paint, screen

# Station surfaces. `uv` is texture repeats per metre.
enamel = paint("Enamel panels", (0.56, 0.56, 0.53), 0.0, 0.42, pattern="panels", uv=0.5, size=512)
enamel_clean = paint("Enamel", (0.60, 0.60, 0.57), 0.0, 0.36, pattern="paint", uv=1.0)
frame = paint("Gunmetal", (0.040, 0.044, 0.050), 0.65, 0.40, pattern="brushed", uv=1.0)
graphite = paint("Graphite", (0.025, 0.028, 0.032), 0.25, 0.55, pattern="paint", uv=1.0)
concrete = paint("Concrete", (0.20, 0.20, 0.19), 0.0, 0.82, pattern="concrete", uv=0.25, size=512)
plinth = paint("Plinth concrete", (0.15, 0.15, 0.145), 0.0, 0.86, pattern="concrete", uv=0.5)
plate = paint("Tread plate", (0.11, 0.115, 0.12), 0.85, 0.38, pattern="plate", uv=1.0, size=512)
orange = paint("Safety orange", (0.78, 0.20, 0.025), 0.0, 0.42, pattern="paint", uv=1.0)
hazard = paint("Hazard stripes", (0.8, 0.5, 0.02), 0.0, 0.5, pattern="hazard", uv=1.0)
teal = paint("Coolant teal", (0.018, 0.17, 0.18), 0.35, 0.34, pattern="paint", uv=1.0)
copper = paint("Copper", (0.62, 0.30, 0.16), 1.0, 0.30, pattern="brushed", uv=2.0)
steel = paint("Machined steel", (0.55, 0.57, 0.60), 1.0, 0.26, pattern="brushed", uv=2.0)
rubber = paint("Rubber", (0.015, 0.016, 0.018), 0.0, 0.85)
glass = paint("Smoked glass", (0.008, 0.012, 0.016), 0.0, 0.06)
grille = paint("Vent grille", (0.05, 0.055, 0.06), 0.6, 0.5, pattern="grille", uv=2.0)
stencil = paint("Floor paint", (0.42, 0.42, 0.38), 0.0, 0.7)
line_yellow = paint("Lane yellow", (0.42, 0.29, 0.03), 0.0, 0.7, pattern="paint", uv=1.0)

# Light sources.
mint = paint("Coolant glow", (0.12, 1.0, 0.80), glow=9.0)
mint_soft = paint("Coolant core", (0.10, 0.85, 0.70), glow=4.0)
amber = paint("Amber lamp", (1.0, 0.45, 0.08), glow=9.0)
white = paint("Work light", (1.0, 0.93, 0.82), glow=7.0)
red = paint("Warning red", (1.0, 0.07, 0.04), glow=10.0)
violet = paint("Lancer violet", (0.55, 0.25, 1.0), glow=8.0)
mint_screen = screen("Coolant display", (0.25, 1.0, 0.85), 3.0, 1)
amber_screen = screen("Cargo display", (1.0, 0.6, 0.2), 3.0, 2)

# Drone finishes: lacquered shells over dark composite.
shell = paint("Drone shell", (0.70, 0.71, 0.70), 0.0, 0.24)
shell_dark = paint("Drone composite", (0.022, 0.024, 0.028), 0.2, 0.32)
shell_mid = paint("Drone titanium", (0.20, 0.21, 0.23), 0.9, 0.30)
lens_glass = paint("Lens glass", (0.004, 0.006, 0.008), 0.0, 0.03)
