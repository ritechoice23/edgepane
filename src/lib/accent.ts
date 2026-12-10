/**
 * Server identity colour. Every server owns one accent from a fixed palette.
 * The colour values live in styles/tokens.css (per theme); this file only
 * knows the names, so a bad value read from disk can never reach the page.
 */

export const ACCENTS = ["teal", "violet", "blue", "green", "amber", "rose", "orange", "cyan"] as const;
export type Accent = (typeof ACCENTS)[number];

export const isAccent = (v: unknown): v is Accent => typeof v === "string" && (ACCENTS as readonly string[]).includes(v);

/** FNV-1a: small, stable across runs and platforms, spreads short ids well. */
function hash(seed: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < seed.length; i++) {
    h ^= seed.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h;
}

/** The accent a server gets until its owner picks one: stable for a given seed (the server's id). */
export const autoAccent = (seed: string): Accent => ACCENTS[hash(seed) % ACCENTS.length];

/** The accent to show: the owner's choice if it is a known one, otherwise the automatic one. */
export const resolveAccent = (seed: string, chosen?: string | null): Accent => (isAccent(chosen) ? chosen : autoAccent(seed));

/** Human names for the picker (colour alone is not a label). */
export const ACCENT_LABEL: Record<Accent, string> = {
  teal: "Teal",
  violet: "Violet",
  blue: "Blue",
  green: "Green",
  amber: "Amber",
  rose: "Rose",
  orange: "Orange",
  cyan: "Cyan",
};
