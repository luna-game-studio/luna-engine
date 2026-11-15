+++
id = "luna-ui::UiRange"
summary = "A value between `min` and `max` with step, page and rounding, shared by sliders, scroll bars and progress bars."
+++

A value between `min` and `max` (Godot's Range). Setting the value snaps it to whole `step`s from `min` (when `step` > 0, in decimal), rounds it when `rounded`, then clamps it to `max - page` and to `min` unless `allow_greater` / `allow_lesser`. A range whose `share` names another range joins that range's group: one model (every field but `share` and `rounded`) that `luna.ui` mirrors into each member.
