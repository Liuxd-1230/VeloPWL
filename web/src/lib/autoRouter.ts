//! Publication-grade Schematic Auto-Layout (Multi-Zone + Sugiyama Barycenter)
//! and Track-Allocated Obstacle-Avoiding Orthogonal Wire Router with Bridge Arcs.

import type { Position } from "@xyflow/react";

export interface RouteBox {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Point2D {
  x: number;
  y: number;
}

export interface EdgeRouteSpec {
  id: string;
  netName: string;
  sourceId: string;
  targetId: string;
  corridorY?: number; // Pre-allocated horizontal corridor lane (zero overlap!)
  corridorX?: number; // Pre-allocated vertical lane offset
  crossings?: number[]; // X coordinates on horizontal segments where another net crosses vertically -> bridge arc!
}

/**
 * Interval overlap test for track allocation (greedy interval graph coloring).
 * Ensures two horizontal wires sharing overlapping X spans NEVER land on the same Y coordinate.
 */
export class TrackAllocator {
  private tracks: Array<Array<[number, number]>> = [];

  alloc(a: number, b: number, pad = 12): number {
    const lo = Math.min(a, b) - pad;
    const hi = Math.max(a, b) + pad;
    for (let t = 0; t < this.tracks.length; t++) {
      const collides = this.tracks[t].some(([s, e]) => !(hi < s || lo > e));
      if (!collides) {
        this.tracks[t].push([lo, hi]);
        return t;
      }
    }
    this.tracks.push([[lo, hi]]);
    return this.tracks.length - 1;
  }
}

export function segIntersectsBox(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  b: RouteBox,
  margin = 6
): boolean {
  const bx1 = b.x - margin;
  const by1 = b.y - margin;
  const bx2 = b.x + b.w + margin;
  const by2 = b.y + b.h + margin;

  if (Math.abs(y1 - y2) < 1.5) {
    // Horizontal segment
    const lo = Math.min(x1, x2);
    const hi = Math.max(x1, x2);
    return y1 > by1 && y1 < by2 && hi > bx1 && lo < bx2;
  }
  if (Math.abs(x1 - x2) < 1.5) {
    // Vertical segment
    const lo = Math.min(y1, y2);
    const hi = Math.max(y1, y2);
    return x1 > bx1 && x1 < bx2 && hi > by1 && lo < by2;
  }
  return false;
}

export function polylineHitsObstacles(
  pts: Point2D[],
  obstacles: RouteBox[],
  excludeIds: Set<string>
): boolean {
  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i];
    const b = pts[i + 1];
    for (const box of obstacles) {
      if (excludeIds.has(box.id)) continue;
      if (segIntersectsBox(a.x, a.y, b.x, b.y, box, 4)) return true;
    }
  }
  return false;
}

// Keep the inexpensive normal path for straight rails, manual edits and clear
// feedback lanes. Only blocked automatic wires need a visibility-grid search.
export function computeOrthogonalWaypoints(...args: Parameters<typeof preferredRoute>): ReturnType<typeof preferredRoute> {
  const initial = preferredRoute(...args);
  const [sx,sy,tx,ty,sPos,tPos,source,target,offset,boxes] = args;
  const excluded = new Set([source,target]);
  if (Math.abs(offset) >= 0.5 || !polylineHitsObstacles(initial.pts,boxes,excluded)) return initial;
  const pts = routeAroundBoxes({x:sx,y:sy},{x:tx,y:ty},sPos,tPos,boxes,excluded);
  if (!pts) return initial;
  const spans = pts.slice(1).map((b,i) => {
    const a = pts[i];
    return {a,b,length:Math.abs(b.x-a.x)+Math.abs(b.y-a.y)};
  });
  const inner = spans.length > 2 ? spans.slice(1,-1) : spans;
  const {a,b} = inner.reduce((best,s) => s.length > best.length ? s : best);
  const handleX = (a.x+b.x)/2, handleY = (a.y+b.y)/2;
  return {pts,handleX,handleY,dragAxis:a.x === b.x ? "x" : "y",labelX:handleX,labelY:handleY-9};
}

