import type { CircuitIR } from "../types";

export interface SavedProject {
  id: string;
  name: string;
  updatedAt: number;
  circuit: CircuitIR;
}

const STORAGE_KEY = "velopwl.projects.v1";

export function listLocalProjects(): SavedProject[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const arr = JSON.parse(raw);
    if (!Array.isArray(arr)) return [];
    return arr
      .filter((p) => p && typeof p.id === "string" && p.circuit)
      .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0));
  } catch {
    return [];
  }
}

export function saveLocalProject(name: string, circuit: CircuitIR): SavedProject[] {
  const cleanName = name.trim() || circuit.meta?.name || "未命名工程";
  const all = listLocalProjects();
  const existingIdx = all.findIndex((p) => p.name === cleanName);
  const entry: SavedProject = {
    id: existingIdx >= 0 ? all[existingIdx].id : `proj_${Date.now()}`,
    name: cleanName,
    updatedAt: Date.now(),
    circuit: {
      ...circuit,
      meta: { ...(circuit.meta ?? {}), name: cleanName },
    },
  };
  const next = existingIdx >= 0 ? all.map((p, i) => (i === existingIdx ? entry : p)) : [entry, ...all];
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next.slice(0, 30)));
  } catch {
    // ignore quota errors
  }
  return listLocalProjects();
}

export function deleteLocalProject(id: string): SavedProject[] {
  const next = listLocalProjects().filter((p) => p.id !== id);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore
  }
  return next;
}
