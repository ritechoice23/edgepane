// How many servers are connected right now, so quitting the whole app can warn first.
let connected = 0;
export const setConnected = (n: number) => { connected = n; };
export const getConnected = () => connected;

const workspaceGuards = new Map<string, () => boolean>();

export function registerWorkspaceGuard(id: string, check: () => boolean) {
  workspaceGuards.set(id, check);
  return () => { workspaceGuards.delete(id); };
}

export function canCloseWorkspace(id?: string) {
  if (id !== undefined) return workspaceGuards.get(id)?.() ?? true;
  return [...workspaceGuards.values()].every((check) => check());
}
