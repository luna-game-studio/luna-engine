+++
id = "luna-demo::DemoUi"
summary = "The widgets of the demo's UI panel, on the `demo.ui` singleton; agents find what to click and type into here."
+++

The `demo.ui` module puts a panel on the right of the screen. A click on `language_button`
opens `language`, a popup menu listing each language by its own name. The rest of the
panel scrolls through titled sections of basic controls, text, images and a sub-viewport.
The `video` widget plays a looping Ogg Theora clip.

Read the component in `script.eval` with `luna.registry.get(luna.registry.singleton("demo.ui"), DemoUi)`.
Use `ui.input.click` to click a widget, `platform.input.simulate` to type and
`luna.registry.events(UiEvent, since)` to read its `luna-ui::UiEvent` records.
The project string tables provide the panel's labels. The window title uses `demo.title`.
Reloading the module keeps the panel.
