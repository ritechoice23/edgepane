export type FileAction =
  | { kind: "create"; path: string; directory: boolean; replace: boolean }
  | { kind: "copy" | "move"; from: string; to: string; replace: boolean }
  | { kind: "trash"; path: string }
  | { kind: "restore" | "extract"; from: string; to: string }
  | { kind: "archive"; paths: string[]; to: string; replace: boolean };

export interface LocalEntry {
  name: string;
  is_dir: boolean;
  transferable: boolean;
  size: number;
}

export interface LocalListing {
  path: string;
  parent: string | null;
  entries: LocalEntry[];
}

export interface FileTransfer {
  job: string;
  local: string;
  remote: string;
  upload: boolean;
  directory: boolean;
  replace: boolean;
  size: number;
}
