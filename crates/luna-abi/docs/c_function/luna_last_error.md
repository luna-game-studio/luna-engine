+++
id = "luna_last_error"
summary = "Writes the message of the calling thread's previous call into `out`: empty if it succeeded."
+++

Writes the message of the calling thread's previous call into `out`: empty if it succeeded. Every call clears the message when it starts, this one after reading it.

## Params

- `out`: Receives the result.
