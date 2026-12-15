// Which environment values are shown in clear text. A variable is identified by its name, not by the row it sits in,
// so a reload, a revert or a removed row can never leave the next row at that position uncovered.

/** The variables currently shown, by `revealKey`. */
export type Revealed = Readonly<Record<string, true>>;

/** A named variable is known by its name; a row with no name yet by its position. */
export const revealKey = (name: string, index: number) => (name ? "n:" + name : "i:" + index);

export const isRevealed = (shown: Revealed, name: string, index: number) => !!shown[revealKey(name, index)];

export function toggleReveal(shown: Revealed, name: string, index: number): Revealed {
  const key = revealKey(name, index);
  if (shown[key]) {
    const { [key]: _gone, ...rest } = shown;
    return rest;
  }
  return { ...shown, [key]: true };
}

/** The row was renamed: it stays shown (or hidden) under its new name, and the old name stops being shown. */
export function renameReveal(shown: Revealed, from: { name: string; index: number }, to: string): Revealed {
  const old = revealKey(from.name, from.index);
  const next = revealKey(to, from.index);
  if (old === next || !shown[old]) return shown;
  const { [old]: _gone, ...rest } = shown;
  return { ...rest, [next]: true };
}

/** A row was removed: its name is no longer shown, and positions have moved, so no position stays shown. */
export function removeReveal(shown: Revealed, name: string): Revealed {
  return Object.fromEntries(Object.keys(shown).filter(key => key.startsWith("n:") && key !== "n:" + name).map(key => [key, true as const]));
}

export const hideAll: Revealed = Object.freeze({});
