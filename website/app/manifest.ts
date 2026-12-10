import type { MetadataRoute } from "next";

export default function manifest(): MetadataRoute.Manifest {
  return {
    name: "EdgePane",
    short_name: "EdgePane",
    description: "Server management for you and your AI agent.",
    start_url: "/",
    display: "browser",
    background_color: "#07060d",
    theme_color: "#07060d",
    icons: [
      { src: "/img/icon.png", sizes: "512x512", type: "image/png" },
      { src: "/logo.svg", sizes: "any", type: "image/svg+xml" },
    ],
  };
}
