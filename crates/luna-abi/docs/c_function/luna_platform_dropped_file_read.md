+++
id = "luna_platform_dropped_file_read"
summary = "Writes the bytes of a file dropped onto the window (a name from a `files_dropped` event) to `out`."
+++

Writes the bytes of a file dropped onto the window (a name from a `files_dropped` event) to `out`; `LUNA_ERR_NOT_FOUND` for files that were not dropped or cannot be read.

## Params

- `app`: The App.
- `path`: UTF-8 path.
- `len`: Length in bytes of the preceding pointer's data.
- `out`: Receives the result.
