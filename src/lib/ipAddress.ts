// One IP address, written the way the server reads it (Rust's IpAddr): four plain decimal numbers, or IPv6 with an optional
// `::` and an optional IPv4 tail. No netmask, no zone and no spaces. Used where the address becomes an access rule.

/** `1.2.3.4` with each part 0 to 255 and no leading zero. */
export function isIPv4(text: string): boolean {
  const parts = text.split(".");
  return parts.length === 4 && parts.every((p) => /^(0|[1-9]\d{0,2})$/.test(p) && Number(p) <= 255);
}

export function isIPv6(text: string): boolean {
  if (!text.includes(":") || /[^0-9a-fA-F:.]/.test(text)) return false;
  let groups = 8;
  let body = text;
  // an IPv4 tail stands for two groups
  const tail = body.slice(body.lastIndexOf(":") + 1);
  if (tail.includes(".")) {
    if (!isIPv4(tail)) return false;
    body = body.slice(0, body.length - tail.length) + "0:0";
  }
  const halves = body.split("::");
  if (halves.length > 2) return false;
  const count = (half: string) => (half === "" ? [] : half.split(":"));
  const groupsOf = halves.map(count);
  if (groupsOf.flat().some((g) => !/^[0-9a-fA-F]{1,4}$/.test(g))) return false;
  const total = groupsOf.reduce((n, g) => n + g.length, 0);
  return halves.length === 2 ? total <= groups - 1 : total === groups;
}

export const isIp = (text: string): boolean => {
  const t = text.trim();
  return isIPv4(t) || isIPv6(t);
};
