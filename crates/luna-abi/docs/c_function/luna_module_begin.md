+++
id = "luna_module_begin"
summary = "Opens the C module `name`, creating and enabling it if it does not exist."
+++

Opens the C module `name`, creating and enabling it if it does not exist. Systems and capabilities added until `luna_module_end` belong to it and are removed when it is disabled. Fails if a module is already open or `name` belongs to a module not created here.

## Params

- `app`: The App.
- `name`: UTF-8 name.
- `name_len`: Length of `name` in bytes.
