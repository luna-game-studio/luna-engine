+++
id = "luna-renderer::ExposureSettings"
summary = "Exposure and eye adaptation, a post-process setting group."
+++

`exposure` shifts exposure in EV (`2^exposure`; the project starts at -0.6). `auto_exposure` (0 off, 1 fully on) is how much of the eye's adaptation the view takes, an amount a volume blends like any other number: above 0 each view (the main one, and every camera with a target) measures the mean log luminance of its own frame on the GPU and adapts its exposure toward putting middle grey on it, starting from its first measured frame, at `adapt_to_bright` per second while the scene got brighter (the exposure falls) and at `adapt_to_dark` while it got darker (the exposure rises), between `exposure_min` and `exposure_max` EV; the adapted exposure multiplies the scene before the bloom threshold, and `exposure` stays the artist's own shift, applied after the bloom. Eye adaptation's exposure is kept on the GPU and is not reported. Read and blended as `luna-renderer::BloomSettings` is.