function routeAroundBoxes(start:Point2D, end:Point2D, from:Position, to:Position,
  boxes:RouteBox[], excluded:Set<string>):Point2D[] | null {
  const stub = (p:Point2D, side:Position) => ({
    x:p.x + (side === "right" ? 8 : side === "left" ? -8 : 0),
    y:p.y + (side === "bottom" ? 8 : side === "top" ? -8 : 0),
  });
  const a = stub(start,from), b = stub(end,to);
  // A shunt tee shares its point with a device pin on the top boundary.
  // Let the bus run along that boundary, but never enter the shunt body.
  const clear = (p:Point2D, q:Point2D, lead=false) => !boxes.some(box => {
    if (excluded.has(box.id)) return !lead && segIntersectsBox(p.x,p.y,q.x,q.y,box,-1);
    const onRail = p.y === q.y && Math.abs(p.y-box.y)<0.5 &&
      [start,end].some(t => Math.abs(t.y-box.y)<0.5 && t.x >= box.x && t.x <= box.x+box.w);
    return segIntersectsBox(p.x,p.y,q.x,q.y,box,onRail ? -0.5 : 4);
  });
  if (!clear(start,a,true) || !clear(b,end,true)) return null;
  const xs = new Set([a.x,b.x]), ys = new Set([a.y,b.y]);
  for (const box of boxes) {
    xs.add(Math.floor((box.x-6)/8)*8);
    xs.add(Math.ceil((box.x+box.w+6)/8)*8);
    ys.add(Math.floor((box.y-6)/8)*8);
    ys.add(Math.ceil((box.y+box.h+6)/8)*8);
  }
  // Bound work during drag. Retain the existing route and its lint warning if
  // the graph is too large or no clear path reaches the pin.
  if (xs.size*ys.size > 6400) return null;
  const X = [...xs].sort((u,v)=>u-v), Y = [...ys].sort((u,v)=>u-v);
  const width = X.length;
  const index = (p:Point2D) => Y.indexOf(p.y)*width+X.indexOf(p.x);
  const point = (i:number) => ({x:X[i%width], y:Y[Math.floor(i/width)]});
  const distance = (u:Point2D,v:Point2D) => Math.abs(u.x-v.x)+Math.abs(u.y-v.y);
  // Retain incoming axis in the state so a shorter path with more bends
  // cannot discard the best approach to the next segment.
  const origin = index(a);
  const first = 2*origin+Number(a.x === start.x);
  const goal = index(b), lastAxis = Number(b.x === end.x);
  const cost = new Map([[first,0]]), prev = new Map<number,number>();
  const open = new Set([first]);
  let best = Infinity, winner = -1;
  while (open.size) {
    let key = -1, estimate = best;
    for (const k of open) {
      const f = cost.get(k)!+distance(point(k>>1),b);
      if (f < estimate) { estimate=f; key=k; }
    }
    if (key < 0) break;
    open.delete(key);
    const i = key>>1, p = point(i);
    if (i === goal) {
      const total = cost.get(key)! + ((key&1) === lastAxis ? 0 : 24);
      if (total < best) { best=total; winner=key; }
      continue;
    }
    const col = i%width;
    for (const next of [col ? i-1 : -1,col+1<width ? i+1 : -1,i-width,i+width]) {
      if (next < 0 || next >= width*Y.length) continue;
      const q = point(next);
      if (i === origin && (q.x-p.x)*(a.x-start.x)+(q.y-p.y)*(a.y-start.y)<0) continue;
      if (next === goal && (p.x-q.x)*(b.x-end.x)+(p.y-q.y)*(b.y-end.y)<0) continue;
      const axis = Number(q.x === p.x), k = next*2+axis;
      const c = cost.get(key)!+distance(p,q)+(axis === (key&1) ? 0 : 24);
      if (c >= (cost.get(k) ?? Infinity)) continue;
      if (!clear(p,q)) continue;
      cost.set(k,c);
      prev.set(k,key);
      open.add(k);
    }
  }
  if (winner < 0) return null;
  const path = [end];
  for (let k:number|undefined=winner; k !== undefined; k=prev.get(k)) path.push(point(k>>1));
  path.push(start);
  const route = simplifyOrtho(path.reverse());
  if (route.length < 2 || route.slice(1).some((p,i) => !clear(route[i],p,i===0 || i===route.length-2))) return null;
  return route;
}

