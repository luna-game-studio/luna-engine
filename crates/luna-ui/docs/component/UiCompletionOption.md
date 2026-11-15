+++
id = "luna-ui::UiCompletionOption"
summary = "An option of a code edit's open completion popup, as a screen reader reads it; written by `luna.ui`."
+++

An option of a code edit's open completion popup, as a screen reader reads it; written by `luna.ui`. A plain entity (no UI node) under the code edit's `completion` part, one per option shown, best first, its text (the option's display text) the `luna-ui::text` blob. `index` is its place among the options shown, `selected` whether it is the selected one (`UiCodeEdit::completion_selected`). While options exist the part reads as a list box inside the code edit, which controls it and has the selected option as its active descendant; a reader's focus on an option selects it and a click accepts it. The options go when the popup closes.
