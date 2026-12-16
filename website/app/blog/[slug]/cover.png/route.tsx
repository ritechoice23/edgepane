import { ImageResponse } from "next/og";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { posts } from "@/lib/blog";
import { SITE_URL } from "@/lib/site";

export const dynamic = "force-static";
export const generateStaticParams = () => posts().map(({ slug }) => ({ slug }));

const fonts = path.join(process.cwd(), "node_modules/geist/dist/fonts");
const logo =
  "data:image/svg+xml;base64," +
  Buffer.from(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><defs><linearGradient id="d" x1="30" y1="29" x2="100" y2="99" gradientUnits="userSpaceOnUse"><stop stop-color="#8170FF"/><stop offset="1" stop-color="#C577FF"/></linearGradient></defs><rect x="4" y="4" width="120" height="120" rx="26" fill="#000"/><path fill="url(#d)" d="M28 34a5 5 0 0 1 5-5h62a5 5 0 0 1 5 5v60a5 5 0 0 1-5 5H80V86h7V42H41v44h7v13H33a5 5 0 0 1-5-5z"/><path d="m54 53 16 11-16 11" fill="none" stroke="#E8D5FF" stroke-width="9" stroke-linecap="square" stroke-linejoin="round"/></svg>`,
  ).toString("base64");

export async function GET(_request: Request, { params }: { params: Promise<{ slug: string }> }) {
  const { slug } = await params;
  const post = posts().find((p) => p.slug === slug);
  if (!post) return new Response("Not found", { status: 404 });

  const [semibold, mono] = await Promise.all([
    readFile(path.join(fonts, "geist-sans/Geist-SemiBold.ttf")),
    readFile(path.join(fonts, "geist-mono/GeistMono-Regular.ttf")),
  ]);
  const size = post.title.length > 75 ? 54 : post.title.length > 45 ? 64 : 76;

  return new ImageResponse(
    (
      <div
        style={{
          width: "100%",
          height: "100%",
          display: "flex",
          flexDirection: "column",
          justifyContent: "space-between",
          padding: 72,
          background: "#000",
          backgroundImage:
            "radial-gradient(circle at 92% 0%, rgba(129,112,255,0.32), rgba(0,0,0,0) 55%)",
          color: "#ededed",
          fontFamily: "Geist",
        }}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 16, fontSize: 30 }}>
            {/* eslint-disable-next-line @next/next/no-img-element */}
            <img src={logo} width={48} height={48} alt="" />
            EdgePane
          </div>
          <div
            style={{
              display: "flex",
              fontFamily: "GeistMono",
              fontSize: 22,
              textTransform: "uppercase",
              letterSpacing: 2,
              color: "#a99cff",
              border: "1px solid #2e2e2e",
              borderRadius: 999,
              padding: "8px 20px",
            }}
          >
            {post.category}
          </div>
        </div>
        <div
          style={{
            display: "flex",
            fontSize: size,
            lineHeight: 1.08,
            letterSpacing: -2.5,
            maxWidth: 1000,
          }}
        >
          {post.title}
        </div>
        <div
          style={{
            display: "flex",
            fontFamily: "GeistMono",
            fontSize: 22,
            color: "#707070",
          }}
        >
          {SITE_URL.replace(/^https?:\/\//, "")}/blog
        </div>
      </div>
    ),
    {
      width: 1200,
      height: 630,
      fonts: [
        { name: "Geist", data: semibold, weight: 600, style: "normal" },
        { name: "GeistMono", data: mono, weight: 400, style: "normal" },
      ],
    },
  );
}