/**
 * Compute clean orthogonal polyline waypoints from (sx, sy, sPos) to (tx, ty, tPos),
 * honoring dedicated corridor tracks and avoiding all intermediate component boxes!
 */
function preferredRoute(
  sx: number,
  sy: number,
  tx: number,
  ty: number,
  sPos: Position,
  tPos: Position,
  sourceId: string,
  targetId: string,
  userOffset: number,
  obstacles: RouteBox[],
  corridorY?: number,
  sourceStub = 16
): {
  pts: Point2D[];
  handleX: number;
  handleY: number;
  dragAxis: "x" | "y";
  labelX: number;
  labelY: number;
} {
  const sHoriz = sPos === "left" || sPos === "right";
  const tHoriz = tPos === "left" || tPos === "right";
  const sDir = sPos === "left" ? -1 : sPos === "right" ? 1 : sPos === "top" ? -1 : 1;
  const tDir = tPos === "left" ? -1 : tPos === "right" ? 1 : tPos === "top" ? -1 : 1;
  const exclude = new Set([sourceId, targetId]);

  // 1. User manually dragged a waypoint offset -> honor explicit userOffset directly
  if (Math.abs(userOffset) >= 0.5) {
    if (corridorY !== undefined) {
      const cy = corridorY + userOffset;
      const sx1 = sHoriz ? sx + sDir * sourceStub : sx;
      const tx1 = tHoriz ? tx + tDir * 16 : tx;
      const pts: Point2D[] = [{ x: sx, y: sy }];
      if (sHoriz) pts.push({ x: sx1, y: sy });
      pts.push({ x: sx1, y: cy }, { x: tx1, y: cy });
      if (tHoriz) pts.push({ x: tx1, y: ty });
      pts.push({ x: tx, y: ty });
      return {
        pts: simplifyOrtho(pts),
        handleX: (sx1 + tx1) / 2,
        handleY: cy,
        dragAxis: "y",
        labelX: (sx1 + tx1) / 2,
        labelY: cy - 9,
      };
    }
    if (sHoriz && tHoriz) {
      if (Math.abs(sy - ty) < 2) {
        const my = sy + userOffset;
        const dir = tx >= sx ? 1 : -1;
        const x1 = sx + dir * 16;
        const x2 = tx - dir * 16;
        return {
          pts: simplifyOrtho([
            { x: sx, y: sy },
            { x: x1, y: sy },
            { x: x1, y: my },
            { x: x2, y: my },
            { x: x2, y: ty },
            { x: tx, y: ty },
          ]),
          handleX: (x1 + x2) / 2,
          handleY: my,
          dragAxis: "y",
          labelX: (x1 + x2) / 2,
          labelY: my - 9,
        };
      }
      const midX = (sx + tx) / 2 + userOffset;
      return {
        pts: simplifyOrtho([
          { x: sx, y: sy },
          { x: midX, y: sy },
          { x: midX, y: ty },
          { x: tx, y: ty },
        ]),
        handleX: midX,
        handleY: (sy + ty) / 2,
        dragAxis: "x",
        labelX: midX,
        labelY: sy - 9,
      };
    }
    if (!sHoriz && !tHoriz) {
      const midY = (sy + ty) / 2 + userOffset;
      return {
        pts: simplifyOrtho([
          { x: sx, y: sy },
          { x: sx, y: midY },
          { x: tx, y: midY },
          { x: tx, y: ty },
        ]),
        handleX: (sx + tx) / 2,
        handleY: midY,
        dragAxis: "y",
        labelX: (sx + tx) / 2,
        labelY: midY - 9,
      };
    }
    const bendY = ty + userOffset;
    return {
      pts: simplifyOrtho([
        { x: sx, y: sy },
        { x: sx, y: bendY },
        { x: tx, y: bendY },
        { x: tx, y: ty },
      ]),
      handleX: (sx + tx) / 2,
      handleY: bendY,
      dragAxis: "y",
      labelX: (sx + tx) / 2,
      labelY: bendY - 9,
    };
  }

  // 2. If a dedicated track-allocated corridorY was assigned (feedback / cross-zone wire), use clean corridor route!
  if (corridorY !== undefined) {
    let sx1 = sHoriz ? sx + sDir * sourceStub : sx;
    let tx1 = tHoriz ? tx + tDir * 16 : tx;
    // Ensure vertical drop from (sx1, sy) -> (sx1, corridorY) doesn't slice through a shunt component underneath a rail junction
    const findClearVerticalX = (x0: number, yA: number, yB: number, endX: number, direction: number): number => {
      const hitsAt = (x: number) =>
        obstacles.some((b) => !exclude.has(b.id) && segIntersectsBox(x, yA, x, yB, b, 6));
      if (!hitsAt(x0)) return x0;
      const blocking = obstacles.filter(
        (b) => !exclude.has(b.id) && segIntersectsBox(x0, yA, x0, yB, b, 6)
      );
      const candidates: number[] = [];
      for (const b of blocking) {
        candidates.push(b.x + b.w + 16, b.x - 16);
      }
      candidates.sort((a, b) => Math.abs(a - x0) - Math.abs(b - x0));
      for (const cx of candidates) {
        if ((cx - endX) * direction >= 0 && !hitsAt(cx)) return cx;
      }
      return x0;
    };
    const clearSx1 = findClearVerticalX(sx1, sy, corridorY, sx, sHoriz ? sDir : 0);
    const clearTx1 = findClearVerticalX(tx1, corridorY, ty, tx, tHoriz ? tDir : 0);
    const pts: Point2D[] = [{ x: sx, y: sy }];
    if (Math.abs(clearSx1 - sx) >= 0.5) pts.push({ x: clearSx1, y: sy });
    pts.push({ x: clearSx1, y: corridorY }, { x: clearTx1, y: corridorY });
    if (Math.abs(clearTx1 - tx) >= 0.5) pts.push({ x: clearTx1, y: ty });
    pts.push({ x: tx, y: ty });
    return {
      pts: simplifyOrtho(pts),
      handleX: (clearSx1 + clearTx1) / 2,
      handleY: corridorY,
      dragAxis: "y",
      labelX: (clearSx1 + clearTx1) / 2,
      labelY: corridorY - 9,
    };
  }

  // 3. Nearly collinear straight wire (0px skew!) — verify obstacle-free first
  if (Math.abs(sy - ty) < 1.5 && sHoriz && tHoriz) {
    const straight = [
      { x: sx, y: sy },
      { x: tx, y: ty },
    ];
    if (!polylineHitsObstacles(straight, obstacles, exclude)) {
      const mx = (sx + tx) / 2;
      return {
        pts: straight,
        handleX: mx,
        handleY: sy,
        dragAxis: "y",
        labelX: mx,
        labelY: sy - 10,
      };
    }
  }
  if (Math.abs(sx - tx) < 1.5 && !sHoriz && !tHoriz) {
    const straight = [
      { x: sx, y: sy },
      { x: tx, y: ty },
    ];
    if (!polylineHitsObstacles(straight, obstacles, exclude)) {
      const my = (sy + ty) / 2;
      return {
        pts: straight,
        handleX: sx,
        handleY: my,
        dragAxis: "x",
        labelX: sx + 12,
        labelY: my,
      };
    }
  }

  // 4. Try clean L-bend or Z-bend candidates and pick the first obstacle-free route!
  const candidates: Array<{ pts: Point2D[]; hx: number; hy: number; axis: "x" | "y" }> = [];
  if (sHoriz && tHoriz) {
    // Only use simple 3-segment Z if moving in matching exit direction
    const forward = (sPos === "right" && tx >= sx + 20) || (sPos === "left" && tx <= sx - 20);
    if (forward) {
      const midX = (sx + tx) / 2;
      candidates.push({
        pts: [
          { x: sx, y: sy },
          { x: midX, y: sy },
          { x: midX, y: ty },
          { x: tx, y: ty },
        ],
        hx: midX,
        hy: (sy + ty) / 2,
        axis: "x",
      });
    }
  } else if (!sHoriz && !tHoriz) {
    const midY = (sy + ty) / 2;
    candidates.push({
      pts: [
        { x: sx, y: sy },
        { x: sx, y: midY },
        { x: tx, y: midY },
        { x: tx, y: ty },
      ],
      hx: (sx + tx) / 2,
      hy: midY,
      axis: "y",
    });
  } else if (sHoriz && !tHoriz) {
    // Horizontal -> Vertical L-bend (if target is in exit direction)
    if ((sDir > 0 && tx >= sx) || (sDir < 0 && tx <= sx)) {
      candidates.push({
        pts: [
          { x: sx, y: sy },
          { x: tx, y: sy },
          { x: tx, y: ty },
        ],
        hx: (sx + tx) / 2,
        hy: sy,
        axis: "y",
      });
    }
  } else {
    // Vertical -> Horizontal L-bend
    if (((sDir > 0 && ty >= sy) || (sDir < 0 && ty <= sy)) && (sx - tx) * tDir >= 0) {
      candidates.push({
        pts: [
          { x: sx, y: sy },
          { x: sx, y: ty },
          { x: tx, y: ty },
        ],
        hx: (sx + tx) / 2,
        hy: ty,
        axis: "y",
      });
    }
  }

  for (const c of candidates) {
    if (!polylineHitsObstacles(c.pts, obstacles, exclude)) {
      const clean = simplifyOrtho(c.pts);
      return {
        pts: clean,
        handleX: c.hx,
        handleY: c.hy,
        dragAxis: c.axis,
        labelX: c.hx,
        labelY: c.hy - 9,
      };
    }
  }

  // 5. Fallback smart obstacle-avoiding corridor detour: find nearest clear Y above or below blocking boxes
  const sx1 = sHoriz ? sx + sDir * sourceStub : sx;
  const tx1 = tHoriz ? tx + tDir * 16 : tx;
  const loX = Math.min(sx1, tx1) - 8;
  const hiX = Math.max(sx1, tx1) + 8;
  const relevantBoxes = obstacles.filter(
    (b) => !exclude.has(b.id) && b.x + b.w > loX && b.x < hiX
  );
  const midY = (sy + ty) / 2;
  let bestY = midY;
  const tryYs: number[] = [midY];
  for (const b of relevantBoxes) {
    tryYs.push(b.y - 18, b.y + b.h + 18);
  }
  if (relevantBoxes.length > 0) {
    tryYs.push(
      Math.min(...relevantBoxes.map((b) => b.y)) - 22,
      Math.max(...relevantBoxes.map((b) => b.y + b.h)) + 22
    );
  }
  tryYs.sort((a, b) => Math.abs(a - midY) - Math.abs(b - midY));
  for (const cy of tryYs) {
    const testPts: Point2D[] = [{ x: sx, y: sy }];
    if (sHoriz) testPts.push({ x: sx1, y: sy });
    testPts.push({ x: sx1, y: cy }, { x: tx1, y: cy });
    if (tHoriz) testPts.push({ x: tx1, y: ty });
    testPts.push({ x: tx, y: ty });
    if (!polylineHitsObstacles(testPts, obstacles, exclude)) {
      bestY = cy;
      break;
    }
  }

  const pts: Point2D[] = [{ x: sx, y: sy }];
  if (sHoriz) pts.push({ x: sx1, y: sy });
  pts.push({ x: sx1, y: bestY }, { x: tx1, y: bestY });
  if (tHoriz) pts.push({ x: tx1, y: ty });
  pts.push({ x: tx, y: ty });

  return {
    pts: simplifyOrtho(pts),
    handleX: (sx1 + tx1) / 2,
    handleY: bestY,
    dragAxis: "y",
    labelX: (sx1 + tx1) / 2,
    labelY: bestY - 9,
  };
}

