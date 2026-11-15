+++
id = "luna-video::VideoAudio"
summary = "The audio a video player covered this frame: blob `luna-video::pcm` holds interleaved 16-bit samples from sample `start`."
+++

On a video player whose stream has a Vorbis track: the player's blob `luna-video::pcm` holds the interleaved 16-bit little-endian samples it covered this frame, from per-channel sample `start` at `sample_rate` and `channels`, for an audio module to play. While the player plays the chunks follow one another; a seek or a loop starts the next chunk at the new position (`start` jumps), the frame the player stops at the end holds the rest up to the last sample, and the blob is empty while the player is stopped, paused or outside a tree.
