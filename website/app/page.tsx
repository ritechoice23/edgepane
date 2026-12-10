import { Nav } from "@/components/Nav";
import { Footer } from "@/components/Footer";
import { Shot } from "@/components/Shot";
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

function List({ items }: { items: string[] }) {
  return (
    <ul className="list">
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
      <Nav />
      <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(faqJsonLd).replace(/</g, "\\u003c") }} />

      <main id="main">
        <section className="hero container" aria-labelledby="hero-title">
          <div className="hero-grid">
            <div>
              <h1 id="hero-title">Your servers, on one desktop.</h1>
              <p className="lead">Manage Linux servers over SSH from Windows. Files, logs, terminal, firewall, databases, Docker and more, with nothing to install on the server.</p>
              <div className="actions">
                <a className="btn btn-primary" href="#download">Download for Windows</a>
                <a className="btn btn-secondary" href={REPO} target="_blank" rel="noopener">View source</a>
              </div>
              <p className="meta">v{VERSION} public preview. Free and open source.</p>
            </div>
            <ul className="facts">
              <li>Connects over plain SSH</li>
              <li>Nothing installed on the server</li>
              <li>You approve every change</li>
            </ul>
          </div>
          <Shot
            priority
            sizes="(max-width: 1248px) 100vw, 1200px"
            src="/img/02-server-overview.webp"
            alt="EdgePane showing a server's overview with CPU, memory, load, network and storage, beside app icons for Files, Firewall, Terminal and Websites"
          />
        </section>

        <section className="section container" id="apps" aria-labelledby="apps-title">
          <div className="section-head">
            <h2 id="apps-title">Everything a server needs.</h2>
            <p>Open an app the way you would on a desktop. Without root or a sudo password, apps open read-only.</p>
          </div>
          <ul className="apps">
            {APPS.map((a) => (
              <li key={a.name}>
                <b>{a.name}</b>
                <span>{a.blurb}</span>
              </li>
            ))}
          </ul>
        </section>

        <section className="section container" id="fleet" aria-labelledby="fleet-title">
          <div className="section-head">
            <h2 id="fleet-title">Work on one server or twenty.</h2>
            <p>Tag servers, then run a command or package updates across several at once. Each result is tracked on its own.</p>
          </div>

          <div className="feature">
            <div className="feature-copy">
              <h3>All your servers at a glance</h3>
              <p>Home shows every saved server with live health. Alerts catch a filling disk, failed sign-ins or a pending restart, with snooze, quiet hours and per-server rules.</p>
              <List items={["Import from your SSH config, PuTTY, FileZilla or a CSV", "Reach servers behind a bastion, or sign in with your SSH agent", "Lost connections reconnect by themselves"]} />
            </div>
            <Shot src="/img/01-server-fleet.webp" alt="EdgePane fleet view listing several servers with health and tags" />
          </div>

          <div className="feature flip">
            <div className="feature-copy">
              <h3>Sites and HTTPS without hand-editing configs</h3>
              <p>See every site on the server, change its settings in a validated form, and add HTTPS with a certificate. The previous version of every config you touch is kept, and a restore can itself be undone.</p>
              <List items={["Configs are validated before they are applied", "The last 30 versions of each file are kept by default", "Writes are atomic, so a dropped connection cannot half-write a file"]} />
            </div>
            <Shot src="/img/03-websites.webp" alt="EdgePane Websites app listing sites on a server" />
          </div>

          <div className="feature">
            <div className="feature-copy">
              <h3>Browse data, watch replication</h3>
              <p>Query and edit MySQL, MariaDB and PostgreSQL from a data grid. The Replication tab shows role, health, lag and settings, and lets you start or stop a replica, pause replay or drop an unused slot. Each one asks first.</p>
              <List items={["Live lag chart and a timeline of what changed", "Scheduled backups of sites and databases, kept on the server"]} />
            </div>
            <Shot src="/img/04-postgresql.webp" alt="EdgePane PostgreSQL app showing tables and a data grid" />
          </div>
        </section>

        <section className="section container" id="agents" aria-labelledby="agents-title">
          <div className="section-head">
            <h2 id="agents-title">AI agents, on your terms.</h2>
            <p>Off by default. Turn them on and Claude Code, Codex, OpenCode, Gemini CLI and Cursor can look at, and with your permission operate, the servers you connected.</p>
          </div>
          <div className="cols">
            <div>
              <span className="tag">DEFAULT</span>
              <h3>Look only</h3>
              <p>Read health, logs, services, files and the activity log. Nothing can be changed.</p>
            </div>
            <div>
              <span className="tag">APPROVAL</span>
              <h3>Ask me first</h3>
              <p>Every change waits in EdgePane for your approval. No answer within 5 minutes counts as no.</p>
            </div>
            <div>
              <span className="tag">TRUSTED</span>
              <h3>Allow safe changes</h3>
              <p>Service restarts and file edits run directly, and the previous file version is kept. Commands still ask.</p>
            </div>
          </div>
          <figure className="code" aria-label="Example of an agent asking EdgePane for approval">
            <figcaption>Example session at the Ask me first level</figcaption>
            <pre>
              <span className="c-dim">&gt;</span> why is web-prod-01 slow?{"\n"}
              <span className="c-ok">read</span>  health    <span className="c-dim">cpu 18%, load 1.64</span>{"\n"}
              <span className="c-ok">read</span>  logs      <span className="c-dim">nginx: upstream timed out (14)</span>{"\n"}
              <span className="c-warn">wait</span>  restart php8.3-fpm <span className="c-dim">pending your approval in EdgePane</span>
            </pre>
          </figure>
          <p className="note">Shell commands always ask. Private keys, /etc/shadow and .env files cannot be read. The endpoint listens on 127.0.0.1 only, needs a bearer token and refuses requests from web pages. Every action is recorded in the activity log.</p>
        </section>

        <section className="section container" id="security" aria-labelledby="security-title">
          <div className="section-head">
            <h2 id="security-title">Mistakes stay recoverable.</h2>
            <p>EdgePane stores nothing you did not opt into, and keeps a record of everything it does.</p>
          </div>
          <div className="cols">
            {[
              ["Host keys are pinned", "Verify the fingerprint once. A changed key is refused from then on."],
              ["Encrypted vault, opt-in", "Saved logins are off by default. When on, they use Argon2id and XChaCha20-Poly1305, with a recovery key shown once."],
              ["No secrets on command lines", "Passwords go over stdin, and every value in a remote shell command is quoted."],
              ["Lockout protection", "Firewall changes that could cut off your SSH port ask first, and your signed-in account cannot be disabled."],
              ["Audit log", "Every action taken through EdgePane is recorded, whether you or an agent made it."],
              ["Local data only", "Everything lives in a folder on your PC. No account, no cloud, no telemetry."],
            ].map(([h, p]) => (
              <div key={h}>
                <h3>{h}</h3>
                <p>{p}</p>
              </div>
            ))}
          </div>
          <p className="more"><a href={`${REPO}/blob/main/docs/security.md`} target="_blank" rel="noopener">Read the security notes</a></p>
        </section>

        <section className="section container" id="download" aria-labelledby="dl-title">
          <div className="dl-grid">
            <div>
              <h2 id="dl-title">Get EdgePane.</h2>
              <p className="lead">This is a public preview. Expect rough edges, and try it on a non-production server first. Updates are signed and install themselves.</p>
              <div className="actions">
                <a className="btn btn-primary" href={DOWNLOAD_URL}>Download installer</a>
                <a className="btn btn-secondary" href={`${REPO}/releases`} target="_blank" rel="noopener">All releases</a>
              </div>
            </div>
            <dl className="spec">
              <div><dt>Version</dt><dd>{VERSION}</dd></div>
              <div><dt>Runs on</dt><dd>Windows 10 and 11, x64</dd></div>
              <div><dt>Manages</dt><dd>Linux with systemd, over SSH</dd></div>
              <div><dt>Size</dt><dd>About 7 MB</dd></div>
              <div><dt>License</dt><dd>MIT</dd></div>
            </dl>
          </div>
        </section>

        <section className="section container" id="faq" aria-labelledby="faq-title">
          <div className="faq-wrap">
            <h2 id="faq-title">Questions.</h2>
            <div className="faq">
              {FAQS.map((f) => (
                <details key={f.q}>
                  <summary>{f.q}</summary>
                  <p>{f.a}</p>
                </details>
              ))}
            </div>
          </div>
        </section>
      </main>

      <Footer />
    </>
  );
}
