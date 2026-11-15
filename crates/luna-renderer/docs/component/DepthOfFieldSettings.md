+++
id = "luna-renderer::DepthOfFieldSettings"
summary = "Depth of field, a post-process setting group."
+++

Depth of field is off at `dof_blur` 0 and otherwise, before bloom, keeps sharp what lies within the `dof_region` meters centred on `dof_focus` and blurs the rest, growing over `dof_near` meters on the near side and `dof_far` meters on the far side to a radius of `dof_blur` of the frame's height. Lengths on the screen are shares of the frame's height, so the look is the same at any resolution and `render_scale`. Read and blended as `luna-renderer::BloomSettings` is.
