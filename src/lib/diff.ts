// Line diff for comparing two versions of a config file. Common head/tail are trimmed first, so the
// quadratic part only runs on the lines that actually differ; huge edits fall back to remove+add.

const LIMIT = 4_000_000;

/** One output line: unchanged (" "), added ("+") or removed ("-"). */
export interface DiffLine {
  t: " " | "+" | "-";
  s: string;
}

/** A run of unchanged lines hidden by `withContext`; `n` is how many. */
export interface DiffGap {
  t: "…";
  s: string;
  n: number;
}

export function diffLines(a: string, b: string): DiffLine[] {
  const x = a.split("\n"), y = b.split("\n");
  let head = 0;
  while (head < x.length && head < y.length && x[head] === y[head]) head++;
  let tail = 0;
  while (tail < x.length - head && tail < y.length - head && x[x.length - 1 - tail] === y[y.length - 1 - tail]) tail++;
  const mx = x.slice(head, x.length - tail), my = y.slice(head, y.length - tail);
  const out: DiffLine[] = x.slice(0, head).map((s) => ({ t: " ", s }));

  if (mx.length * my.length > LIMIT) {
    mx.forEach((s) => out.push({ t: "-", s }));
    my.forEach((s) => out.push({ t: "+", s }));
  } else {
    const n = mx.length, m = my.length;
    const w = m + 1;
    const dp = new Uint32Array((n + 1) * w);
    for (let i = n - 1; i >= 0; i--)
      for (let j = m - 1; j >= 0; j--) dp[i * w + j] = mx[i] === my[j] ? dp[(i + 1) * w + j + 1] + 1 : Math.max(dp[(i + 1) * w + j], dp[i * w + j + 1]);
    let i = 0, j = 0;
    while (i < n && j < m) {
      if (mx[i] === my[j]) out.push({ t: " ", s: mx[i++] }), j++;
      else if (dp[(i + 1) * w + j] >= dp[i * w + j + 1]) out.push({ t: "-", s: mx[i++] });
      else out.push({ t: "+", s: my[j++] });
    }
    while (i < n) out.push({ t: "-", s: mx[i++] });
    while (j < m) out.push({ t: "+", s: my[j++] });
  }
  x.slice(x.length - tail).forEach((s) => out.push({ t: " ", s }));
  return out;
}

export const diffStats = (d: DiffLine[]) => ({ added: d.filter((l) => l.t === "+").length, removed: d.filter((l) => l.t === "-").length });

/** Hide long unchanged runs, keeping `ctx` lines around each change. Hidden runs become {t:"…", n}. */
export function withContext(d: DiffLine[], ctx = 3): (DiffLine | DiffGap)[] {
  const keep: boolean[] = new Array(d.length).fill(false);
  d.forEach((l, i) => {
    if (l.t !== " ") for (let k = Math.max(0, i - ctx); k <= Math.min(d.length - 1, i + ctx); k++) keep[k] = true;
  });
  const out: (DiffLine | DiffGap)[] = [];
  for (let i = 0; i < d.length; ) {
    if (keep[i]) out.push(d[i++]);
    else {
      let j = i;
      while (j < d.length && !keep[j]) j++;
      out.push({ t: "…", s: "", n: j - i });
      i = j;
    }
  }
  return out;
}
