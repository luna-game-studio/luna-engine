// The counter module's cache of the gains set since it loaded.

export const gains: number[] = [];

/** Keeps a gain in the module's cache. It writes module state, so it runs interpreted. */
export function remember(gain: number): void {
  gains.push(gain);
}
