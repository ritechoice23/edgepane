import Image from "next/image";
import { DOWNLOAD_URL, NAV, REPO } from "@/lib/site";

export function Nav() {
  return (
    <header className="header">
      <div className="container header-in">
        <a className="brand" href="/" aria-label="EdgePane home">
          <Image src="/logo.svg" width={24} height={24} alt="" unoptimized />
          EdgePane
        </a>
        <nav className="nav" aria-label="Main">
          {NAV.map((n) => (
            <a key={n.href} href={n.href}>{n.label}</a>
          ))}
        </nav>
        <div className="header-cta">
          <a className="btn btn-sm btn-secondary" href={REPO} target="_blank" rel="noopener">GitHub</a>
          <a className="btn btn-sm btn-primary" href={DOWNLOAD_URL}>Download</a>
        </div>
      </div>
    </header>
  );
}
