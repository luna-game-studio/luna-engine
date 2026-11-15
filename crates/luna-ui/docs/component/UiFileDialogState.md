+++
id = "luna-ui::UiFileDialogState"
summary = "What a file dialog remembers, written by `luna.ui`: keys of what its lists show, its place in the history and whether a native dialog is open for it."
+++

What a file dialog remembers, written by `luna.ui`: keys of what its file list (`listed`), favourite and recent lists (`places`), filter button (`filters`) and path field (`dir`) show (a changed key lists again; 0 asks for it), its place in the history held by the blob `luna-ui::history` (`history_pos`, -1 empty), whether a native dialog is open for it (`native`) and whether the file name filter asked to select the first item (`select_first`).
