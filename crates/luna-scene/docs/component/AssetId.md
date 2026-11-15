+++
id = "luna-scene::AssetId"
summary = "The id of an asset entity, the same across files and sessions."
+++

The id of an asset entity, the same across files and sessions: 50 bits, so JavaScript reads it exactly. Files and `asset.import` write it as 10 characters of lower-case Crockford base 32 (`7n6g68cgg2`). A scene's entity fields that point at an asset, or at a part below one, keep pointing at it by id when the scene is saved and loaded.
