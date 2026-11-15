+++
id = "fail"
summary = "Says why the compiled script code of this call is about to return a negative status."
+++

Says why the compiled script code of this call is about to return the negative `status`: the fallible site `site` of the library's description and the UTF-8 message. The host turns them into the fault or the caller's status the interpreted code makes, with the same message and the site's `file:line:column`; an empty message keeps the reason of the last host call that failed. `NOT_FOUND` for a call that runs no compiled script code, such as a native hot module's.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `status`: The negative status the call returns.
- `site`: The fallible site's index in the library's description.
- `msg`: UTF-8 message.
- `len`: Length in bytes of the preceding pointer's data.
