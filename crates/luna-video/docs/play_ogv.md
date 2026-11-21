+++
id = "op.video.play_ogv"
summary = "Play an Ogg Theora (.ogv) file in a `video_player`: put the file on a stream entity and point the player at it."
keywords = ["video", "ogv", "theora", "vorbis", "movie", "cutscene", "VideoStreamPlayer"]
refs = [
    "luna-video::VideoStream",
    "luna-video::VideoAudio",
    "luna-video::UiVideo",
    "luna-video::UiVideoStream",
]
+++

A video player shows the file's frame at its position, frame-exact, natively and in the browser.

1. Import the file with `asset.import` (`luna.video.ogv`, when `luna.assets` loads before
   `luna.video`) and use the asset entity as the stream; or spawn a stream entity with
   `luna-video::UiVideoStream` and give it the file's bytes as blob `luna-video::ogg`.
2. `luna.video` reads it: it writes `UiVideoStream.length` and `fps` and `luna-video::VideoStream`
   (picture size, frames, audio format, or `failed`).
3. Set the player's `luna-video::UiVideo.stream` to the stream entity; `luna.video` gives the player a
   texture of the picture's size and keeps the frame at `position` (`floor(position * fps)`) in it.
4. Play, pause, seek, loop and change `speed_scale` through `UiVideo` as for any stream.
5. An audio module reads the player's `luna-video::VideoAudio` and blob `luna-video::pcm` every
   frame.
