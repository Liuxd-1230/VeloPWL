import { useRef } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  Position,
  useReactFlow,
  type EdgeProps,
} from "@xyflow/react";

export interface RoutingObstacle {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface OrthogonalEdgeData extends Record<string, unknown> {
  edgeKind: "net" | "signal";
  netName: string;
  wireOffset?: number;
  obstacles?: RoutingObstacle[];
  onWireOffsetChange?: (edgeId: string, nextOffset: number) => void;
}

function horizSegHitsBox(x1: number, x2: number, y: number, b: RoutingObstacle): boolean {
  const lo = Math.min(x1, x2);
  const hi = Math.max(x1, x2);
  return hi > b.x + 6 && lo < b.x + b.w - 6 && y > b.y + 4 && y < b.y + b.h - 4;
}

function autoDetourY(
  sx: number,
  tx: number,
  y: number,
  sourceId: string,
  targetId: string,
  obstacles?: RoutingObstacle[]
): number {
  if (!obstacles || obstacles.length === 0) return 0;
  const hits = obstacles.filter(
    (b) => b.id !== sourceId && b.id !== targetId && horizSegHitsBox(sx, tx, y, b)
  );
  if (hits.length === 0) return 0;
  const minTop = Math.min(...hits.map((b) => b.y)) - 18;
  const maxBot = Math.max(...hits.map((b) => b.y + b.h)) + 18;
  const upDelta = minTop - y;
  const downDelta = maxBot - y;
  return Math.abs(upDelta) <= Math.abs(downDelta) ? upDelta : downDelta;
}

/**
 * Computes a clean Manhattan orthogonal path with an optional user-draggable mid-segment offset.
 * - Horizontal-to-Horizontal (e.g. Right -> Left): 3 segments with draggable vertical middle segment (offset shifts X).
 * - Vertical-to-Vertical (e.g. Bottom -> Top): 3 segments with draggable horizontal middle segment (offset shifts Y).
 * - Mixed (e.g. Right -> Top / Bottom -> Left): L-bend or 3-segment with draggable bend offset.
 */
function buildOrthogonalPath(
  sx: number,
  sy: number,
  tx: number,
  ty: number,
  sPos: Position,
  tPos: Position,
  offset: number
): {
  path: string;
  handleX: number;
  handleY: number;
  dragAxis: "x" | "y";
  labelX: number;
  labelY: number;
} {
  const sHoriz = sPos === Position.Left || sPos === Position.Right;
  const tHoriz = tPos === Position.Left || tPos === Position.Right;

  // Nearly straight horizontal or vertical wire with zero offset
  if (Math.abs(offset) < 0.5 && Math.abs(sy - ty) < 1.5 && sHoriz && tHoriz) {
    const mx = (sx + tx) / 2;
    return {
      path: `M ${sx} ${sy} L ${tx} ${ty}`,
      handleX: mx,
      handleY: sy,
      dragAxis: "y",
      labelX: mx,
      labelY: sy - 10,
    };
  }
  if (Math.abs(offset) < 0.5 && Math.abs(sx - tx) < 1.5 && !sHoriz && !tHoriz) {
    const my = (sy + ty) / 2;
    return {
      path: `M ${sx} ${sy} L ${tx} ${ty}`,
      handleX: sx,
      handleY: my,
      dragAxis: "x",
      labelX: sx + 12,
      labelY: my,
    };
  }

  if (sHoriz && tHoriz) {
    // If nearly aligned horizontally but user dragged offset vertically, create a clean U-detour
    if (Math.abs(sy - ty) < 2 && Math.abs(offset) >= 0.5) {
      const my = sy + offset;
      const stub = 16;
      const dir = tx >= sx ? 1 : -1;
      const x1 = sx + dir * stub;
      const x2 = tx - dir * stub;
      return {
        path: `M ${sx} ${sy} L ${x1} ${sy} L ${x1} ${my} L ${x2} ${my} L ${x2} ${ty} L ${tx} ${ty}`,
        handleX: (x1 + x2) / 2,
        handleY: my,
        dragAxis: "y",
        labelX: (x1 + x2) / 2,
        labelY: my - 9,
      };
    }
    const midX = (sx + tx) / 2 + offset;
    const midY = (sy + ty) / 2;
    return {
      path: `M ${sx} ${sy} L ${midX} ${sy} L ${midX} ${ty} L ${tx} ${ty}`,
      handleX: midX,
      handleY: midY,
      dragAxis: "x",
      labelX: midX,
      labelY: sy - 9,
    };
  }

  if (!sHoriz && !tHoriz) {
    const midY = (sy + ty) / 2 + offset;
    const midX = (sx + tx) / 2;
    return {
      path: `M ${sx} ${sy} L ${sx} ${midY} L ${tx} ${midY} L ${tx} ${ty}`,
      handleX: midX,
      handleY: midY,
      dragAxis: "y",
      labelX: midX,
      labelY: midY - 9,
    };
  }

  // Mixed orientation: horizontal -> vertical or vertical -> horizontal
  if (sHoriz && !tHoriz) {
    const bendX = tx + offset;
    if (Math.abs(offset) < 0.5) {
      return {
        path: `M ${sx} ${sy} L ${tx} ${sy} L ${tx} ${ty}`,
        handleX: (sx + tx) / 2,
        handleY: sy,
        dragAxis: "y",
        labelX: (sx + tx) / 2,
        labelY: sy - 9,
      };
    }
    const midY = (sy + ty) / 2;
    return {
      path: `M ${sx} ${sy} L ${bendX} ${sy} L ${bendX} ${midY} L ${tx} ${midY} L ${tx} ${ty}`,
      handleX: bendX,
      handleY: (sy + midY) / 2,
      dragAxis: "x",
      labelX: bendX,
      labelY: sy - 9,
    };
  }

  // Vertical -> horizontal
  const bendY = ty + offset;
  if (Math.abs(offset) < 0.5) {
    return {
      path: `M ${sx} ${sy} L ${sx} ${ty} L ${tx} ${ty}`,
      handleX: (sx + tx) / 2,
      handleY: ty,
      dragAxis: "y",
      labelX: (sx + tx) / 2,
      labelY: ty - 9,
    };
  }
  return {
    path: `M ${sx} ${sy} L ${sx} ${bendY} L ${tx} ${bendY} L ${tx} ${ty}`,
    handleX: (sx + tx) / 2,
    handleY: bendY,
    dragAxis: "y",
    labelX: (sx + tx) / 2,
    labelY: bendY - 9,
  };
}

export function OrthogonalEdge({
  id,
  source,
  target,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  style,
  markerEnd,
  label,
  labelStyle,
  selected,
  data,
  interactionWidth,
}: EdgeProps) {
  const { getZoom } = useReactFlow();
  const d = data as OrthogonalEdgeData | undefined;
  const rawOffset = typeof d?.wireOffset === "number" ? d.wireOffset : 0;
  // Auto-avoid crossing intermediate component bodies when user has not set a manual waypoint offset
  const autoOff =
    Math.abs(rawOffset) < 0.5 && Math.abs(sourceY - targetY) < 4
      ? autoDetourY(sourceX, targetX, (sourceY + targetY) / 2, source, target, d?.obstacles)
      : 0;
  const offset = Math.abs(rawOffset) >= 0.5 ? rawOffset : autoOff;
  const startRef = useRef<{ clientX: number; clientY: number; baseOffset: number } | null>(null);

  const geom = buildOrthogonalPath(
    sourceX,
    sourceY,
    targetX,
    targetY,
    sourcePosition,
    targetPosition,
    offset
  );

  const handlePointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    e.preventDefault();
    const onChange = d?.onWireOffsetChange;
    if (!onChange) return;
    startRef.current = { clientX: e.clientX, clientY: e.clientY, baseOffset: offset };
    const zoom = getZoom() || 1;
    const onMove = (ev: PointerEvent) => {
      if (!startRef.current) return;
      const deltaPx =
        geom.dragAxis === "x"
          ? (ev.clientX - startRef.current.clientX) / zoom
          : (ev.clientY - startRef.current.clientY) / zoom;
      const snapped = Math.round((startRef.current.baseOffset + deltaPx) / 8) * 8;
      onChange(id, snapped);
    };
    const onUp = () => {
      startRef.current = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <>
      <BaseEdge
        id={id}
        path={geom.path}
        style={style}
        markerEnd={markerEnd}
        interactionWidth={interactionWidth ?? 20}
      />
      <EdgeLabelRenderer>
        {label && (
          <div
            className="ortho-edge-label nodrag nopan"
            style={{
              transform: `translate(-50%, -50%) translate(${geom.labelX}px, ${geom.labelY}px)`,
              color: (labelStyle?.fill as string) ?? "var(--wire)",
            }}
          >
            {label}
          </div>
        )}
        {selected && d?.onWireOffsetChange && (
          <button
            type="button"
            className={`wire-waypoint-handle nodrag nopan axis-${geom.dragAxis}`}
            style={{
              transform: `translate(-50%, -50%) translate(${geom.handleX}px, ${geom.handleY}px)`,
            }}
            onPointerDown={handlePointerDown}
            onDoubleClick={(e) => {
              e.stopPropagation();
              d.onWireOffsetChange?.(id, 0);
            }}
            title="拖拽调节正交导线拐点位置 · 双击复位自动走线"
            aria-label="调节导线拐点"
          />
        )}
      </EdgeLabelRenderer>
    </>
  );
}
