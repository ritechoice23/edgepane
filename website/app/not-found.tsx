import type { Metadata } from "next";

export const metadata: Metadata = { title: "Page not found", robots: { index: false } };

export default function NotFound() {
  return (
    <main className="hero" style={{ minHeight: "100vh", display: "grid", placeItems: "center" }}>
      <div className="glow g1" aria-hidden="true" />
      <div className="wrap hero-in">
        <p className="eyebrow mono">404</p>
        <h1>Nothing<br /><span className="grad">here.</span></h1>
        <p className="lead">That page does not exist.</p>
        <div className="cta"><a className="btn btn-lg" href="/">Back to EdgePane</a></div>
      </div>
    </main>
  );
}
