# Local lights cast into tiles of one shadow atlas

One spot cast a shadow, into a 1024² map that was a transient of the camera's view: drawn again
every frame for every view, from the camera's visible triangle list, though a local light's map
depends only on the light and the geometry. The spot that cast was the brightest that cast, so a
second spot never did, no point light could, and nothing counted the lights left without a shadow.
Flax keeps every shadowed light's maps as tiles of one atlas -- a cascade or a spot one tile, a
point light six -- with a second atlas caching static geometry, a tile's resolution taken from how
large the light is on screen, and far lights updated less often (`ShadowsPass.cpp`).

**The renderer owns one atlas, and every view of a frame reads it.** A `Depth32Float` texture of
4096 x 2048 texels cut into eight tiles of 1024², four across and two down, held while a light holds
a tile and given back with the last one: 32 MiB. The cascades stay each view's own -- they are fitted
to a camera, and this renderer draws several views a frame where Flax's one atlas serves one. A
point light's six faces are a block of three tiles by two, which the four-by-two layout has room for.

**A spot that casts holds a tile while it ranks inside the budget, and keeps the same tile.**

- **Who competes.** A spot whose `cast_shadows` is on and whose strength is above 0, and whose
  range, as a sphere around it, some view's frustum touches. A light no view sees spends no tile.
- **The rank.** How large its reach looks from the nearest view that sees it: the range over the
  distance from that view's eye. Of two as large, the lower entity id. Nothing in the rank is the
  light list's order, which a removed light's swap changes.
- **The tiles.** The first eight hold tiles. One that held a tile last frame keeps that tile, so the
  depth cached in it survives other lights coming and going; one that comes in takes the lowest
  free tile. `render.stats` reports the tiles held (`shadow_tiles`), drawn (`shadow_tile_passes`)
  and the casters left out (`shadow_casters_left_out`).
- **The record carries the tile.** The fourth lane of the light's shadow vector, which ADR 0036
  left free, is one more than the tile, 0 for none. The tile's projection is a function of the
  record -- down the cone's axis, the outer angle as half the field of view up to eighty degrees,
  the range as the far plane -- so the lookup builds it from the record and nothing more is stored.

**Each tile is drawn through its own view block, with a cull chain of its own.** The block is the
light's: its projection, the planes of its frustum out to its range, its position as the eye, and
the level of detail a tile's 1024 texels across its field of view give, with the sun's chain's
budgets and switches. The tile's chain is the sun's -- first pass only, no occlusion, no cone test,
routed by material -- so a caster the camera cannot see casts. The frame's first view runs every
tile's chain with its own cull work buffers, one tile after another through the same counters,
arguments and lists (a quarter of the camera's budgets, as the sun's), and draws each tile into its
place in the atlas: the pass loads the atlas, sets the viewport and scissor to the tile, empties it
with a triangle written at the far end whatever the texels held, and draws the opaque and cutout
ranges. One entry point (`shadow_tile_vs`) serves every tile, because it projects with the bound
view block's own transform.

**A tile is kept while nothing it was drawn from changed.** Its view block is compared with the one
it was drawn with, and a frame that wrote geometry or a material row redraws every held tile, the
rule the cascades keep their maps by. A tile nobody holds forgets what it held, and a new atlas
holds nothing. The block holds nothing of a camera, so two views share every tile and a camera
that moves redraws none.

**The level of detail is the light's, and the lookup gives the receiver its slack.** A tile cut at
the camera's level of detail would belong to a camera; cut at the light's, a caster near the light
is finer than the same surface as the camera's cut receives it, and a coarser cut of a rounded
surface lies inside the finer one. The lookup moves the receiver out along its normal by the error
the camera's cut allows at that distance (the threshold times the distance over the projection
scale) on top of the cascades' automatic bias. Measured: a spot aimed at a ball, which it cut finer
than the camera did, darkened 231 pixels of the ball with nothing in its way before the slack, and
none after.

**See-through surfaces read the atlas.** The forward pass binds it as its last binding -- after the
material images on the portable variant, after the light grid's buffers on the bindless one -- and
shades each local light by the same lookup the lighting pass uses, the far side's shadow for what a
transmitting surface lets through. The portable fragment stage then has eight sampled textures of
sixteen.

## Considered options

- **A tile per light whatever the budget, in an atlas that grows.** Rejected: memory would follow
  the scene's light count with no ceiling, and a stated budget is what lets a frame's cost be known.
- **Tile resolution from screen size, and far lights drawn less often, as Flax does.** Not now: one
  size keeps the layout a fixed grid with room for a point light's block. A smaller tile for a light
  that looks small is the next step if eight lights prove too few.
- **The camera's level of detail for casters, as the sun's chain takes it.** Rejected: a tile would
  then belong to one camera, two views could not share it, and a camera that moved would redraw
  every tile.
- **A fixed coarse level of detail for casters.** Rejected for the sun in ADR 0037 for the error it
  leaves between caster and receiver; the receiver's slack answers that error where it is.
- **The tile's transform in the view block of every view.** Rejected: every view's block would
  change whenever any tile changed hands, and the record already says everything the transform is
  made from.
- **Tiles in the camera's view block, drawn through one entry point per tile.** Rejected: ADR 0033
  argued that a pass cannot change its uniform between draws, which holds, but a pass can bind
  another buffer; a block per tile needs one entry point however many tiles there are.

## Consequences

- Eight spots cast in a frame, each into its own tile; a ninth that ranks lower casts none and is
  counted. A light the views stop seeing gives its tile up.
- A frame that moved nothing draws no tile, and removing a light that holds no tile draws none; a
  frame that wrote any geometry redraws every held tile, wherever it moved: testing what was
  written against each tile's frustum is the step after, when scenes with many tiles and moving
  objects show the cost.
- The lookup moves the receiver out by the camera's level-of-detail slack: a shadow edge moves by
  up to that much: 4 mm at four metres in a view 1080 pixels tall with a 60° field of view, at the
  default threshold of one pixel.
- The atlas costs 32 MiB while a light holds a tile and nothing while none does.
- Point lights still cast nothing; the layout has room for their six-tile blocks.

## Status

Supersedes, in ADR 0033, the reasoning that each shadow map needs an entry point of its own: a tile
of the atlas binds a view block of its own and draws through one entry point. The cascades keep
theirs, since their transforms ride in the camera's view block.

Supersedes, in ADR 0036, "the one spot whose shadow a frame draws is the brightest of the spots that
cast", and its claim that the light record reserves nothing for the atlas: the fourth lane of the
shadow vector carries the tile.

Supersedes ADR 0037's consequence that the spot's map draws the camera's list.

Superseded in part by ADR 0039: point lights cast into blocks of six tiles, ranked with the spots,
and a newcomer spot takes a free tile from the outer columns first.
