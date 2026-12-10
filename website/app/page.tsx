import Image from "next/image";
import { Nav } from "@/components/Nav";
import { Footer } from "@/components/Footer";
import { Shot } from "@/components/Shot";
import { RevealObserver } from "@/components/RevealObserver";
import { APPS, DOWNLOAD_URL, FAQS, REPO, VERSION } from "@/lib/site";

const faqJsonLd = {
  "@context": "https://schema.org",
  "@type": "FAQPage",
  mainEntity: FAQS.map((f) => ({
    "@type": "Question",
    name: f.q,
    acceptedAnswer: { "@type": "Answer", text: f.a },
  })),
};

function Ticks({ items }: { items: string[] }) {
  return (
    <ul className="ticks reveal">
      {items.map((t) => (
        <li key={t}>{t}</li>
      ))}
    </ul>
  );
}

export default function Home() {
  return (
    <>
      <a className="skip" href="#main">Skip to content</a>
      <RevealObserver />
      <Nav />
      <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(faqJsonLd).replace(/</g, "\\u003c") }} />

      <main id="main">
        {/* HERO */}
        <section className="hero" aria-labelledby="hero-title">
          <div className="glow g1" aria-hidden="true" />
          <div className="glow g2" aria-hidden="true" />
          <div className="grid-bg" aria-hidden="true" />
          <div className="wrap hero-in">
            <a className="pill" href={`${REPO}/releases/latest`} target="_blank" rel="noopener">
              <span className="dot" /> v0.3 public preview <span className="mono muted">Replication, backups, multi-server actions</span> <span aria-hidden="true">→</span>
            </a>
            <h1 id="hero-title">Your servers,<br /><span className="grad">on one desktop.</span></h1>
            <p className="lead">EdgePane manages your Linux servers over SSH. Files, logs, terminal, firewall, databases, Docker and more, with nothing installed on the server and you in control of every change.</p>
            <div className="cta">
              <a className="btn btn-lg" href="#download">
                <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path fill="currentColor" d="M3 5.5 10.5 4.4v7.1H3V5.5Zm8.6-1.2L21 3v8.5h-9.4V4.3ZM3 12.5h7.5v7.1L3 18.5v-6Zm8.6 0H21V21l-9.4-1.3v-7.2Z" /></svg>
                Download for Windows
              </a>
              <a className="btn btn-lg btn-ghost" href={REPO} target="_blank" rel="noopener">View source</a>
            </div>
            <p className="fine mono">Free and open source (MIT) · Windows 10/11 x64 · macOS and Linux not yet</p>
            <Shot priority src="/img/02-server-overview.webp" alt="EdgePane showing a server's overview with CPU, memory, load, network and storage, beside app icons for Files, Firewall, Terminal and Websites" />
          </div>
        </section>

        {/* PROOF STRIP */}
        <section className="strip" aria-label="At a glance">
          <div className="wrap strip-in">
            <div><b className="mono">0</b><span>agents installed on your server</span></div>
            <div><b className="mono">17</b><span>apps, from Files to Kubernetes</span></div>
            <div><b className="mono">SSH</b><span>the only way in, nothing else opened</span></div>
            <div><b className="mono">MIT</b><span>open source, readable end to end</span></div>
          </div>
        </section>

        {/* WHY */}
        <section className="sec" id="why" aria-labelledby="why-title">
          <div className="wrap">
            <p className="eyebrow mono">Why EdgePane</p>
            <h2 id="why-title" className="reveal">Server work without the terminal tax.</h2>
            <p className="sub reveal">A brand new VPS or a machine that has been running for years: connect, and use it like a desktop. No control panel to install, no daemon to keep patched, no ports to open.</p>
            <div className="cards">
              <article className="card reveal">
                <div className="ic"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 17l6-6-6-6M12 19h8" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg></div>
                <h3>Agentless by design</h3>
                <p>EdgePane talks plain SSH. There is nothing to install on the server and nothing left behind when you disconnect.</p>
              </article>
              <article className="card reveal">
                <div className="ic"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 4 6v6c0 4.5 3.2 8 8 9 4.8-1 8-4.5 8-9V6l-8-3Zm-3 9 2.2 2.2L15.5 10" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg></div>
                <h3>You approve what changes</h3>
                <p>Apps show what will change before they change it. Edited configs are validated first, written atomically, and the old version is kept.</p>
              </article>
              <article className="card reveal">
                <div className="ic"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="6" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" /><rect x="3" y="14" width="18" height="6" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" /><path d="M7 7h.01M7 17h.01" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" /></svg></div>
                <h3>Many servers, one place</h3>
                <p>Tag servers, then run a command or package updates across several at once, with each result tracked on its own.</p>
              </article>
            </div>
          </div>
        </section>

        {/* APPS */}
        <section className="sec alt" id="apps" aria-labelledby="apps-title">
          <div className="wrap">
            <p className="eyebrow mono">The apps</p>
            <h2 id="apps-title" className="reveal">Everything a server needs, already built in.</h2>
            <p className="sub reveal">Open an app the way you would on a desktop. Without root or a sudo password, apps open read-only.</p>
            <ul className="apps">
              {APPS.map((a) => (
                <li key={a.name} style={{ "--c": a.color } as React.CSSProperties}>
                  <i aria-hidden="true" />
                  <b>{a.name}</b>
                  <span>{a.blurb}</span>
                </li>
              ))}
            </ul>
          </div>
        </section>

        {/* FEATURES */}
        <section className="sec" id="fleet" aria-label="Features">
          <div className="wrap">
            <div className="split">
              <div className="copy">
                <p className="eyebrow mono">Fleet</p>
                <h2 className="reveal">All your servers, one glance.</h2>
                <p className="reveal">Home shows every saved server with live health. Tag them, filter them, and act on several at once. Alerts catch a filling disk, failed sign-ins or a pending restart, with snooze, quiet hours and per-server rules.</p>
                <Ticks items={["Import from your SSH config, PuTTY, FileZilla or a CSV", "Reach servers behind a bastion, or sign in with your SSH agent", "Lost connections reconnect by themselves"]} />
              </div>
              <Shot small src="/img/01-server-fleet.webp" alt="EdgePane fleet view listing several servers with health and tags" />
            </div>

            <div className="split flip">
              <div className="copy">
                <p className="eyebrow mono">Websites</p>
                <h2 className="reveal">Sites and HTTPS, without hand-editing vhosts.</h2>
                <p className="reveal">See every site on the server, change its settings in a validated form, and add HTTPS with a certificate. The previous version of every config you touch is kept, so a restore is one click, and the restore itself can be undone.</p>
                <Ticks items={["Configs validated before they are applied", "Last 30 versions of each file kept by default", "Writes are atomic, so a dropped connection cannot half-write a file"]} />
              </div>
              <Shot small src="/img/03-websites.webp" alt="EdgePane Websites app listing sites on a server" />
            </div>

            <div className="split">
              <div className="copy">
                <p className="eyebrow mono">Databases</p>
                <h2 className="reveal">Browse data and watch replication.</h2>
                <p className="reveal">Query and edit MySQL, MariaDB and PostgreSQL from a proper grid. The Replication tab shows role, health, lag and settings, and lets you start or stop a replica, pause replay or drop an unused slot, each one asking first.</p>
                <Ticks items={["Live lag chart and a timeline of what changed", "Scheduled backups of sites and databases, kept on the server"]} />
              </div>
              <Shot small src="/img/04-postgresql.webp" alt="EdgePane PostgreSQL app showing tables and a data grid" />
            </div>
          </div>
        </section>

        {/* AGENTS */}
        <section className="sec alt" id="agents" aria-labelledby="agents-title">
          <div className="wrap">
            <p className="eyebrow mono">AI agents</p>
            <h2 id="agents-title" className="reveal">Let your agent help. Keep your hand on the switch.</h2>
            <p className="sub reveal">Off by default. Turn it on and tools like Claude Code, Codex, OpenCode, Gemini CLI and Cursor can look at, and with your permission operate, the servers you connected.</p>
            <div className="levels">
              <article className="level reveal">
                <span className="tag mono">Default</span>
                <h3>Look only</h3>
                <p>Read health, logs, services, files and the activity log. Nothing can be changed.</p>
              </article>
              <article className="level reveal">
                <span className="tag mono">Approval</span>
                <h3>Ask me first</h3>
                <p>Every change waits in EdgePane for your approval. No answer within 5 minutes counts as no.</p>
              </article>
              <article className="level reveal">
                <span className="tag mono">Trusted</span>
                <h3>Allow safe changes</h3>
                <p>Service restarts and file edits run directly, and the previous file version is kept. Commands still ask.</p>
              </article>
            </div>
            <div className="term reveal" role="img" aria-label="Example of an agent asking EdgePane for approval">
              <div className="term-bar"><i /><i /><i /><span className="mono">agent → edgepane</span></div>
              <pre className="mono">
                <span className="c-dim">claude ›</span> why is web-prod-01 slow?{"\n"}
                <span className="c-ok">✓</span> read health        <span className="c-dim">cpu 18% · load 1.64</span>{"\n"}
                <span className="c-ok">✓</span> read logs          <span className="c-dim">nginx: upstream timed out ×14</span>{"\n"}
                <span className="c-warn">?</span> restart php8.3-fpm <span className="c-warn">waiting for your approval in EdgePane</span>{"\n"}
                <span className="c-dim">  shell commands always ask. keys, /etc/shadow and .env are never readable.</span>
              </pre>
            </div>
            <p className="note mono">Local only: the endpoint listens on 127.0.0.1, needs a bearer token, and refuses requests from web pages. Every action lands in the activity log.</p>
          </div>
        </section>

        {/* SECURITY */}
        <section className="sec" id="security" aria-labelledby="security-title">
          <div className="wrap">
            <p className="eyebrow mono">Security and privacy</p>
            <h2 id="security-title" className="reveal">Built so a mistake is recoverable.</h2>
            <div className="sec-grid">
              {[
                ["Host keys pinned", "Verify the fingerprint once. A changed key is refused from then on."],
                ["Opt-in encrypted vault", "Saved logins are off by default. When on: Argon2id key derivation and XChaCha20-Poly1305, with a recovery key shown once."],
                ["No secrets on command lines", "Passwords go over stdin, and every value in a remote shell command is quoted."],
                ["Lockout protection", "Firewall changes that could cut off your SSH port ask first. Your signed-in account cannot be disabled by accident."],
                ["Full audit log", "Every action taken through EdgePane is recorded, whether you or an agent made it."],
                ["Your data stays yours", "Everything lives in a folder on your PC. No account, no cloud, no telemetry."],
              ].map(([h, p]) => (
                <article key={h} className="reveal"><h3>{h}</h3><p>{p}</p></article>
              ))}
            </div>
            <p className="more reveal"><a href={`${REPO}/blob/main/docs/security.md`} target="_blank" rel="noopener">Read the security notes</a></p>
          </div>
        </section>

        {/* DOWNLOAD */}
        <section className="sec dl" id="download" aria-labelledby="dl-title">
          <div className="glow g3" aria-hidden="true" />
          <div className="wrap dl-in">
            <Image src="/img/icon.png" width={84} height={84} alt="" className="dl-icon" />
            <h2 id="dl-title" className="reveal">Get EdgePane</h2>
            <p className="sub reveal">Version {VERSION} · public preview for Windows 10/11 (x64) · about 7 MB</p>
            <div className="cta reveal">
              <a className="btn btn-lg" href={DOWNLOAD_URL}>
                <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path fill="currentColor" d="M12 3v10.6l3.8-3.8 1.4 1.4L12 16.4 6.8 11.2l1.4-1.4 3.8 3.8V3h0ZM5 19h14v2H5z" /></svg>
                Download installer
              </a>
              <a className="btn btn-lg btn-ghost" href={`${REPO}/releases`} target="_blank" rel="noopener">All releases</a>
            </div>
            <p className="fine mono">It is a preview: expect rough edges and try it on a non-production server first. Updates are signed and install themselves.</p>
            <div className="req reveal">
              <div><h4 className="mono">Your computer</h4><p>Windows 10 or 11, 64-bit</p></div>
              <div><h4 className="mono">Your servers</h4><p>Linux with systemd over SSH. Ubuntu, Debian, Fedora and RHEL family tested</p></div>
            </div>
          </div>
        </section>

        {/* FAQ */}
        <section className="sec" id="faq" aria-labelledby="faq-title">
          <div className="wrap narrow">
            <p className="eyebrow mono">FAQ</p>
            <h2 id="faq-title" className="reveal">Questions, answered.</h2>
            <div className="faq">
              {FAQS.map((f) => (
                <details key={f.q} className="reveal"><summary>{f.q}</summary><p>{f.a}</p></details>
              ))}
            </div>
          </div>
        </section>
      </main>

      <Footer />
    </>
  );
}
