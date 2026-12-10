import Image from "next/image";
import { AUTHOR, AUTHOR_URL, REPO } from "@/lib/site";

const LINKS = [
  ["GitHub", REPO],
  ["Changelog", `${REPO}/blob/main/CHANGELOG.md`],
  ["Docs", `${REPO}/blob/main/docs/getting-started.md`],
  ["Report an issue", `${REPO}/issues`],
  ["Security", `${REPO}/blob/main/SECURITY.md`],
] as const;

export function Footer() {
  return (
    <footer className="foot">
      <div className="wrap foot-in">
        <div className="brand">
          <Image src="/logo.svg" width={24} height={24} alt="" unoptimized />
          <span>EdgePane</span>
        </div>
        <p className="muted">Server management for you and your AI agent.</p>
        <nav aria-label="Footer">
          {LINKS.map(([label, href]) => (
            <a key={label} href={href} target="_blank" rel="noopener">{label}</a>
          ))}
        </nav>
        <p className="muted mono small">
          MIT licensed · Built by <a href={AUTHOR_URL} target="_blank" rel="noopener">{AUTHOR}</a>
        </p>
      </div>
    </footer>
  );
}
