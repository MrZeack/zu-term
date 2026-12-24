import { invoke } from '@tauri-apps/api/core';

export interface HandoffLocation {
  cwd: string;
  handoffPath: string;
}

export interface DirEntryItem {
  name: string;
  path: string;
  kind: 'dir' | 'file' | 'symlink';
  size: number;
  hidden: boolean;
  isSymlink: boolean;
}

export interface DirectoryListing {
  path: string;
  parent: string | null;
  entries: DirEntryItem[];
  truncated: boolean;
  handoffPath: string | null;
}

export interface FileContent {
  path: string;
  name: string;
  size: number;
  modifiedMs: number | null;
  binary: boolean;
  truncated: boolean;
  content: string;
}

export interface WriteFileOptions {
  expectedModifiedMs?: number | null;
  expectedSize?: number | null;
}

export interface FilesViewClient {
  listDir(path: string, showHidden: boolean): Promise<DirectoryListing>;
  readFile(path: string): Promise<FileContent>;
  writeFile(path: string, content: string, options?: WriteFileOptions): Promise<FileContent>;
}

export const filesClient = {
  detectHandoffs: (cwds: string[]) => invoke<HandoffLocation[]>('fs_detect_handoffs', { cwds }),
  listDir: (path: string, showHidden: boolean) =>
    invoke<DirectoryListing>('fs_list_dir', { path, showHidden }),
  readFile: (path: string) => invoke<FileContent>('fs_read_file', { path }),
  writeFile: (path: string, content: string, options?: WriteFileOptions) =>
    invoke<FileContent>('fs_write_file', {
      path,
      content,
      expectedModifiedMs: options?.expectedModifiedMs ?? null,
      expectedSize: options?.expectedSize ?? null,
    }),
  openFolderWindow: (path: string) => invoke<void>('open_folder_window', { path }),
};
