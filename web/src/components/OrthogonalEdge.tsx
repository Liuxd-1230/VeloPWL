import { useRef } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  Position,
  useReactFlow,
  type EdgeProps,
} from "@xyflow/react";

export interface OrthogonalEdgeData extends Record<string, unknown> {
  edgeKind: "net" | "signal";
  netName: string;
  wireOffset?: number;
  onWireOffsetChange?: (edgeId: string, nextOffset: number) => void;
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
  const offset = typeof d?.wireOffset === "number" ? d.wireOffset : 0;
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
