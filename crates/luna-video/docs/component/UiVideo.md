+++
id = "luna-video::UiVideo"
summary = "A video player (Godot's `VideoStreamPlayer`): plays `stream` and shows its frame `texture` at playback `position` (seconds)."
+++

A video player (Godot's `VideoStreamPlayer`): plays `stream` and shows its frame `texture` at `position` (seconds), at its texture's size or, with `expand`, over the whole node; without `expand` the texture's size is the node's minimum. `speed_scale` scales the advance. `volume_db`, `audio_track`, `buffering_msec` and `bus` (a symbol) are stored for an audio module. `luna.video` writes `texture` for image sequences and `in_tree`, `ran` and `at` (its playback state). Playback is data: `playing` true plays from `position` (the first frame does not advance), false stops there; writing `position` seeks. At the end the player stops at the length and emits `finished`, or with `looping` starts over at 0. Leaving its tree stops and rewinds it; entering one with `autoplay` and a stream plays it.
