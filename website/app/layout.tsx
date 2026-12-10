import type { Metadata, Viewport } from "next";
import localFont from "next/font/local";
import { AUTHOR, AUTHOR_URL, DESCRIPTION, REPO, SITE_NAME, SITE_URL, TITLE } from "@/lib/site";
import "./globals.css";

const sans = localFont({
  src: "./fonts/inter-latin-wght-normal.woff2",
  variable: "--font-sans",
  weight: "100 900",
  display: "swap",
});
const mono = localFont({
  src: "./fonts/jetbrains-mono-latin-wght-normal.woff2",
  variable: "--font-mono",
  weight: "100 800",
  display: "swap",
});

export const metadata: Metadata = {
  metadataBase: new URL(SITE_URL),
  title: { default: TITLE, template: `%s | ${SITE_NAME}` },
  description: DESCRIPTION,
  applicationName: SITE_NAME,
  authors: [{ name: AUTHOR, url: AUTHOR_URL }],
  creator: AUTHOR,
  publisher: AUTHOR,
  keywords: [
    "server management app",
    "Linux server GUI",
    "SSH client for Windows",
    "manage Linux servers from desktop",
    "agentless server management",
    "AI agent server access",
    "MCP server management",
    "SSH file manager",
    "server firewall manager",
    "Docker and Kubernetes manager",
    "open source server panel",
  ],
  category: "technology",
  alternates: { canonical: "/" },
  openGraph: {
    type: "website",
    siteName: SITE_NAME,
    title: TITLE,
    description: "A desktop for your Linux servers. Connect over SSH, nothing to install on the server, and you stay in control of every change.",
    url: "/",
    locale: "en_US",
  },
  twitter: {
    card: "summary_large_image",
    title: TITLE,
    description: "A desktop for your Linux servers. Connect over SSH, nothing to install on the server, and you stay in control.",
    creator: "@riteChoice23",
  },
  robots: {
    index: true,
    follow: true,
    googleBot: { index: true, follow: true, "max-image-preview": "large", "max-snippet": -1 },
  },
  formatDetection: { telephone: false, email: false, address: false },
};

export const viewport: Viewport = {
  themeColor: "#07060d",
  colorScheme: "dark",
  width: "device-width",
  initialScale: 1,
};

const jsonLd = {
  "@context": "https://schema.org",
  "@graph": [
    {
      "@type": "SoftwareApplication",
      "@id": `${SITE_URL}/#app`,
      name: SITE_NAME,
      applicationCategory: "DeveloperApplication",
      operatingSystem: "Windows 10, Windows 11",
      description: DESCRIPTION,
      softwareVersion: "0.3.0",
      license: "https://opensource.org/licenses/MIT",
      url: SITE_URL,
      image: `${SITE_URL}/opengraph-image.png`,
      downloadUrl: `${REPO}/releases/latest`,
      offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
      author: { "@id": `${SITE_URL}/#org` },
    },
    { "@type": "Organization", "@id": `${SITE_URL}/#org`, name: AUTHOR, url: AUTHOR_URL, sameAs: [REPO, AUTHOR_URL] },
    { "@type": "WebSite", "@id": `${SITE_URL}/#site`, url: SITE_URL, name: SITE_NAME, inLanguage: "en" },
  ],
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className={`${sans.variable} ${mono.variable}`}>
      <body>
        <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(jsonLd).replace(/</g, "\\u003c") }} />
        {children}
      </body>
    </html>
  );
}
