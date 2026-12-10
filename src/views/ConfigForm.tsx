import type { FormKind } from "../lib/confmodel.ts";
import type { SetText } from "./config/shared.tsx";
import { WebForm } from "./config/WebForm.tsx";
import { KvForm } from "./config/KvForm.tsx";

// The Form view of a config file. It never holds its own copy of the data: every control reads from
// the parsed text and writes by editing that text, so Form and Text always agree.

/** `form` comes from detectForm(). */
export interface ConfigFormProps {
  form: FormKind;
  text: string;
  setText: SetText;
  path: string;
}

export default function ConfigForm({ form, text, setText, path }: ConfigFormProps) {
  if (form.kind === "tree") return <WebForm text={text} setText={setText} syntax={form.syntax} path={path} />;
  return <KvForm text={text} setText={setText} style={form.style} target={form.target} path={path} />;
}
