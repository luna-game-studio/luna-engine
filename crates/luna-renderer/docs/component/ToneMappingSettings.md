+++
id = "luna-renderer::ToneMappingSettings"
summary = "The tone curve and the white balance, a post-process setting group."
+++

`tonemap` is 0 ACES, 1 Neutral, 2 None; it is a mode, so a volume switches it to its own from a blend weight of one half instead of blending it. `white_temp` is the white the image is balanced for in kelvin, the temperature of the light that should come out white, as the setting of this name is in Flax and Unreal: 6500 is neutral, higher warms the image and lower cools it, from 2000 up; `white_tint` leans that white green (positive) or magenta (negative), from -1 to 1, so a positive tint leans the image magenta. Both blend. Read and blended as `luna-renderer::BloomSettings` is.
