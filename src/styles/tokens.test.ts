// Run: node src/styles/tokens.test.ts
// The design system's guard rails: both themes define the same tokens, every
// text/surface pair is readable, every server accent is visible on every
// surface it can sit on, and component CSS reaches for tokens instead of raw values.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { ACCENTS } from "../lib/accent.ts";

const dir = new URL(".", import.meta.url);
const tokensCss = readFileSync(new URL("tokens.css", dir), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

/** The declarations of every block whose selector list is exactly `only`, or (without it) contains `selector`. */
function block(css: string, selector: string, only = false): Record<string, string> {
  const re = /([^{}]+)\{([^{}]*)\}/g;
  const out: Record<string, string> = {};
  let found = false;
  for (let m = re.exec(css); m; m = re.exec(css)) {
    const sels = m[1].split(",").map((x) => x.trim());
    if (only ? sels.length !== 1 || sels[0] !== selector : !sels.includes(selector)) continue;
    found = true;
    for (const d of m[2].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out[d[1]] = d[2].trim();
  }
  assert.ok(found, `no block for ${selector}`);
  return out;
}

// Theme-free scales live in a plain :root block and apply to both themes; a theme block may override them.
const scales = block(tokensCss, ":root", true);
const dark = { ...scales, ...block(tokensCss, '[data-theme="dark"]') };
const light = { ...scales, ...block(tokensCss, '[data-theme="light"]') };

// ---- parity: a token one theme defines, the other defines too ----
for (const k of Object.keys(dark)) assert.ok(k in light, `${k} is defined in dark but not in light`);
for (const k of Object.keys(light)) assert.ok(k in dark, `${k} is defined in light but not in dark`);

// ---- colour maths ----
const hex = (v: string): [number, number, number] | null => {
  const m = /^#([0-9a-f]{6})$/i.exec(v);
  return m ? [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) as [number, number, number] : null;
};
const lum = ([r, g, b]: [number, number, number]) => {
  const f = (c: number) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
};
const ratio = (a: string, b: string) => {
  const x = hex(a);
  const y = hex(b);
  assert.ok(x && y, `not a #rrggbb colour: ${a} / ${b}`);
  const [hi, lo] = [lum(x), lum(y)].sort((p, q) => q - p);
  return (hi + 0.05) / (lo + 0.05);
};

const themes = { dark, light };
for (const [name, t] of Object.entries(themes)) {
  const check = (fg: string, bg: string, min: number, why: string) => {
    const r = ratio(t[fg], t[bg]);
    assert.ok(r >= min, `${name}: ${fg} on ${bg} is ${r.toFixed(2)}:1, needs ${min}:1 (${why})`);
  };

  // text on the surfaces it is set on
  for (const bg of ["--surface", "--surface-2", "--bg", "--fleet-card"]) {
    check("--text", bg, 7, "body text");
    check("--text-2", bg, 4.5, "secondary text");
  }
  check("--text-3", "--surface", 3, "tertiary text is metadata only; never the only carrier of meaning");
  check("--text-3", "--fleet-card", 3, "server card metadata");
  check("--bar-fg", "--chrome", 7, "toolbar text and icons");

  // brand accent: button labels and selected rows
  check("--accent-fg", "--accent", 4.5, "label on a primary button");
  check("--accent", "--surface", 3, "accent as a control edge or link");

  // status colours as text on surfaces, and the text that sits on a solid status fill
  for (const c of ["--ok", "--warn", "--bad"]) {
    check(c, "--surface", 4.5, "status text");
    check(`${c}-fg`, c, 4.5, "label on a solid status fill (danger button, close hover, count badge)");
  }
  check("--accent-text", "--surface", 4.5, "links and accent-coloured text");
  for (const bg of ["--surface", "--surface-2", "--bg", "--fleet-card"]) check("--ctl-edge", bg, 3, "the outline of an unchecked checkbox or radio");
  check("--agent", "--surface", 4.5, "the AI agent tag");

  // server accents: visible as a line on every surface; legible text sits on them
  for (const a of ACCENTS) {
    check(`--ac-${a}`, "--chrome", 3, `${a} on the server switcher`);
    check(`--ac-${a}`, "--surface-2", 3, `${a} on the dock`);
    check(`--ac-${a}`, "--fleet-card", 3, `${a} on Home and sign-in cards`);
    const r = ratio(t["--ac-fg"], t[`--ac-${a}`]);
    assert.ok(r >= 4.5, `${name}: --ac-fg on --ac-${a} is ${r.toFixed(2)}:1, needs 4.5:1 (selected icon label)`);
  }
}

// ---- every accent name has a rule, and every rule has a name ----
const named = [...tokensCss.matchAll(/\[data-accent="(\w+)"\]\s*\{/g)].map((m) => m[1]).sort();
assert.deepEqual(named, [...ACCENTS].sort(), "ACCENTS in lib/accent.ts and the [data-accent] rules in tokens.css must list the same colours");

// ---- component CSS uses tokens ----
// Raw colours belong in tokens.css. The files below predate the rule and are held at their current count:
// the number may go down, never up. Every new stylesheet starts at zero.
const ratchet: Record<string, number> = {
  "apps.css": 0, "base.css": 0, "database.css": 0, "deploys.css": 0, "glass.css": 0, "home.css": 0, "identity.css": 0,
  "monitor.css": 0, "observe.css": 0, "os.css": 0, "polish.css": 0, "security.css": 0, "update.css": 0,
};
const rawColour = /#[0-9a-fA-F]{3,8}\b|rgba?\(/g;
for (const f of readdirSync(dir).filter((x) => x.endsWith(".css") && x !== "tokens.css")) {
  const css = readFileSync(new URL(f, dir), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const n = (css.match(rawColour) || []).length;
  assert.ok(f in ratchet, `${f} is new: add it to the ratchet in tokens.test.ts (start at 0)`);
  assert.ok(n <= ratchet[f], `${f} has ${n} raw colours (limit ${ratchet[f]}). Use a token from tokens.css, or add one there.`);
}

console.log("tokens ok");
