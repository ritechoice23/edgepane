import { useEffect, useState, type InputHTMLAttributes, type ReactNode } from "react";

export type SetText = (text: string) => void;

/** Text input that commits on blur / Enter, so typing never reshuffles the file mid-word. */
type CommitInputProps = {
  value: string;
  onCommit: (value: string) => void;
  filter?: (s: string) => string;
} & Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "onBlur" | "onKeyDown">;

export function CommitInput({ value, onCommit, filter, className, ...rest }: CommitInputProps) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  const done = () => v !== value && onCommit(v.trim());
  return (
    <input
      {...rest}
      className={className}
      value={v}
      spellCheck={false}
      onChange={(e) => setV(filter ? filter(e.target.value) : e.target.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") setV(value);
      }}
    />
  );
}

export function Tags({ values, onChange, placeholder }: { values: string[]; onChange: (values: string[]) => void; placeholder?: string }) {
  const [draft, setDraft] = useState("");
  const add = () => {
    const parts = draft.split(/[\s,]+/).filter(Boolean);
    if (parts.length) onChange([...values, ...parts.filter((p) => !values.includes(p))]);
    setDraft("");
  };
  return (
    <div className="cf-tags">
      {values.map((t) => (
        <span key={t} className="cf-tag">
          {t}
          <button title="Remove" onClick={() => onChange(values.filter((x) => x !== t))}>
            ×
          </button>
        </span>
      ))}
      <input
        value={draft}
        placeholder={values.length ? "" : placeholder}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={add}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "," || e.key === " ") {
            e.preventDefault();
            add();
          } else if (e.key === "Backspace" && !draft && values.length) onChange(values.slice(0, -1));
        }}
      />
    </div>
  );
}

/** One labelled row: name + help on the left, the control on the right. */
export function Row({ f, edited, children, stack }: { f: { label: string; help?: string }; edited?: boolean; children?: ReactNode; stack?: boolean }) {
  return (
    <div className={`set-row ${edited ? "edited" : ""} ${stack ? "stack" : ""}`}>
      <div className="set-label">
        <div className="set-name">{f.label}</div>
        {f.help && <div className="set-help">{f.help}</div>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

export const numeric = (s: string) => s.replace(/[^\d]/g, "");