/** Remove redundant collinear intermediate points from an orthogonal polyline. */
const snap8 = (v: number) => Math.round(v / 8) * 8;

export function simplifyOrtho(pts: Point2D[]): Point2D[] {
  if (pts.length < 2) return pts;
  const first = pts[0], last = pts[pts.length-1];
  const snapped = pts.map(p => ({
    x:p.x === first.x || p.x === last.x ? p.x : snap8(p.x),
    y:p.y === first.y || p.y === last.y ? p.y : snap8(p.y),
  }));
  if (snapped.length <= 2) return snapped;
  const out: Point2D[] = [snapped[0]];
  for (let i = 1; i < snapped.length; i++) {
    const prev = out[out.length - 1];
    const cur = snapped[i];
    if (Math.hypot(cur.x - prev.x, cur.y - prev.y) < 0.5) continue;
    if (out.length >= 2) {
      const pp = out[out.length - 2];
      const sameX = Math.abs(pp.x - prev.x) < 0.5 && Math.abs(prev.x - cur.x) < 0.5;
      const sameY = Math.abs(pp.y - prev.y) < 0.5 && Math.abs(prev.y - cur.y) < 0.5;
      if (sameX || sameY) {
        out[out.length - 1] = cur;
        continue;
      }
    }
    out.push(cur);
  }
  return out;
}

