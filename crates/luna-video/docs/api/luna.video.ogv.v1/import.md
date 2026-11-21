+++
id = "luna.video.ogv.v1.import"
summary = "Imports the Ogg file in blob `luna-scene::source` of `source` as the video stream `asset`."
+++

The `.ogv` importer of `luna.assets`, registered when `luna.assets` is loaded before `luna.video`. Gives `asset` the file as blob `luna-video::ogg`, its `luna-video::VideoStream` and its `luna-video::UiVideoStream`, as `luna.video` writes them for any stream, so a `video_player` whose `UiVideo.stream` is the asset plays it. It has no settings. `INVALID` for bytes that are not an Ogg file with a Theora or Vorbis track.
