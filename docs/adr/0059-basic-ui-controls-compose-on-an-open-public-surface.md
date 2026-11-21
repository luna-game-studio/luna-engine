# Basic UI controls compose on an open public surface

`luna-ui` ships controls that supply a primitive unavailable through composition or that nearly
every game needs. Godot 4.7 supplies the behaviour reference for the basic set in R10.1.
Complex controls live in modules that compose the basic set on the same public surface as games.
The basic set keeps rich text and multi-line text input, with the text inputs' context menus
built on `popup_menu`.

A composed control holds its properties and state in a component on its root, names its
children with `UiPart`, and emits events under its own kind symbols. A module system or script
implements behaviour. A spawn helper or entity file describes the structure. Rust modules, scripts
and C can define kinds, draw, measure and arrange nodes, handle input and focus, emit events,
describe accessibility and resolve theme items. Any control is readable and writable through
MCP's generic node capabilities. Family verbs cover the basic set and `luna.ui_kit`.

Arrangers register by symbol, and modules can register measure functions at run time.
This supersedes the closed arranger set in [ADR 0009](0009-ui-layout-is-luna-arrangers-not-taffy.md).
The built-in arrangers port Godot's algorithms and pixel rounding using the per-node placement
and two-pass layout from that decision.

The optional `luna.ui_kit` demonstrates the surface with spin boxes, option and menu buttons, tabs,
accept and confirmation dialogs, foldables and splits. `luna-video` defines its own video player
kind. Both modules use `luna-ui`'s public API.

Accepted 2026-11-21. [Decision #532](https://github.com/luna-game-studio/luna-engine/issues/532#issuecomment-7065510018).
