import { useRef } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  useReactFlow,
  useStore,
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
  sourceStub?: number;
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
  const handleZoom = useStore(state => selected ? state.transform[2] : 1);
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
    d?.corridorY, d?.sourceStub
  );
  const path = polylineToSvgPath(geom.pts, d?.verticalCrossings, d?.netName);

  const handlePointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    e.stopPropagation();
    e.preventDefault();
    const onChange = d?.onWireOffsetChange;
    if (!onChange) return;
    startRef.current = { clientX: e.clientX, clientY: e.clientY, baseOffset: userOffset };
    const zoom = getZoom() || 1;
    const offsetAt = (ev: PointerEvent) => {
      if (!startRef.current) return userOffset;
      const deltaPx =
        geom.dragAxis === "x"
          ? (ev.clientX - startRef.current.clientX) / zoom
          : (ev.clientY - startRef.current.clientY) / zoom;
      return Math.round((startRef.current.baseOffset + deltaPx) / 8) * 8;
    };
    const onMove = (ev: PointerEvent) => {
      if (ev.pointerId === e.pointerId) onChange(id, offsetAt(ev));
    };
    const onUp = (ev: PointerEvent) => {
      if (ev.pointerId !== e.pointerId) return;
      d?.onWireOffsetCommit?.(id, ev.type === "pointercancel" ? userOffset : offsetAt(ev));
      startRef.current = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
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
              transform: `translate(-50%, -50%) translate(${geom.handleX}px, ${geom.handleY}px) scale(${1 / handleZoom})`,
            }}
            onPointerDown={handlePointerDown}
            onClick={e => e.stopPropagation()}
            onKeyDown={e => {
              const keys = geom.dragAxis === "x" ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
              if (!keys.includes(e.key) && e.key !== "Home") return;
              e.stopPropagation();
              e.preventDefault();
              d.onWireOffsetCommit?.(id, e.key === "Home" ? 0 : userOffset + (e.key === keys[0] ? -8 : 8));
            }}
            onDoubleClick={(e) => {
              e.stopPropagation();
              d.onWireOffsetCommit?.(id, 0);
            }}
            title="拖动或按方向键调整走线，双击或按 Home 复位"
            aria-label="调节导线拐点"
          />
        )}
      </EdgeLabelRenderer>
    </>
  );
}
