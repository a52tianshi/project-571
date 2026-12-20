import { test } from 'node:test';
import assert from 'node:assert/strict';
import { axialToPixel, EDGE_NEIGHBORS, hexVertices } from './hex.ts';

test('each hex edge k lies exactly between center and neighbor k', () => {
  const size = 40;
  const origin = { q: 3, r: 4 };
  const c0 = axialToPixel(origin, size);
  const verts = hexVertices(c0, size);

  EDGE_NEIGHBORS.forEach((delta, k) => {
    const nb = { q: origin.q + delta.q, r: origin.r + delta.r };
    const c1 = axialToPixel(nb, size);
    const vA = verts[k];
    const vB = verts[(k + 1) % 6];

    const edgeMidX = (vA.x + vB.x) / 2;
    const edgeMidY = (vA.y + vB.y) / 2;
    const centerMidX = (c0.x + c1.x) / 2;
    const centerMidY = (c0.y + c1.y) / 2;

    assert.ok(Math.abs(edgeMidX - centerMidX) < 1e-6, `edge ${k} x mismatch`);
    assert.ok(Math.abs(edgeMidY - centerMidY) < 1e-6, `edge ${k} y mismatch`);
  });
});
