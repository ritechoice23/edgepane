import { Nav } from "@/components/Nav";
import { Footer } from "@/components/Footer";
import { Shot } from "@/components/Shot";
import { APPS, APP_GROUPS, DOWNLOADS, FAQS, OWNERSHIP, PAINS, RELEASE_URL, REPO, TASK, VERSION } from "@/lib/site";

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
              <h1 id="hero-title">Remote computing, simplified.</h1>
              <p className="lead">EdgePane is a desktop for your Linux servers. Open files, logs, websites and databases the way you would on your own computer. No terminal needed, whether the server is brand new or has been running for years.</p>
              <div className="actions">
                <a className="btn btn-primary" href="#download">Download EdgePane</a>
                <a className="btn btn-secondary" href={REPO} target="_blank" rel="noopener">View source</a>
              </div>
              <p className="meta">v{VERSION} public preview. Windows, macOS, and Linux. Free and open source.</p>
            </div>
            <ul className="facts">
              <li>Connects over SSH</li>
              <li>No control panel or agent for everyday management</li>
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

        <section className="section container" id="pain" aria-labelledby="pain-title">
          <div className="section-head">
            <h2 id="pain-title">Running a server shouldn&apos;t feel like this.</h2>
            <p>Remote machines are powerful and easy to get wrong. EdgePane makes them familiar, and makes mistakes recoverable.</p>
          </div>
          <div className="cols">
            {PAINS.map(({ h, p }) => (
              <div key={h}>
                <h3>{h}</h3>
                <p>{p}</p>
              </div>
            ))}
          </div>
        </section>

        <section className="section container" id="task" aria-labelledby="task-title">
          <div className="section-head">
            <h2 id="task-title">One real task, start to finish.</h2>
            <p>Changing a live site, without a terminal and without crossing your fingers.</p>
          </div>
          <ol className="steps">
            {TASK.map(({ h, p }) => (
              <li key={h}>
                <b>{h}</b>
                <span>{p}</span>
              </li>
            ))}
          </ol>
        </section>

        <section className="section container" id="apps" aria-labelledby="apps-title">
          <div className="section-head">
            <h2 id="apps-title">Use the server like a desktop.</h2>
            <p>Connect over SSH and open an app for the job. Without root or a sudo password, the apps open read-only.</p>
          </div>
          <div className="groups">
            {APP_GROUPS.map(({ h, apps }) => (
              <div key={h}>
                <h3>{h}</h3>
                <ul className="chips">
                  {apps.map((a) => (
                    <li key={a}>{a}</li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
          <details className="all-apps">
            <summary>What each app does</summary>
            <ul className="apps">
              {APPS.map((a) => (
                <li key={a.name}>
                  <b>{a.name}</b>
                  <span>{a.blurb}</span>
                </li>
              ))}
            </ul>
          </details>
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
              <h3>Manage sites and deploy from Git</h3>
              <p>Open a site to check HTTPS, edit its configuration or follow a deployment. Git deployments are in preview. Try them on a test server first.</p>
              <List items={["Config edits are validated before they are applied", "Choose a branch and project folder, then review the scripts before turning on automatic deployments", "Keep separate releases for static sites and EdgePane-managed systemd apps so you can switch back quickly", "Files are written atomically, so a dropped connection cannot leave a half-written config"]} />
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
              <h3>Containers and clusters</h3>
              <p>See which Docker containers are running or need attention, open their logs or a shell, and restart or stop them. Switch Kubernetes contexts and namespaces to browse pods and deployments, read logs or describe a pod.</p>
            </div>
            <Shot src="/img/06-docker.webp" alt="EdgePane's Docker app listing containers with their images, uptime, ports and buttons for logs, details, shell, restart and stop" />
          </div>
        </section>

        <section className="section container" id="agents" aria-labelledby="agents-title">
          <div className="section-head">
            <h2 id="agents-title">AI helps. You stay in control.</h2>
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

        <section className="section container" id="yours" aria-labelledby="yours-title">
          <div className="section-head">
            <h2 id="yours-title">Yours to keep.</h2>
            <p>You can always reach your servers and take your data with you. Mistakes stay recoverable.</p>
          </div>
          <div className="cols">
            {[...OWNERSHIP, ...SECURITY].map(([h, p]) => (
              <div key={h}>
                <h3>{h}</h3>
                <p>{p}</p>
              </div>
            ))}
          </div>
          <p className="more"><a href={`${REPO}/blob/main/docs/security.md`} target="_blank" rel="noopener">Read the security notes</a></p>
        </section>

        <section className="section container" id="download" aria-labelledby="dl-title">
          <div className="section-head">
            <h2 id="dl-title">Get EdgePane.</h2>
            <p>Version {VERSION} · Public preview</p>
          </div>
          <ul className="download-grid">
            {DOWNLOADS.map(({ platform, architecture, files }) => (
              <li key={platform} className="download-card">
                <h3>{platform}</h3>
                <p>{architecture}</p>
                <div className="download-actions">
                  {files.map(({ label, href }) => (
                    <a key={href} className="btn btn-secondary" href={href} aria-label={`Download ${platform} ${label}`}>{label}</a>
                  ))}
                </div>
              </li>
            ))}
          </ul>
          <p className="more"><a href={RELEASE_URL} target="_blank" rel="noopener">Release notes on GitHub</a></p>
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