/**
 * Convert an orthogonal polyline into an SVG path string with crisp rounded 3px corners
 * and 5px semicircle bridge jump arcs wherever another wire crosses vertically!
 */
export function polylineToSvgPath(
  pts: Point2D[],
  verticalCrossings?: Array<{ x: number; y1: number; y2: number; net: string }>,
  myNet?: string
): string {
  if (pts.length < 2) return "";
  const cmds: string[] = [`M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`];
  const rJump = 5;

  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i];
    const b = pts[i + 1];

    // Check if this is a horizontal segment crossed perpendicularly by vertical segments of OTHER nets
    if (
      verticalCrossings &&
      verticalCrossings.length > 0 &&
      Math.abs(a.y - b.y) < 1.5 &&
      Math.abs(b.x - a.x) > rJump * 4
    ) {
      const dir = b.x >= a.x ? 1 : -1;
      const loX = Math.min(a.x, b.x) + rJump * 2;
      const hiX = Math.max(a.x, b.x) - rJump * 2;
      const y = a.y;
      const hits = verticalCrossings
        .filter(
          (v) =>
            v.net !== myNet &&
            v.x > loX &&
            v.x < hiX &&
            y > Math.min(v.y1, v.y2) + 4 &&
            y < Math.max(v.y1, v.y2) - 4
        )
        .map((v) => v.x)
        .sort((u, w) => (dir > 0 ? u - w : w - u));

      // Deduplicate closely spaced crossings
      const uniqueHits: number[] = [];
      for (const hx of hits) {
        if (uniqueHits.length === 0 || Math.abs(hx - uniqueHits[uniqueHits.length - 1]) > rJump * 2.4) {
          uniqueHits.push(hx);
        }
      }

      if (uniqueHits.length > 0) {
        for (const hx of uniqueHits) {
          const xStart = hx - dir * rJump;
          const xEnd = hx + dir * rJump;
          const sweep = dir > 0 ? 1 : 0; // arc always arches upward cleanly!
          cmds.push(`L ${xStart.toFixed(1)} ${y.toFixed(1)}`);
          cmds.push(`A ${rJump} ${rJump} 0 0 ${sweep} ${xEnd.toFixed(1)} ${y.toFixed(1)}`);
        }
        cmds.push(`L ${b.x.toFixed(1)} ${b.y.toFixed(1)}`);
        continue;
      }
    }

    cmds.push(`L ${b.x.toFixed(1)} ${b.y.toFixed(1)}`);
  }

  return cmds.join(" ");
}
