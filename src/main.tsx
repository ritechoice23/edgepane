import { createRoot } from "react-dom/client";
import App from "./App.tsx";
import { initTheme } from "./theme.ts";
import "@xterm/xterm/css/xterm.css";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/os.css";
import "./styles/monitor.css";
import "./styles/apps.css";
import "./styles/security.css";
import "./styles/observe.css";
import "./styles/deploys.css";
import "./styles/home.css";
import "./styles/database.css";
import "./styles/glass.css";
import "./styles/polish.css";
import "./styles/identity.css";
import "./styles/update.css";

initTheme();

// Suppress the native WebView menu (Emoji / Undo / Paste / Inspect) everywhere.
// In-app menus (<ContextMenu>) are React-driven and unaffected.
document.addEventListener("contextmenu", (e) => e.preventDefault());

createRoot(document.getElementById("root")!).render(<App />);
