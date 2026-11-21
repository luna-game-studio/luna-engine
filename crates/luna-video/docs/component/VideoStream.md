+++
id = "luna-video::VideoStream"
summary = "What `luna.video` found in a stream's Ogg file (blob `luna-video::ogg`): picture size, frames, audio format, or `failed`."
+++

What `luna.video` found in a stream entity's Ogg file, the blob `luna-video::ogg`, which it reads again whenever the blob changes: `width` and `height` of the Theora picture region and its `frames`, `sample_rate` and `channels` of the Vorbis track (0 without one), and `failed` when the file holds neither or its headers do not decode. It also writes the stream's `luna-video::UiVideoStream`: `fps` from the Theora header and `length` (frames / fps, or the audio's length without video).
