+++
id = "luna-video::UiVideoStream"
summary = "A video stream `length` seconds long; with the blob `luna-ui::frames` an image sequence of `fps` frames a second."
+++

A video stream `length` seconds long. With the blob `luna-ui::frames` (texture entities as little-endian `u64` entity bits) it is an image sequence of `fps` frames a second: `luna.video` writes its `length` and the frame each player shows. A decoder module writes `length` and the player's `texture` itself.
