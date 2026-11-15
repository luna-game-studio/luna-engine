+++
id = "luna-ui::UiTextureRect"
summary = "Draws texture entity `texture`: `expand_mode` sets the minimum size, `stretch_mode` the drawn rect; flips mirror it in place."
+++

Draws texture entity `texture`: `expand_mode` sets the minimum size, `stretch_mode` the drawn rect; flips mirror it in place. `expand_mode` is 0 the texture's size, 1 no minimum, 2 a minimum width of the node's height, 3 a minimum width of the node's height times the texture's aspect, 4 a minimum height of the node's width, 5 a minimum height of the node's width divided by the texture's aspect. `stretch_mode` is 0 scale to the rect, 1 tile, 2 keep the size at the top left, 3 keep the size centred, 4 keep the aspect, 5 keep the aspect centred, 6 keep the aspect and cover the rect.
