import { useViewport } from "@xyflow/react";
import type { RegionFrame } from "../lib/regions";

export function RegionLayer({ frames }: { frames: RegionFrame[] }) {
  const { x, y, zoom } = useViewport();
  return <div className="region-layer" style={{ transform: `translate(${x}px,${y}px) scale(${zoom})` }}>
    {frames.map(f => <div className="schematic-region" key={f.id} style={{
      left:f.x, top:f.y, width:f.w, height:f.h, color:`var(${f.tone})`
    }}>
      <span>{f.region.name}</span>
    </div>)}
  </div>;
}
