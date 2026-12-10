import type { Metadata } from "next";

export const metadata: Metadata = { title: "Page not found", robots: { index: false } };

export default function NotFound() {
  return (
    <main className="container nf">
      <h1>Page not found.</h1>
      <p className="meta">That page does not exist.</p>
      <div><a className="btn btn-primary" href="/">Back to EdgePane</a></div>
    </main>
  );
}
