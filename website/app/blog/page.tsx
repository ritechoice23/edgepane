import Link from "next/link";
import { posts } from "@/lib/blog";
import { abs, SITE_NAME } from "@/lib/site";
import { Byline, Cover, Stories } from "./Stories";

const title = "Blog";
const description = `Guides and release notes for managing Linux servers from a desktop, from the team behind ${SITE_NAME}.`;
export const metadata = {
  title,
  description,
  alternates: { canonical: abs("/blog"), types: { "application/rss+xml": abs("/blog/feed.xml") } },
  openGraph: { title: `${title} | ${SITE_NAME}`, description, url: abs("/blog"), images: [abs("/opengraph-image.jpg")] },
  twitter: { card: "summary_large_image", title: `${title} | ${SITE_NAME}`, description },
} as const;

export default function Blog() {
  const all = posts();
  const lead = all.find((p) => p.featured) ?? all[0];
  return (
    <>
      <div className="mast">
        <h1>Blog</h1>
        <a href={abs("/blog/feed.xml")}>RSS ↗</a>
      </div>
      {lead && (
        <Link className="lead-post" href={lead.href}>
          <Cover post={lead} priority />
          <div>
            <span className="kicker">Featured / {lead.category}</span>
            <h2>{lead.title}</h2>
            <p>{lead.description}</p>
            <Byline post={lead} />
          </div>
        </Link>
      )}
      <Stories items={all.filter((p) => p !== lead)} />
    </>
  );
}
