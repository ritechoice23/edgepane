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
    <footer className="footer">
      <div className="container footer-in">
        <p>MIT licensed. Built by <a href={AUTHOR_URL} target="_blank" rel="noopener">{AUTHOR}</a>.</p>
        <nav aria-label="Footer">
          <a href="/blog">Blog</a>
          {LINKS.map(([label, href]) => (
            <a key={label} href={href} target="_blank" rel="noopener">{label}</a>
          ))}
        </nav>
      </div>
    </footer>
  );
}
