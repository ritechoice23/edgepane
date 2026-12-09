// Unix permission helpers for the Files "Permissions" dialog.

export interface PermBits {
  r: boolean;
  w: boolean;
  x: boolean;
}

export interface ModeBits {
  u: PermBits;
  g: PermBits;
  o: PermBits;
  suid: boolean;
  sgid: boolean;
  sticky: boolean;
}

const EMPTY = (): PermBits => ({ r: false, w: false, x: false });

/** "755" / "1777" -> { u, g, o: {r,w,x}, suid, sgid, sticky } */
export function modeToBits(mode: string | number | null | undefined): ModeBits {
  const m = String(mode || "0").padStart(4, "0").slice(-4);
  const [sp, u, g, o] = [...m].map(Number);
  const cls = (n: number): PermBits => ({ r: !!(n & 4), w: !!(n & 2), x: !!(n & 1) });
  return { u: cls(u), g: cls(g), o: cls(o), suid: !!(sp & 4), sgid: !!(sp & 2), sticky: !!(sp & 1) };
}

/** Inverse of modeToBits: three digits, or four when a special bit is set. */
export function bitsToMode(b: ModeBits) {
  const n = (c: PermBits) => (c.r ? 4 : 0) + (c.w ? 2 : 0) + (c.x ? 1 : 0);
  const sp = (b.suid ? 4 : 0) + (b.sgid ? 2 : 0) + (b.sticky ? 1 : 0);
  return `${sp ? sp : ""}${n(b.u)}${n(b.g)}${n(b.o)}`;
}

export const validMode = (s: string) => /^[0-7]{3,4}$/.test(s);

function words(c: PermBits, dir?: boolean) {
  const out = dir
    ? [c.r && "see what is inside", c.w && "add and remove files", c.x && "open it"].filter(Boolean)
    : [c.r && "read it", c.w && "change it", c.x && "run it"].filter(Boolean);
  if (!out.length) return "has no access";
  return "can " + out.join(", ").replace(/, ([^,]*)$/, " and $1");
}

/** Plain-language lines: who can do what. */
export function describeMode(mode: string | number | null | undefined, dir?: boolean): [who: string, what: string][] {
  const b = modeToBits(mode);
  return [
    ["Owner", words(b.u, dir)],
    ["Group", words(b.g, dir)],
    ["Everyone else", words(b.o, dir)],
  ];
}

export const isWorldWritable = (mode: string | number | null | undefined) => modeToBits(mode).o.w;

/** Quick choices; directories need the execute bit to be opened. */
export interface PermPreset {
  id: string;
  label: string;
  hint: string;
  /** mode for files */
  file: string;
  /** mode for folders */
  dir: string;
}

export const PRESETS: PermPreset[] = [
  { id: "private", label: "Private", hint: "Only the owner", file: "600", dir: "700" },
  { id: "shared", label: "Shared (read)", hint: "Others can read", file: "644", dir: "755" },
  { id: "team", label: "Team (edit)", hint: "Group can edit", file: "664", dir: "775" },
  { id: "open", label: "Open to all", hint: "Anyone can edit", file: "666", dir: "777" },
];

export { EMPTY };
