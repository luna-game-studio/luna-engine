+++
id = "luna-platform-module::GameplayInputBlocked"
summary = "While any active entity holds this tag, blocks action sets other than `ui`."
keywords = ["input capture", "gameplay actions"]
+++

Add the tag to an entity to suppress the game action sets during input processing, including
sets added or enabled while the tag is present. The raw input channel, the `ui` action set
and each `ActionSet.enabled` value remain available. Enabled game action sets resume when
no active entity holds the tag.

## Example: Hold gameplay input during a tool gesture

```eval
import { GameplayInputBlocked } from "luna.platform";
return luna.registry.spawn([[GameplayInputBlocked]]);
```
