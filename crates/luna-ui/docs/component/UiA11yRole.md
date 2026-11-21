+++
id = "luna-ui::UiA11yRole"
summary = "Maps a custom accessibility role name to a standard reader role."
+++

Set `name` to a custom symbol and `role` to a standard role symbol from
`UiA11y`. Nodes that name the custom symbol in `UiA11y.role` present the standard
role to the reader. The standard names are reserved. When multiple valid definitions
have the same name, the lowest entity ID supplies the role.
