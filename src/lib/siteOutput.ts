/** Defence in depth for common credentials in tool output. Keep matching line-local. */
export function redactOutput(text: string): string {
  return text
    .replace(/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)/g, "[private key hidden]")
    .replace(/(https?:\/\/)[^/\s@]+@/gi, "$1[hidden]@")
    .replace(/\b(?:gh[pousr]_|github_pat_)[\w-]+/gi, "[token hidden]")
    .replace(/(\b(?:authorization|proxy-authorization|cookie|set-cookie)\s*:[ \t]*)[^\r\n]*/gi, "$1[hidden]")
    .replace(/(\b[\w.-]*(?:secret|password|passwd|token|api[_-]?key|database_url|private_key)[\w.-]*[ \t]*[=:][ \t]*)[^\r\n]*/gi, "$1[hidden]");
}

const stageHeader = /^==> ([a-z_]+)(?:\s|$)/;
export function outputStages(text: string) {
  return [...new Set(text.split("\n").map(line => stageHeader.exec(line)?.[1]).filter((s): s is string => !!s))];
}

export function filterOutput(text: string, query: string, issues: boolean, stage = "") {
  const search = query.trim().toLowerCase();
  if (!search && !issues && !stage) return text;
  if (stage) {
    let selected = false;
    text = text.split("\n").filter(line => {
      const tag = stageHeader.exec(line);
      if (tag) selected = tag[1] === stage;
      const keep = selected;
      if (line.startsWith("Stage " + stage + " finished in ")) selected = false;
      return keep;
    }).join("\n");
  }
  return text.split("\n").filter(line =>
    (!issues || /error|fail|warn|denied|fatal|exception|timeout/i.test(line)) &&
    (!search || line.toLowerCase().includes(search))
  ).join("\n");
}
