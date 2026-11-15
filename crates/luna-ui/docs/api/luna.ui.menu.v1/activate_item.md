+++
id = "luna.ui.menu.v1.activate_item"
summary = "Activates item `index` of popup menu `menu` as a click or `ui_accept` does: menus hide, then the menu emits `id_pressed`."
+++

Activates item `index` of popup menu `menu` as a click or `ui_accept` does: hides the parent menus up to the first that stays open for such items, then the menu unless it stays open, then the menu emits `id_pressed` (`item` the item, `i0` its id, `i1` its index; cause api). An option button owning the menu selects the item and emits `item_selected`. Check state is left alone. `NOT_FOUND` if `menu` is no popup menu, `INVALID` if `index` is no item or a separator.
