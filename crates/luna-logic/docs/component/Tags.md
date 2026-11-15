+++
id = "luna-logic::Tags"
summary = "An entity's tags: symbols with dotted names (`status.burning`), the first `count` of `ids`, sorted."
+++

An entity's tags: symbols with dotted names (`status.burning`), the first `count` of `ids`, sorted. Adding or removing a tag writes this component and never moves the entity between tables. With all 15 places taken, more tags spill into the blob `luna-logic::tags` on the entity (their symbols as sorted little-endian u32s); removing an inline tag moves a spilled one into its place. In Rust, `add_tag`, `remove_tag`, `has_tag`, `tags_of` and `TagQuery::matches_entity` see both; `Tags::insert`, `remove`, `has` and `TagQuery::matches` the inline ones only.
