// Stand-ins for the generated contract modules the examples import, with the fields they use.

declare module "luna.scene" {
  import type { ArrayType, Component, Type } from "luna";
  export const Transform: Component<{
    translation: ArrayType<number>;
    rotation: ArrayType<number>;
    scale: ArrayType<number>;
  }>;
}

declare module "luna.logic" {
  import type { ArrayType, Channel, Component, Entity, Type } from "luna";
  export const Tags: Component<{ count: Type<number>; ids: ArrayType<number> }>;
  export const TimerFired: Channel<{ entity: Type<Entity>; count: Type<number> }>;
}

declare module "luna.physics" {
  import type { ApiTable, Channel, Entity, Type } from "luna";
  export const TriggerEvent: Channel<{ sensor: Type<Entity>; other: Type<Entity>; kind: Type<number> }>;
  export const query: ApiTable<{
    raycast(input: { origin: number[]; direction: number[]; max_distance: number }): {
      entity: Entity;
      distance: number;
    };
  }>;
}
