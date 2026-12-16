import Image from "next/image";
import Link from "next/link";
import type { Post } from "@/lib/blog";

export function Byline({ post }: { post: Post }) {
  return (
    <div className="byline">
      <time dateTime={post.published}>
        {new Date(post.published).toLocaleDateString("en-GB", { dateStyle: "medium", timeZone: "UTC" })}
      </time>{" "}
      · {post.minutes} min read
    </div>
  );
}

export function Cover({ post, priority }: { post: Post; priority?: boolean }) {
  return (
    <Image
      className="cover"
      src={post.cover}
      width={1200}
      height={630}
      alt={post.alt}
      priority={priority}
      sizes="(max-width: 880px) 100vw, 480px"
      unoptimized={post.cover.endsWith(".png")}
    />
  );
}

export function Stories({ items }: { items: Post[] }) {
  if (!items.length) return null;
  return (
    <div className="stories">
      {items.map((post) => (
        <Link key={post.slug} href={post.href}>
          <Cover post={post} />
          <span className="kicker">{post.category}</span>
          <h2>{post.title}</h2>
          <Byline post={post} />
        </Link>
      ))}
    </div>
  );
}
