import { getDevicePorts, isShuntToGround } from "./circuitEdit";
import type { AnySchematicNode, CircuitNodeData } from "./circuitLayout";
import type { CircuitElement } from "../types";

export type HandleRole = "source" | "target";

export interface NodeHandleDef {
  id: string;
  type: HandleRole;
}

function horizHandleType(port: { side: string; polarity?: string; role?: string }): HandleRole {
  if (port.polarity === "out") return "source";
  if (port.role === "signal") return "target";
  return port.side === "right" ? "source" : "target";
}

export function listNodeHandles(node: AnySchematicNode): NodeHandleDef[] {
  if (node.type === "junction") {
    const sides = ["left", "right", "top", "bottom"];
    return sides.flatMap((side) => [
      { id: side, type: "source" as const },
      { id: `${side}-tgt`, type: "target" as const },
    ]);
  }
  if (node.type === "subcircuit") {
    const data = node.data as { ports?: Array<{ net: string }> };
    return (data.ports ?? []).flatMap((p) => [
      { id: `port:${p.net}`, type: "source" as const },
      { id: `port:${p.net}-tgt`, type: "target" as const },
    ]);
  }
  const data = node.data as CircuitNodeData;
  const el = data.element as CircuitElement;
  if (el.kind === "net_label") {
    return [
      { id: "pin:net", type: "source" },
      { id: "pin:net-tgt", type: "target" },
    ];
  }
  const ports = getDevicePorts(el, data.groundName);
  if (data.isVerticalGnd && data.cleanSchematic) {
    const handles: NodeHandleDef[] = [];
    const top = ports.find((p) => p.side === "top");
    const left = ports.find((p) => p.side === "left");
    if (top) {
      handles.push({ id: `pin:${top.id}`, type: "source" });
      handles.push({ id: `pin:${top.id}-tgt`, type: "target" });
    }
    if (left) {
      handles.push({ id: `pin:${left.id}`, type: "source" });
      handles.push({ id: `pin:${left.id}-tgt`, type: "target" });
    }
    return handles;
  }
  return ports.flatMap((p) => [
    { id: `pin:${p.id}`, type: "source" as const },
    { id: `pin:${p.id}-tgt`, type: "target" as const },
  ]);
}

export function handleExists(node: AnySchematicNode, handle: string | null | undefined, role: HandleRole): boolean {
  if (!handle) return true;
  return listNodeHandles(node).some((h) => h.id === handle && h.type === role);
}

export function isVerticalShunt(el: CircuitElement, ground: string): boolean {
  return isShuntToGround(el, ground);
}
