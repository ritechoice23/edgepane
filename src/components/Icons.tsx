import type { ReactNode } from "react";
import type { SimpleIcon } from "simple-icons";
import {
  siNginx, siApache, siCaddy, siHaproxy, siLetsencrypt, siPhp, siComposer, siNodedotjs, siPython, siPypi, siGo, siRust, siOpenjdk,
  siRuby, siMariadb, siPostgresql, siRedis, siSqlite, siDocker, siGit, siAnsible, siCurl, siGnubash, siVim, siNeovim, siTmux,
  siMysql, siMongodb, siLaravel, siWordpress, siUbuntu, siLinux, siFfmpeg, siWireguard, siZsh, siNpm,
} from "simple-icons";

// Official brand marks (bundled from simple-icons, so they work offline on the desktop).
const BRAND: Record<string, SimpleIcon> = {
  nginx: siNginx, apache: siApache, caddy: siCaddy, haproxy: siHaproxy, certbot: siLetsencrypt, php: siPhp, composer: siComposer,
  nodejs: siNodedotjs, python3: siPython, pip: siPypi, golang: siGo, rust: siRust, java: siOpenjdk, ruby: siRuby, mariadb: siMariadb,
  postgresql: siPostgresql, redis: siRedis, sqlite: siSqlite, docker: siDocker, git: siGit, ansible: siAnsible, curl: siCurl,
  vim: siVim, neovim: siNeovim, tmux: siTmux, mysql: siMysql, mongodb: siMongodb, laravel: siLaravel, wordpress: siWordpress,
  ubuntu: siUbuntu, linux: siLinux, bash: siGnubash, ffmpeg: siFfmpeg, wireguard: siWireguard, zsh: siZsh, npm: siNpm,
  "mariadb-client": siMariadb, "mysql-client": siMysql, "postgresql-client": siPostgresql, "certbot-nginx": siLetsencrypt, "certbot-apache": siLetsencrypt,
};
const brandOf = (id: string): SimpleIcon | null => BRAND[id] || (id.startsWith("php-") ? siPhp : null);

/** [stroke path, [light hue, dark hue]] */
type Glyph = [string, [string, string]];

const CAT: Record<string, Glyph> = {
  Tools: ["M14.7 6.3a4 4 0 0 0-5 5L3 18l3 3 6.7-6.7a4 4 0 0 0 5-5l-2.5 2.5-2-.5-.5-2z", ["#94a3b8", "#475569"]],
  Security: ["M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z", ["#f472b6", "#be185d"]],
  DevOps: ["M4 7h16M4 12h16M4 17h16M8 5v4M16 10v4M10 15v4", ["#818cf8", "#4f46e5"]],
  Languages: ["M8 6l-5 6 5 6M16 6l5 6-5 6", ["#38bdf8", "#0369a1"]],
  Databases: ["M4 7c0-2 3-3 8-3s8 1 8 3-3 3-8 3-8-1-8-3zM4 7v10c0 2 3 3 8 3s8-1 8-3V7M4 12c0 2 3 3 8 3s8-1 8-3", ["#f59e0b", "#b45309"]],
  Web: ["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c2.5 2.6 3.7 5.6 3.7 9s-1.2 6.4-3.7 9c-2.5-2.6-3.7-5.6-3.7-9S9.5 5.6 12 3z", ["#2dd4bf", "#0e8f87"]],
};

