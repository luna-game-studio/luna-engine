+++
id = "op.script.untyped_time"
summary = "Find how much of each frame a game's trusted script modules spend in interpreted code, and which functions it is."
keywords = ["untyped", "interpreted", "script time", "frame time", "profile", "performance"]
refs = ["script.list", "script.describe", "op.script.compile"]
+++

Compiled functions can call back into source functions. `interpreted_ms` counts the time those calls add.

1. Run the game for a few seconds, at least 120 frames, with the scene and load you care about.
2. Call `script.list`. Each trusted module's `interpreted_ms` is the median, over its last 120
   frames, of the milliseconds a frame spends in its interpreted code; time in compiled
   functions it calls is left out, and time compiled code spends calling back into
   interpreted functions is counted. It is 0 before a frame ends and starts again when the
   module reloads; a sandboxed module gives null, since sandboxed code always runs interpreted.
3. Compare the modules' `interpreted_ms` to find where most script time goes.
4. Find the functions behind it: `script.describe` with `module` lists every function with its
   form and the reason it stays interpreted. Functions whose reason a small change removes (a
   missing type, an `any`, a dynamic property) are where to start; make the change, rebuild, and
   check `interpreted_ms` again.
