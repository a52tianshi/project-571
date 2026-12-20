import type { Axial } from './types.ts';

const SQRT3 = Math.sqrt(3);

export interface Point {
  x: number;
  y: number;
}

/**
 * 6 个邻格方向，与 hexVertices 生成的边 k (v_k -> v_{(k+1)%6}) 严格一一对应：
 * 0: E (+1, 0), 1: SE (0, +1), 2: SW (-1, +1), 3: W (-1, 0), 4: NW (0, -1), 5: NE (+1, -1)
 */
export const EDGE_NEIGHBORS: readonly Axial[] = [
  { q: 1, r: 0 },
  { q: 0, r: 1 },
  { q: -1, r: 1 },
  { q: -1, r: 0 },
  { q: 0, r: -1 },
  { q: 1, r: -1 },
];

export function axialKey(a: Axial): string {
  return `${a.q},${a.r}`;
}

export function sameAxial(a?: Axial | null, b?: Axial | null): boolean {
  return !!a && !!b && a.q === b.q && a.r === b.r;
}

/** 尖顶六角格（Pointy-Top）轴向坐标转像素中心点。 */
export function axialToPixel(a: Axial, size: number, padX = 56, padY = 52): Point {
  return {
    x: padX + size * SQRT3 * (a.q + a.r / 2),
    y: padY + size * 1.5 * a.r,
  };
}

/** 返回尖顶六角格的 6 个顶点坐标（从右上 -30° 开始顺时针）。 */
export function hexVertices(center: Point, size: number): Point[] {
  const pts: Point[] = [];
  for (let k = 0; k < 6; k++) {
    const rad = ((60 * k - 30) * Math.PI) / 180;
    pts.push({
      x: center.x + size * Math.cos(rad),
      y: center.y + size * Math.sin(rad),
    });
  }
  return pts;
}

export function hexPolygonPoints(center: Point, size: number): string {
  return hexVertices(center, size)
    .map((p) => `${p.x.toFixed(2)},${p.y.toFixed(2)}`)
    .join(' ');
}

export function boardDimensions(cols: number, rows: number, size: number, padX = 56, padY = 52): { width: number; height: number } {
  const hexW = SQRT3 * size;
  const width = padX * 2 + (cols - 0.5) * hexW + hexW * 0.5;
  const height = padY * 2 + (rows - 1) * (1.5 * size);
  return { width: Math.ceil(width), height: Math.ceil(height) };
}
