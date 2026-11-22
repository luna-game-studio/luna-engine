+++
id = "luna-ecs::Hierarchy"
summary = "An entity's links in the hierarchy."
+++

An entity's links in the hierarchy. Only `Registry::attach`, `Registry::detach`, `Registry::move_before` and despawning change them; queries cannot write them.

## Example: Make one entity the last child of another, then take it out again

```eval
const parent = luna.registry.spawn([]);
const child = luna.registry.spawn([]);
luna.registry.attach(child, parent);
const attached = luna.registry.parent(child) === parent;
luna.registry.detach(child);
return { attached, parent: luna.registry.parent(child) };
```

## Example: List an entity's children in sibling order

```eval
const parent = luna.registry.spawn([]);
for (let i = 0; i < 3; i++) luna.registry.attach(luna.registry.spawn([]), parent);
return luna.registry.children(parent);
```
