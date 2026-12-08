import { useState } from "react";
import { api } from "./api.js";
import { ToastProvider } from "./components/Toast.jsx";
import Connect from "./views/Connect.jsx";
import Desktop from "./os/Desktop.jsx";

export default function App() {
  const [session, setSession] = useState(null);

  const disconnect = async () => {
    if (session) await api.disconnect(session.id).catch(() => {});
    setSession(null);
  };

  return (
    <ToastProvider>
      {session ? <Desktop key={session.id} session={session} onDisconnect={disconnect} /> : <Connect onConnected={setSession} />}
    </ToastProvider>
  );
}
