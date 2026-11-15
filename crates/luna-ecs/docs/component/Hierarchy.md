+++
id = "luna-ecs::Hierarchy"
summary = "An entity's links in the hierarchy."
+++

An entity's links in the hierarchy. Only `Registry::attach`, `Registry::detach`, `Registry::move_before` and despawning change them; queries cannot write them.

## Example: Make one entity the last child of another, then take it out again

```eval
import { Hierarchy } from "luna.core";
const parent = luna.registry.spawn([]);
const child = luna.registry.spawn([]);
luna.registry.attach(child, parent);
const attached = luna.registry.get(child, Hierarchy).parent === parent;
luna.registry.detach(child);
return { attached, parent: luna.registry.get(child, Hierarchy).parent };
```

## Example: List an entity's children in order by walking its Hierarchy

```eval
import { Hierarchy } from "luna.core";
const parent = luna.registry.spawn([]);
for (let i = 0; i < 3; i++) luna.registry.attach(luna.registry.spawn([]), parent);
const children = [];
for (let c = luna.registry.get(parent, Hierarchy).first_child; c; c = luna.registry.get(c, Hierarchy).next_sibling) {
  children.push(c);
}
return children;
```
