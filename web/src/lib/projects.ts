import type { CircuitIR } from "../types";

export interface SavedProject {
  id: string;
  name: string;
  updatedAt: number;
  version?: number;
  circuit: CircuitIR;
}

export class ProjectStoreError extends Error {
  code: string;
  existingId?: string;
  constructor(message: string, code: string, existingId?: string) {
    super(message);
    this.code = code;
    this.existingId = existingId;
  }
}

const LEGACY_STORAGE_KEY = "velopwl.projects.v1";
const MIGRATED_FLAG_KEY = "velopwl.projects.migrated.v2";

export function listLegacyLocalProjects(): SavedProject[] {
  try {
    const raw = localStorage.getItem(LEGACY_STORAGE_KEY);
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

/**
 * Load user projects from the cross-port persistent backend store (`%LOCALAPPDATA%\VeloPWL\projects.json`),
 * automatically migrating any legacy port-scoped `localStorage` entries once without loss.
 */
export async function fetchProjects(): Promise<SavedProject[]> {
  try {
    const legacy = listLegacyLocalProjects();
    if (legacy.length > 0 && !localStorage.getItem(MIGRATED_FLAG_KEY)) {
      const migRes = await fetch("/api/projects/migrate", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ projects: legacy }),
      });
      if (migRes.ok) {
        const data = (await migRes.json()) as {
          complete?: boolean;
          skippedCapacity?: number;
          projects?: SavedProject[];
        };
        // Only mark legacy localStorage migration complete when ZERO items were skipped due to capacity (#25)
        if (data.complete !== false && !(data.skippedCapacity && data.skippedCapacity > 0)) {
          try {
            localStorage.setItem(MIGRATED_FLAG_KEY, "1");
          } catch {
            // ignore
          }
        }
        if (Array.isArray(data.projects)) return data.projects;
      }
    }
    const r = await fetch("/api/projects", { cache: "no-store" });
    if (!r.ok) return legacy;
    const data = (await r.json()) as { projects?: SavedProject[] };
    return Array.isArray(data.projects) ? data.projects : legacy;
  } catch {
    return listLegacyLocalProjects();
  }
}

/**
 * Save or update a project in the persistent backend store.
 * - Passing `id` updates that exact project by ID.
 * - Omitting `id` creates a new project; if the name already exists and `overwrite !== true`,
 *   throws `ProjectStoreError` with `code === "DUPLICATE_NAME"` (never silently overwrites!).
 */
export async function saveProject(opts: {
  id?: string | null;
  name: string;
  circuit: CircuitIR;
  overwrite?: boolean;
  expectedVersion?: number | null;
}): Promise<{ project: SavedProject; projects: SavedProject[] }> {
  const cleanName = opts.name.trim() || opts.circuit.meta?.name || "未命名工程";
  const r = await fetch("/api/projects", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      id: opts.id || undefined,
      name: cleanName,
      circuit: opts.circuit,
      overwrite: Boolean(opts.overwrite),
      expectedVersion: opts.expectedVersion ?? undefined,
    }),
  });
  const data = (await r.json()) as {
    ok?: boolean;
    error?: string;
    code?: string;
    existingId?: string;
    project?: SavedProject;
    projects?: SavedProject[];
  };
  if (!r.ok || !data.project || !Array.isArray(data.projects)) {
    throw new ProjectStoreError(
      data.error || `保存工程失败 (${r.status})`,
      data.code || "SAVE_FAILED",
      data.existingId
    );
  }
  return { project: data.project, projects: data.projects };
}

export async function deleteProject(id: string): Promise<SavedProject[]> {
  const r = await fetch(`/api/projects/${encodeURIComponent(id)}`, { method: "DELETE" });
  if (!r.ok) {
    throw new Error(`删除工程失败 (${r.status})`);
  }
  const data = (await r.json()) as { projects?: SavedProject[] };
  return Array.isArray(data.projects) ? data.projects : [];
}
