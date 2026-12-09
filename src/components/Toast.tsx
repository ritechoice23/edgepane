import { createContext, useCallback, useContext, useState } from "react";
import type { ReactNode } from "react";

export type ToastKind = "info" | "error";
/** `toast(text, kind?)`: kind defaults to "info"; errors stay on screen longer. */
export type ToastFn = (text: string, kind?: ToastKind) => void;

interface ToastItem {
  id: number;
  text: string;
  kind: ToastKind;
}

export interface ToastProviderProps {
  children?: ReactNode;
}

const Ctx = createContext<ToastFn>(() => {});
export const useToast = () => useContext(Ctx);

export function ToastProvider({ children }: ToastProviderProps) {
  const [items, setItems] = useState<ToastItem[]>([]);

  const push = useCallback<ToastFn>((text, kind = "info") => {
    const id = Math.random();
    setItems((l) => [...l, { id, text, kind }]);
    setTimeout(() => setItems((l) => l.filter((i) => i.id !== id)), kind === "error" ? 7000 : 3500);
  }, []);

  return (
    <Ctx.Provider value={push}>
      {children}
      <div className="toasts">
        {items.map((i) => (
          <div key={i.id} className={`toast ${i.kind}`}>
            {i.text}
          </div>
        ))}
      </div>
    </Ctx.Provider>
  );
}
