export const north = 1;
export const east = 2;
export const south = 4;
export const west = 8;

export const directions = [
  { port: north, opposite: south, dx: 0, dy: -1, name: "north" },
  { port: east, opposite: west, dx: 1, dy: 0, name: "east" },
  { port: south, opposite: north, dx: 0, dy: 1, name: "south" },
  { port: west, opposite: east, dx: -1, dy: 0, name: "west" },
];

export const startMasks = [
  north | south, north | south, north | east,
  east | south, north | south, north | east,
  west | north, west | east, north | south,
];

export function rotateClockwise(mask) {
  return ((mask << 1) & 15) | (mask >> 3);
}

export function trace(masks) {
  const wet = new Set();
  let tile = 0;
  let entry = west;
  if (!(masks[tile] & entry)) {
    return { wet, leak: { tile, port: entry }, message: "The first pipe misses the inlet." };
  }
  while (!wet.has(tile)) {
    wet.add(tile);
    const exit = masks[tile] ^ entry;
    const direction = directions.find(({ port }) => port === exit);
    const x = tile % 3 + direction.dx;
    const y = Math.floor(tile / 3) + direction.dy;
    if (tile === 8 && exit === east) {
      return { wet, won: true, message: "Rainwater made it to the garden." };
    }
    const nextTile = y * 3 + x;
    const leak = { tile, port: exit };
    if (x < 0 || x > 2 || y < 0 || y > 2) {
      return { wet, leak, message: "Water spilled over the " + direction.name + " edge." };
    }
    if (!(masks[nextTile] & direction.opposite)) {
      return { wet, leak, message: "The next pipe has no matching opening." };
    }
    tile = nextTile;
    entry = direction.opposite;
  }
  return { wet, message: "The pipes form a loop away from the garden." };
}
