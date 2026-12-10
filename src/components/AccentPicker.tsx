import { ACCENTS, ACCENT_LABEL } from "../lib/accent.ts";
import type { Accent } from "../lib/accent.ts";

/** The eight server colours as a radio group. Each swatch carries its own data-accent, so the palette follows the theme. */
export function AccentPicker({ value, onPick, label = "Server colour" }: { value: Accent; onPick: (a: Accent) => void; label?: string }) {
  return (
    <div className="accent-pick" role="radiogroup" aria-label={label}>
      {ACCENTS.map((a) => (
        <button key={a} type="button" role="radio" aria-checked={a === value} aria-label={ACCENT_LABEL[a]} title={ACCENT_LABEL[a]} data-accent={a} className={a === value ? "on" : ""} onClick={() => onPick(a)} />
      ))}
    </div>
  );
}
