const count = 2;

export const LIMIT = 100;

export enum Mode { Idle, Run = 4 }

export function scale(x: number): number {
  return x * count;
}
