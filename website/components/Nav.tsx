"use client";

import Image from "next/image";
import { useEffect, useState } from "react";
import { NAV, REPO } from "@/lib/site";

export function Nav() {
  const [stuck, setStuck] = useState(false);
  useEffect(() => {
    const on = () => setStuck(window.scrollY > 12);
    on();
    window.addEventListener("scroll", on, { passive: true });
    return () => window.removeEventListener("scroll", on);
  }, []);

  return (
    <header className={`nav${stuck ? " stuck" : ""}`}>
      <div className="wrap nav-in">
        <a className="brand" href="/" aria-label="EdgePane home">
          <Image src="/logo.svg" width={28} height={28} alt="" unoptimized />
          <span>EdgePane</span>
        </a>
        <nav className="links" aria-label="Main">
          {NAV.map((n) => (
            <a key={n.href} href={n.href}>{n.label}</a>
          ))}
        </nav>
        <div className="nav-cta">
          <a className="gh" href={REPO} target="_blank" rel="noopener" aria-label="EdgePane on GitHub">
            <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true"><path fill="currentColor" d="M8 0a8 8 0 0 0-2.53 15.59c.4.07.55-.17.55-.38v-1.33c-2.23.48-2.7-1.07-2.7-1.07-.36-.93-.89-1.17-.89-1.17-.73-.5.05-.49.05-.49.8.06 1.23.83 1.23.83.72 1.22 1.88.87 2.34.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.28.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48v2.2c0 .21.15.46.55.38A8 8 0 0 0 8 0Z" /></svg>
          </a>
          <a className="btn btn-sm" href="#download">Download</a>
        </div>
      </div>
    </header>
  );
}
