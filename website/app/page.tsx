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

const SECURITY: [string, string][] = [
  ["Host keys are pinned", "Verify the fingerprint once. A changed key is refused from then on."],
  ["Encrypted vault, opt-in", "Saved logins are off by default. When on, they use Argon2id and XChaCha20-Poly1305, with a recovery key shown once."],
  ["No secrets on command lines", "Passwords go over stdin, and every value placed in a remote shell command is quoted."],
  ["Lockout protection", "Firewall changes that could cut off your SSH port ask first. The signed-in account cannot be disabled, deleted or stripped of admin."],
  ["Change history", "Each config edit keeps the previous version, and every action taken through EdgePane is logged."],
  ["Data stays on your PC", "Saved servers, the vault, host keys, the audit log and metric history live in a folder on your computer, ~/EdgePane by default."],
];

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
              <h1 id="hero-title">A desktop for your Linux servers.</h1>
              <p className="lead">Manage your Linux servers from a desktop app. No terminal needed, whether the server is brand new or has been running for years. No agent or control panel to install on the server.</p>
              <div className="actions">
                <a className="btn btn-primary" href={DOWNLOAD_URL}>Download for Windows</a>
                <a className="btn btn-secondary" href={REPO} target="_blank" rel="noopener">View source</a>
              </div>
              <p className="meta">v{VERSION} public preview. Windows, macOS, and Linux. Free and open source.</p>
            </div>
            <ul className="facts">
              <li>Connects over SSH</li>
              <li>Nothing to install on the server</li>
              <li>Shows what will change before it changes</li>
            </ul>
          </div>
          <Shot
            priority
            sizes="(max-width: 1248px) 100vw, 1200px"
            src="/img/05-system-monitor.webp"
            alt="EdgePane's System Monitor showing per-core CPU, memory and a live process list for a server, next to the app icons for Files, Firewall, Terminal, Websites and more"
          />
        </section>

        <section className="section container" id="apps" aria-labelledby="apps-title">
          <div className="section-head">
            <h2 id="apps-title">Use the server like a desktop.</h2>
            <p>Connect over SSH and open an app for the job. Without root or a sudo password, the apps open read-only.</p>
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

        <section className="section container" id="servers" aria-labelledby="servers-title">
          <div className="section-head">
            <h2 id="servers-title">From one server to many.</h2>
            <p>Act on several servers at once, then go deep on one: its sites, databases, containers and clusters.</p>
          </div>

          <div className="feature">
            <div className="feature-copy">
              <h3>All your servers on one screen</h3>
              <p>Home lists every saved server with its CPU, memory, disk and uptime. Tag servers, tick several, then run a command or update packages on all of them at once.</p>
              <List items={["Import servers from your SSH config, PuTTY, FileZilla or a CSV or JSON file", "Sign in with a password, an SSH key or your SSH agent, or connect through a jump server", "Lost connections reconnect by themselves", "Alerts for disk-full forecasts, failed sign-ins and pending restarts"]} />
            </div>
            <Shot src="/img/01-server-fleet.webp" alt="EdgePane's Home screen listing saved servers with CPU, memory, disk, uptime and tags, with options to run a command or update packages on several at once" />
          </div>

          <div className="feature flip">
            <div className="feature-copy">
              <h3>Sites, configs and HTTPS in one place</h3>
              <p>Each site shows its type, ports and HTTPS status, can be switched on or off, and opens its config, certificate, files or a terminal from the same card.</p>
              <List items={["Config edits are validated before they are applied", "Every edit keeps the previous version, 30 per file by default", "Restoring saves the current version first, so a restore can be undone", "Files are written atomically, so a dropped connection cannot leave a half-written config"]} />
            </div>
            <Shot src="/img/03-websites.webp" alt="EdgePane's Websites app listing sites with their type, HTTPS status and buttons for config, certificate, files and terminal" />
          </div>

          <div className="feature">
            <div className="feature-copy">
              <h3>Browse, query and watch replication</h3>
              <p>Open MySQL, MariaDB and PostgreSQL databases in a table browser with filtering, CSV import and export, and a query editor. The Replication tab shows whether a server replicates, its role, health and settings.</p>
              <List items={["Start or stop a replica, pause replay or drop an unused slot, each asking first", "A lag chart and a timeline of what changed in the Activity view", "Scheduled backups of sites and databases, kept on the server with a retention count"]} />
            </div>
            <Shot src="/img/04-postgresql.webp" alt="EdgePane's Databases app showing the tables of a PostgreSQL database and the rows of an orders table" />
          </div>

          <div className="feature flip">
            <div className="feature-copy">
              <h3>Docker containers</h3>
              <p>See which containers are running, stopped or need attention. Open Logs, Details or a shell on a container, and restart or stop it. Compose projects, images, volumes and networks have their own tabs.</p>
            </div>
            <Shot src="/img/06-docker.webp" alt="EdgePane's Docker app listing containers with their images, uptime, ports and buttons for logs, details, shell, restart and stop" />
          </div>

          <div className="feature">
            <div className="feature-copy">
              <h3>Kubernetes clusters</h3>
              <p>Switch between contexts and namespaces, and browse pods, deployments, StatefulSets, DaemonSets, jobs, CronJobs, services, ingresses, nodes and events. Read a pod&apos;s logs, describe it or open a shell.</p>
            </div>
            <Shot src="/img/07-kubernetes.webp" alt="EdgePane's Kubernetes app listing pods with their status, node, IP, CPU and memory and buttons for logs, describe, shell and delete" />
          </div>
        </section>

        <section className="section container" id="agents" aria-labelledby="agents-title">
          <div className="section-head">
            <h2 id="agents-title">AI agents, if you want them.</h2>
            <p>Optional and off by default. When you turn them on, tools such as Claude Code, Codex, OpenCode, Gemini CLI and Cursor can look at, and with your permission operate, the servers you connected in EdgePane.</p>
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
              <p>Service start, stop and restart, and file edits run directly, and the previous version of an edited file is kept. Running a command still asks first.</p>
            </div>
          </div>
          <figure className="code" aria-label="Illustrative example of an agent asking EdgePane for approval">
            <figcaption>Illustrative session at the Ask me first level</figcaption>
            <pre>
              <span className="c-dim">&gt;</span> why is web-prod-01 slow?{"\n"}
              <span className="c-ok">read</span>  health    <span className="c-dim">cpu 18%, load 1.64</span>{"\n"}
              <span className="c-ok">read</span>  logs      <span className="c-dim">nginx: upstream timed out (14)</span>{"\n"}
              <span className="c-warn">wait</span>  restart php8.3-fpm <span className="c-dim">pending your approval in EdgePane</span>
            </pre>
          </figure>
          <p className="note">Whatever the level, running a shell command asks for approval. Private keys, /etc/shadow and .env files cannot be read. The endpoint listens on 127.0.0.1 only, needs a bearer token and refuses requests from web pages. Everything an agent does is recorded in the activity log.</p>
        </section>

        <section className="section container" id="security" aria-labelledby="security-title">
          <div className="section-head">
            <h2 id="security-title">Mistakes stay recoverable.</h2>
            <p>Saved logins are opt-in, host keys are pinned, and every action taken through EdgePane is logged.</p>
          </div>
          <div className="cols">
            {SECURITY.map(([h, p]) => (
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
              <p className="lead">EdgePane is a public preview. Get the Windows installer here, or open the latest release for macOS and Linux packages.</p>
              <div className="actions">
                <a className="btn btn-primary" href={DOWNLOAD_URL}>Download for Windows</a>
                <a className="btn btn-secondary" href={`${REPO}/releases/latest`} target="_blank" rel="noopener">All platforms</a>
              </div>
            </div>
            <dl className="spec">
              <div><dt>Version</dt><dd>{VERSION}</dd></div>
              <div><dt>Runs on</dt><dd>Windows x64, macOS, and Linux x64</dd></div>
              <div><dt>Manages</dt><dd>Linux servers with systemd, over SSH</dd></div>
              <div><dt>Updates</dt><dd>Signed, in the background</dd></div>
              <div><dt>Windows installer</dt><dd>About 7 MB</dd></div>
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
