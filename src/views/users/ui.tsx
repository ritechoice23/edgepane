import type { ReactNode } from "react";
import { initials, hue } from "../users.ts";

export const Avatar = ({ name, size = 38 }: { name: string; size?: number }) => (
  <div className="usr-avatar" style={{ width: size, height: size, fontSize: size * 0.4, background: `linear-gradient(145deg, hsl(${hue(name)} 70% 58%), hsl(${hue(name) + 30} 65% 42%))` }}>
    {initials(name)}
  </div>
);

export interface RowProps {
  title: string;
  help?: string;
  children: ReactNode;
  danger?: boolean;
}

export function Row({ title, help, children, danger }: RowProps) {
  return (
    <div className="set-row">
      <div>
        <div className={`set-name ${danger ? "bad-text" : ""}`}>{title}</div>
        {help && <div className="set-help">{help}</div>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

export interface SwitchProps {
  on: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
  label: string;
}

export const Switch = ({ on, onChange, disabled, label }: SwitchProps) => (
  <button className={`switch ${on ? "on" : ""}`} disabled={disabled} onClick={() => onChange(!on)} aria-label={label} role="switch" aria-checked={on}>
    <i />
  </button>
);
