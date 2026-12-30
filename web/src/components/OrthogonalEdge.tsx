import { useRef } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  useReactFlow,
  type EdgeProps,
} from "@xyflow/react";
import {
  computeOrthogonalWaypoints,
  polylineToSvgPath,
  type RouteBox,
} from "../lib/autoRouter";

export type RoutingObstacle = RouteBox;

export interface VerticalWireSegment {
  x: number;
  y1: number;
  y2: number;
  net: string;
}

export interface OrthogonalEdgeData extends Record<string, unknown> {
  edgeKind: "net" | "signal";
  netName: string;
  wireOffset?: number;
  corridorY?: number;
  obstacles?: RoutingObstacle[];
  verticalCrossings?: VerticalWireSegment[];
  onWireOffsetChange?: (edgeId: string, nextOffset: number) => void;
  onWireOffsetCommit?: (edgeId: string, nextOffset: number) => void;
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
  const userOffset = typeof d?.wireOffset === "number" ? d.wireOffset : 0;
  const startRef = useRef<{ clientX: number; clientY: number; baseOffset: number } | null>(null);

  const geom = computeOrthogonalWaypoints(
    sourceX,
    sourceY,
    targetX,
    targetY,
    sourcePosition,
    targetPosition,
    source,
    target,
    userOffset,
    d?.obstacles ?? [],
    d?.corridorY
  );
  const path = polylineToSvgPath(geom.pts, d?.verticalCrossings, d?.netName);

  const handlePointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    e.preventDefault();
    const onChange = d?.onWireOffsetChange;
    if (!onChange) return;
    startRef.current = { clientX: e.clientX, clientY: e.clientY, baseOffset: userOffset };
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
    const onUp = (ev: PointerEvent) => {
      if (startRef.current) {
        const deltaPx =
          geom.dragAxis === "x"
            ? (ev.clientX - startRef.current.clientX) / zoom
            : (ev.clientY - startRef.current.clientY) / zoom;
        const snapped = Math.round((startRef.current.baseOffset + deltaPx) / 8) * 8;
        d?.onWireOffsetCommit?.(id, snapped);
      }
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
        path={path}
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
              d.onWireOffsetCommit?.(id, 0);
            }}
            title="拖拽调节正交导线拐点位置 · 双击复位智能避障走线"
            aria-label="调节导线拐点"
          />
        )}
      </EdgeLabelRenderer>
    </>
  );
}
