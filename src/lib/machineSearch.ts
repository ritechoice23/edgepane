export function matchesMachine(query: string, name: string, host: string, user: string, tags: string[]) {
  const text = [name, host, user, user + "@" + host, ...tags].join(" ").toLowerCase();
  return query.trim().toLowerCase().split(/\s+/).every(term => text.includes(term));
}

export function visibleSelection(ids: string[], checked: boolean) {
  return new Set(checked ? ids : []);
}
