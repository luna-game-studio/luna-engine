import { directions, east, north, south, west } from "./pipes.js";

function color(hex) {
  return [Number.parseInt(hex.slice(0, 2), 16) / 255,
    Number.parseInt(hex.slice(2, 4), 16) / 255,
    Number.parseInt(hex.slice(4), 16) / 255, 1];
}

export const palette = {
  paper: color("edf6e9"), muted: color("a7bfb8"),
  water: color("7ce4d0"), garden: color("b7d47d"), alert: color("ff9b88"),
  background: color("101f24"), panel: color("15292d"), border: color("2f4a4b"),
  bed: color("0e2024"), tile: color("254043"), wetTile: color("194e4b"),
  edge: color("173136"), pipe: color("8ca69f"),
};

export const WIDTH = 1000;
export const HEIGHT = 560;

const boardX = 507;
const boardY = 97;
const tileSize = 114;
const pitch = 126;

export function tileRect(tile) {
  const x = boardX + tile % 3 * pitch;
  const y = boardY + Math.floor(tile / 3) * pitch;
  return [x, y, x + tileSize, y + tileSize];
}

function box(rect, radius, fill, border = fill) {
  return {
    op: "rounded_box", rect, radii: [radius, radius, radius, radius], borders: [1, 1, 1, 1],
    fill, border, draw_center: true, aa: true,
  };
}

function line(from, to, color, width = 2) {
  return { op: "line", from, to, color, width, aa: true };
}

function circle(center, radius, color) {
  return { op: "circle", center, radius, color, filled: true, width: -1, aa: true };
}

function portPoint(center, { dx, dy }, distance) {
  return [center[0] + dx * distance, center[1] + dy * distance];
}

export function gardenArt(masks, outcome) {
  const p = palette;
  const points = [
    box([0, 0, WIDTH, HEIGHT], 28, p.panel, p.border),
    box([43, 260, 374, 129], 16, p.background, p.border),
    box([490, 80, 400, 400], 20, p.bed, p.border),
    line([448, 61], [448, 499], p.border),
    {
      op: "polygon", points: [[48, 41], [55, 52], [54, 57], [48, 60], [42, 57], [41, 52]],
      colors: [p.water],
    },
  ];
  const inlet = [boardX, boardY + tileSize / 2];
  const outlet = [boardX + 2 * pitch + tileSize, boardY + 2 * pitch + tileSize / 2];
  points.push(line([482, inlet[1]], inlet, p.water, 8));
  points.push(line(outlet, [907, outlet[1]], p.garden, 8));
  points.push(circle([482, inlet[1]], 7, p.water), circle([907, outlet[1]], 7, p.garden));

  for (let tile = 0; tile < masks.length; tile++) {
    const [x, y] = tileRect(tile);
    const center = [x + tileSize / 2, y + tileSize / 2];
    const wet = outcome?.wet.has(tile);
    const pipe = wet ? p.water : p.pipe;
    points.push(box([x, y, tileSize, tileSize], 12, wet ? p.wetTile : p.tile, p.border));
    const ports = directions.filter(({ port }) => masks[tile] & port);
    for (const { port, dx, dy } of ports) {
      const end = portPoint(center, { dx, dy }, tileSize / 2);
      points.push(line(center, end, p.edge, 26));
      if (wet && port === east && tile % 3 < 2 && outcome.wet.has(tile + 1) && masks[tile + 1] & west) {
        points.push(line(end, [end[0] + pitch - tileSize, end[1]], pipe, 14));
      }
      if (wet && port === south && tile < 6 && outcome.wet.has(tile + 3) && masks[tile + 3] & north) {
        points.push(line(end, [end[0], end[1] + pitch - tileSize], pipe, 14));
      }
    }
    points.push(circle(center, 13, p.edge));
    for (const port of ports) {
      points.push(line(center, portPoint(center, port, tileSize / 2), pipe, 14));
      const onInlet = tile === 0 && port.port === west;
      const onOutlet = tile === 8 && port.port === east;
      if (onInlet || onOutlet) {
        points.push(circle(portPoint(center, port, tileSize / 2 - 7), 5, onInlet ? p.water : p.garden));
      }
    }
    points.push(circle(center, 7, pipe));
  }
  if (outcome?.leak) {
    const { tile, port } = outcome.leak;
    const [x, y] = tileRect(tile);
    const center = [x + tileSize / 2, y + tileSize / 2];
    const end = portPoint(center, directions.find((direction) => direction.port === port), tileSize / 2);
    points.push(circle(end, 10, p.edge), circle(end, 6, p.alert));
  }
  return points;
}
