export function nextDirtyFlag(hydrated: boolean, hasCircuit: boolean): { hydrated: boolean; dirty: boolean } {
  if (!hasCircuit) return { hydrated, dirty: false };
  if (!hydrated) return { hydrated: true, dirty: false };
  return { hydrated: true, dirty: true };
}
