import type { Metadata, Viewport } from "next";
import { GeistSans } from "geist/font/sans";
import { GeistMono } from "geist/font/mono";
import { AUTHOR, AUTHOR_URL, DESCRIPTION, RELEASE_URL, REPO, SITE_NAME, SITE_URL, TITLE, VERSION } from "@/lib/site";
import "./globals.css";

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
    "SSH client for Windows, macOS, and Linux",
    "manage Linux servers from desktop",
    "agentless server management",
    "MCP server for AI agents",
    "SSH file manager",
    "server firewall manager",
    "Docker and Kubernetes manager",
    "open source server manager",
  ],
  category: "technology",
  alternates: { canonical: "/" },
  openGraph: {
    type: "website",
    siteName: SITE_NAME,
    title: TITLE,
    description: "Manage your Linux servers from a desktop app. No terminal needed, and no agent or control panel to install on the server.",
    url: "/",
    locale: "en_US",
  },
  twitter: {
    card: "summary_large_image",
    title: TITLE,
    description: "Manage your Linux servers from a desktop app. No terminal needed, and no agent or control panel to install on the server.",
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
  themeColor: "#000000",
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
      operatingSystem: "Windows 10, Windows 11, macOS, Linux",
      description: DESCRIPTION,
      softwareVersion: VERSION,
      license: "https://opensource.org/licenses/MIT",
      url: SITE_URL,
      image: `${SITE_URL}/opengraph-image.png`,
      downloadUrl: RELEASE_URL,
      offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
      author: { "@id": `${SITE_URL}/#org` },
    },
    { "@type": "Organization", "@id": `${SITE_URL}/#org`, name: AUTHOR, url: AUTHOR_URL, sameAs: [REPO, AUTHOR_URL] },
    { "@type": "WebSite", "@id": `${SITE_URL}/#site`, url: SITE_URL, name: SITE_NAME, inLanguage: "en" },
  ],
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className={`${GeistSans.variable} ${GeistMono.variable}`}>
      <body>
        <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(jsonLd).replace(/</g, "\\u003c") }} />
        {children}
      </body>
    </html>
  );
}
