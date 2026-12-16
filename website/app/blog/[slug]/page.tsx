import Link from "next/link";
import { notFound } from "next/navigation";
import { posts, renderArticle } from "@/lib/blog";
import { abs, AUTHOR, SITE_NAME } from "@/lib/site";
import { JsonLd } from "@/components/JsonLd";
import { Byline, Cover, Stories } from "../Stories";

export const generateStaticParams = () => posts().map(({ slug }) => ({ slug }));
export const dynamicParams = false;
type Props = { params: Promise<{ slug: string }> };

export async function generateMetadata({ params }: Props) {
  const { slug } = await params;
  const p = posts().find((item) => item.slug === slug) ?? notFound();
  const shared = {
    title: p.seoTitle,
    description: p.seoDescription,
    images: [{ url: abs(p.cover), alt: p.alt, width: 1200, height: 630 }],
  };
  return {
    ...shared,
    alternates: { canonical: p.url },
    authors: [{ name: p.author }],
    openGraph: { ...shared, type: "article", url: p.url, publishedTime: p.published, modifiedTime: p.updated },
    twitter: { ...shared, card: "summary_large_image" },
  };
}

export default async function Article({ params }: Props) {
  const { slug } = await params;
  const all = posts();
  const p = all.find((item) => item.slug === slug) ?? notFound();
  const { headings, html } = renderArticle(p.body);
  const related = all
    .filter((item) => item !== p)
    .sort((a, b) => Number(b.category === p.category) - Number(a.category === p.category))
    .slice(0, 3);
  return (
    <>
      <JsonLd
        data={{
          "@context": "https://schema.org",
          "@type": "BlogPosting",
          headline: p.title,
          description: p.description,
          image: abs(p.cover),
          datePublished: p.published,
          dateModified: p.updated,
          author: { "@type": p.author === SITE_NAME ? "Organization" : "Person", name: p.author === SITE_NAME ? AUTHOR : p.author },
          mainEntityOfPage: p.url,
        }}
      />
      <article>
        <header className="opening">
          <Link href="/blog" className="kicker">← Blog / {p.category}</Link>
          <h1>{p.title}</h1>
          <p>{p.description}</p>
          <div>{p.author} · <Byline post={p} /></div>
        </header>
        <Cover post={p} priority />
        <div className="reading">
          <aside>
            <span className="kicker">In this article</span>
            {headings.map((h, i) => (
              <a key={i} href={"#part-" + (i + 1)}>{h}</a>
            ))}
          </aside>
          <div>
            <div className="prose" dangerouslySetInnerHTML={{ __html: html }} />
            <div className="try">
              <h2>Try EdgePane</h2>
              <p>Manage your Linux servers from a desktop app on Windows, macOS or Linux. Free and open source.</p>
              <Link className="btn btn-primary" href="/#download">Choose your download</Link>
            </div>
          </div>
        </div>
      </article>
      <h2 className="more-h">Keep reading</h2>
      <Stories items={related} />
    </>
  );
}