const lum = (hex: string) => {
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

// Tinted tile + glyph for things without a brand mark: [stroke path(s), hue pair]
const PLAIN: Record<string, Glyph> & { _: Glyph } = {
  supervisor: ["M4 7h16M4 12h16M4 17h16M8 5v4M16 10v4M10 15v4", ["#818cf8", "#4f46e5"]],
  btop: ["M3 18l5-6 4 3 5-8 4 5", ["#34d399", "#0d9488"]],
  htop: ["M3 18l5-6 4 3 5-8 4 5", ["#34d399", "#0d9488"]],
  wget: ["M12 4v11m0 0l-4-4m4 4l4-4M5 20h14", ["#60a5fa", "#2563eb"]],
  jq: ["M8 4c-2 0-3 1-3 3v2c0 1-1 3-2 3 1 0 2 2 2 3v2c0 2 1 3 3 3M16 4c2 0 3 1 3 3v2c0 1 1 3 2 3-1 0-2 2-2 3v2c0 2-1 3-3 3", ["#a78bfa", "#7c3aed"]],
  rsync: ["M4 9a8 8 0 0 1 14-3l2 2M20 15a8 8 0 0 1-14 3l-2-2M20 4v4h-4M4 20v-4h4", ["#38bdf8", "#0369a1"]],
  ncdu: ["M12 3a9 9 0 1 0 9 9h-9z", ["#fbbf24", "#d97706"]],
  unzip: ["M5 8l7-4 7 4v8l-7 4-7-4zM12 4v16M8 6v2M8 11v2", ["#fb923c", "#ea580c"]],
  memcached: ["M4 7c0-2 3-3 8-3s8 1 8 3-3 3-8 3-8-1-8-3zM4 7v10c0 2 3 3 8 3s8-1 8-3V7", ["#f472b6", "#be185d"]],
  ufw: ["M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z", ["#f472b6", "#be185d"]],
  fail2ban: ["M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6zM9 9l6 6M15 9l-6 6", ["#f87171", "#b91c1c"]],
  cron: ["M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 8v4l3 2", ["#fb923c", "#c2410c"]],
  _: ["M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5L12 12l8-4.5M12 12v9", ["#94a3b8", "#475569"]],
};

interface TileProps {
  size: number;
  bg: string;
  children?: ReactNode;
  round?: number;
}

function Tile({ size, bg, children, round = 0.23 }: TileProps) {
  return (
    <div className="brand-tile" style={{ width: size, height: size, borderRadius: size * round, background: bg }}>
      {children}
    </div>
  );
}

/** App-store style icon: official brand mark when one exists, otherwise a drawn glyph. */
export interface BrandIconProps {
  /** app id from the catalog (nginx, php-8.3, ...); unknown ids get a generic glyph */
  id: string;
  size?: number;
  /** catalog category, used for the glyph when there is no brand mark */
  cat?: string;
}

export function BrandIcon({ id, size = 48, cat }: BrandIconProps) {
  const b = brandOf(id);
  if (b) {
    const light = lum(b.hex) > 0.72;
    return (
      <Tile size={size} bg={`linear-gradient(150deg, #${b.hex}, #${b.hex}d0)`}>
        <svg viewBox="0 0 24 24" width={size * 0.58} height={size * 0.58} fill={light ? "#1a1a1a" : "#fff"} aria-label={b.title}>
          <path d={b.path} />
        </svg>
      </Tile>
    );
  }
  const [d, [c1, c2]] = PLAIN[id] || CAT[cat ?? ""] || PLAIN._;
  return (
    <Tile size={size} bg={`linear-gradient(150deg, ${c1}, ${c2})`}>
      <svg viewBox="0 0 24 24" width={size * 0.55} height={size * 0.55} fill="none" stroke="#fff" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d={d} />
      </svg>
    </Tile>
  );
}

// System app glyphs (24x24, stroke).
const UI = {
  files: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  terminal: "M4 6l5 5-5 5M12 18h8",
  services: "M5 4h14a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM5 14h14a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1zM7.5 7h.01M7.5 17h.01M12 7h5M12 17h5",
  software: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5L12 12l8-4.5M12 12v9",
  monitor: "M3 12h4l2.5-6 4 12 2.5-6H21",
  editor: "M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5M9 13h6M9 17h6",
  websites: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c2.5 2.6 3.7 5.6 3.7 9s-1.2 6.4-3.7 9c-2.5-2.6-3.7-5.6-3.7-9S9.5 5.6 12 3z",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 4v6M9 14v6",
  home: "M4 11l8-7 8 7M6 10v10h4v-6h4v6h4V10",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  lock: "M7 11V8a5 5 0 0 1 10 0v3M6 11h12a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z",
  plus: "M12 5v14M5 12h14",
  chevronDown: "M6 9l6 6 6-6",
  chevronRight: "M9 6l6 6-6 6",
  git: "M6 4v10a4 4 0 0 0 4 4h4M6 4a2 2 0 1 0 0 .01M18 18a2 2 0 1 0 0 .01M6 8h6a4 4 0 0 1 4 4v2",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM21 21l-5-5",
  config: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 13a7.6 7.6 0 0 0 0-2l2-1.5-2-3.4-2.3.9a7.6 7.6 0 0 0-1.7-1L15 3.5h-4l-.4 2.5a7.6 7.6 0 0 0-1.7 1L6.6 6.1l-2 3.4 2 1.5a7.6 7.6 0 0 0 0 2l-2 1.5 2 3.4 2.3-.9a7.6 7.6 0 0 0 1.7 1l.4 2.5h4l.4-2.5a7.6 7.6 0 0 0 1.7-1l2.3.9 2-3.4z",
  php: "M4 12c0-3 3.5-5 8-5s8 2 8 5-3.5 5-8 5-8-2-8-5zM8 14l1-4h2c1 0 1.5.5 1.2 1.3S11.5 12 10.5 12",
  keyboard: "M3 7h18v10H3zM7 11h.01M11 11h.01M15 11h.01M7 14h10",
  clock: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 8v4l3 2",
  update: "M20 12a8 8 0 0 1-14 5.3M4 12a8 8 0 0 1 14-5.3M18 3v4h-4M6 21v-4h4",
  trash: "M5 7h14M10 11v6M14 11v6M6 7l1 12a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1l1-12M9 7V4h6v3",
  external: "M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5",
  doc: "M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5",
  shield: "M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z",
  edit: "M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4",
  firewall: "M4 5h16v14H4zM4 9.7h16M4 14.3h16M9 5v4.7M15 9.7v4.6M9 14.3V19",
  users: "M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM2.5 20c0-3.6 2.9-6 6.5-6s6.5 2.4 6.5 6M16 4.3a3.5 3.5 0 0 1 0 6.4M18 14.4c2.2.7 3.5 2.6 3.5 5.6",
  overview: "M4 13h4v7H4zM10 4h4v16h-4zM16 9h4v11h-4z",
  history: "M12 4a8 8 0 1 1-7.5 5.2M4 4v5h5M12 8v4l3 2",
  logs: "M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5M9 13h6M9 17h6",
  back: "M15 5l-7 7 7 7",
  arrow: "M5 12h14M13 6l6 6-6 6",
  palette: "M12 3a9 9 0 1 0 0 18c1.4 0 2-.9 2-1.8 0-1.4-1.3-1.7-1.3-3 0-1 .8-1.7 1.9-1.7H17a4 4 0 0 0 4-4c0-4.3-4-7.5-9-7.5zM7.5 11h.01M10 7.5h.01M14.5 7.5h.01",
  bell: "M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15zM10 20a2 2 0 0 0 4 0",
  agent: "M12 3v3M7 8h10a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM9.5 13h.01M14.5 13h.01M9 17h6",
  db: "M4 7c0-2 3-3 8-3s8 1 8 3-3 3-8 3-8-1-8-3zM4 7v10c0 2 3 3 8 3s8-1 8-3V7M4 12c0 2 3 3 8 3s8-1 8-3",
  check: "M5 12.500l4.500 4.500L19 7.500",
  refresh: "M20 11a8 8 0 0 0-14.3-4M4 5v4h4M4 13a8 8 0 0 0 14.3 4M20 19v-4h-4",
  eye: "M2 12s3.6-6.5 10-6.5S22 12 22 12s-3.6 6.5-10 6.5S2 12 2 12zM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
  eyeOff: "M3 3l18 18M10.6 6a9.6 9.6 0 0 1 1.4-.1C18.400 5.900 22 12 22 12a17 17 0 0 1-3.200 3.800M6.600 6.700A17 17 0 0 0 2 12s3.600 6.500 10 6.500c1.500 0 2.800-.3 4-.9M9.900 9.900a2.500 2.500 0 0 0 3.200 3.200",
  folderPlus: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10.500v5M9.500 13h5",
  upload: "M12 16V4m0 0L7.500 8.500M12 4l4.500 4.500M5 20h14",
  play: "M7 4.500v15l12-7.500z",
  stop: "M6 6h12v12H6z",
  pause: "M8 5v14M16 5v14",
  list: "M5 7h14M5 12h14M5 17h14",
  close: "M6 6l12 12M18 6L6 18",
  chevronLeft: "M15 5l-7 7 7 7",
  chevronUp: "M6 15l6-6 6 6",
  arrowUp: "M12 19V5M6 11l6-6 6 6",
  filter: "M4 5h16l-6 7.500V19l-4-2v-4.500z",
  key: "M14.500 9.500a4 4 0 1 0-2.800 3.800L14 15.500h2v2h2v2h2.500v-3L13.300 9.300M8.500 9h.01",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2.500v2M12 19.500v2M2.500 12h2M19.500 12h2M5.300 5.300l1.400 1.400M17.300 17.300l1.400 1.400M5.300 18.700l1.400-1.400M17.300 6.700l1.400-1.400",
  moon: "M20 14.500A8 8 0 0 1 9.500 4 8 8 0 1 0 20 14.500z",
  power: "M12 3v8M6.700 6.500a8 8 0 1 0 10.600 0",
  windows: "M3 5h8v6H3zM13 5h8v6h-8zM3 13h18v6H3z",
  sort: "M7 10l5-5 5 5M7 14l5 5 5-5",
};

export type UiIconName = keyof typeof UI;

export interface UiIconProps {
  name: UiIconName;
  size?: number;
  stroke?: number;
  className?: string;
}

export function UiIcon({ name, size = 16, stroke = 1.7, className = "" }: UiIconProps) {
  return (
    <svg className={className} width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={stroke} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={UI[name] || UI.doc} />
    </svg>
  );
}

// ---- Files app: sidebar places and file-type icons (colored line icons) ----
const FS: Record<string, [string, string]> & { file: [string, string] } = {
  home: ["M4 11l8-7 8 7M6 10v10h4v-6h4v6h4V10", "#3b9cff"],
  computer: ["M4 5h16v10H4zM9 19h6M12 15v4", "#8b95a7"],
  etc: ["M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 13a7.6 7.6 0 0 0 0-2l2-1.5-2-3.4-2.3.9a7.6 7.6 0 0 0-1.7-1L15 3.5h-4l-.4 2.5a7.6 7.6 0 0 0-1.7 1L6.6 6.1l-2 3.4 2 1.5a7.6 7.6 0 0 0 0 2l-2 1.5 2 3.4 2.3-.9a7.6 7.6 0 0 0 1.7 1l.4 2.5h4l.4-2.5a7.6 7.6 0 0 0 1.7-1l2.3.9 2-3.4z", "#8b95a7"],
  logs: ["M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5M9 13h6M9 17h6", "#f59e0b"],
  web: ["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c2.5 2.6 3.7 5.6 3.7 9s-1.2 6.4-3.7 9c-2.5-2.6-3.7-5.6-3.7-9S9.5 5.6 12 3z", "#14b8a6"],
  opt: ["M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5L12 12l8-4.5M12 12v9", "#a78bfa"],
  tmp: ["M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 8v4l3 2", "#94a3b8"],
  folder: ["M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z", "#3b9cff"],
  file: ["M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5", "#94a3b8"],
  image: ["M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M9 9.5h.01", "#ec4899"],
  archive: ["M5 4h14v4H5zM6 8v11a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V8M10 12h4", "#f59e0b"],
  code: ["M8 7l-5 5 5 5M16 7l5 5-5 5M14 4l-4 16", "#22c55e"],
  config: ["M4 7h9M17 7h3M4 17h3M11 17h9M15 4v6M9 14v6", "#a78bfa"],
  log: ["M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5M9 13h6M9 17h4", "#f59e0b"],
  pdf: ["M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5M9 14h6M9 17h6", "#ef4444"],
  text: ["M5 5h14M5 10h14M5 15h14M5 20h9", "#60a5fa"],
  link: ["M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1", "#38bdf8"],
};

export type FsIconKind = keyof typeof FS;

export interface FsIconProps {
  kind: FsIconKind;
  size?: number;
}

export function FsIcon({ kind, size = 16 }: FsIconProps) {
  const [d, color] = FS[kind] || FS.file;
  return (
    <svg className="fs-ico" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={d} fill={kind === "folder" ? color + "33" : "none"} />
    </svg>
  );
}
