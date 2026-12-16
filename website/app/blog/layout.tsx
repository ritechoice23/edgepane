import { Nav } from "@/components/Nav";
import { Footer } from "@/components/Footer";
import "./blog.css";

export default function BlogLayout({ children }: { children: React.ReactNode }) {
  return (
    <>
      <a className="skip" href="#main">Skip to content</a>
      <Nav />
      <main id="main" className="container journal">
        {children}
      </main>
      <Footer />
    </>
  );
}
