+++
id = "op.script.untyped_time"
summary = "Find how much of each frame a game's trusted script modules spend in interpreted code, and which functions it is."
keywords = ["untyped", "interpreted", "script time", "frame time", "profile", "jit", "performance"]
refs = ["script.list", "script.describe", "op.script.compile"]
+++

A trusted script module's functions run compiled where luna types them, and interpreted where it
does not. The interpreted part is what a faster interpreter, or a baseline JIT, would speed up:
this tells you how large it is and where it is.

1. Run the game for a few seconds, at least 120 frames, with the scene and load you care about.
2. Call `script.list`. Each trusted module's `interpreted_ms` is the median, over its last 120
   frames, of the milliseconds a frame spends in its interpreted code; time in compiled or
   typed-tier functions it calls is left out, and time compiled code spends calling back into
   interpreted functions is counted. It is 0 before a frame ends and starts again when the
   module reloads; a sandboxed module gives null, since sandboxed code always runs interpreted.
3. Add the modules' `interpreted_ms` up. About 2 ms a frame, measured on an Intel Core i5-14490F,
   is the point at which a baseline JIT is worth designing for luna; below it, typing more of the
   code (so that it compiles) is the cheaper way to win the time back.
4. Find the functions behind it: `script.describe` with `module` lists every function with its
   form and the reason it stays interpreted. Functions whose reason a small change removes (a
   missing type, an `any`, a dynamic property) are where to start; make the change, rebuild, and
   check `interpreted_ms` again.
