import { computed, reactive } from 'vue';
import type { EditorTargetLocation } from './editor-meta.ts';
import type {
  DirEntryItem,
  DirectoryListing,
  FileContent,
  FilesViewClient,
  HandoffLocation,
  WriteFileOptions,
} from './files-client.ts';

export const FILE_CONFLICT_PREFIX = 'CONFLICT:';

export interface BreadcrumbSegment {
  label: string;
  path: string;
}

export interface TreeRow {
  entry: DirEntryItem;
  depth: number;
  expanded: boolean;
  loading: boolean;
}

export function handoffMap(locations: HandoffLocation[]): Record<string, string> {
  const map: Record<string, string> = {};
  for (const item of locations) {
    if (item.cwd && item.handoffPath) {
      map[item.cwd] = item.handoffPath;
    }
  }
  return map;
}

export function sameHandoffMap(a: Record<string, string>, b: Record<string, string>): boolean {
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return false;
  for (const key of keysA) {
    if (a[key] !== b[key]) return false;
  }
  return true;
}

export function parentDirOf(filePath: string): string {
  const clean = filePath.replace(/\/+$/, '');
  const idx = clean.lastIndexOf('/');
  if (idx <= 0) return '/';
  return clean.slice(0, idx);
}

export function buildBreadcrumbs(dirPath: string, home?: string): BreadcrumbSegment[] {
  if (!dirPath) return [];
  const normalizedHome = home ? home.replace(/\/+$/, '') : '';
  const clean = dirPath.length > 1 ? dirPath.replace(/\/+$/, '') : dirPath;

  if (normalizedHome && (clean === normalizedHome || clean.startsWith(`${normalizedHome}/`))) {
    const segments: BreadcrumbSegment[] = [{ label: '~', path: normalizedHome }];
    const rest = clean.slice(normalizedHome.length).replace(/^\/+/, '');
    if (!rest) return segments;
    let acc = normalizedHome;
    for (const part of rest.split('/')) {
      acc = `${acc}/${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  if (clean === '/') return [{ label: '/', path: '/' }];
  const segments: BreadcrumbSegment[] = [{ label: '/', path: '/' }];
  let acc = '';
  for (const part of clean.replace(/^\/+/, '').split('/')) {
    acc = `${acc}/${part}`;
    segments.push({ label: part, path: acc });
  }
  return segments;
}

export function flattenTreeRows(
  rootEntries: DirEntryItem[],
  expandedDirs: Record<string, boolean>,
  childrenByDir: Record<string, DirEntryItem[]>,
  loadingDirs: Record<string, boolean>,
  filter: string,
): TreeRow[] {
  const query = filter.trim().toLowerCase();
  const rows: TreeRow[] = [];

  function walk(entries: DirEntryItem[], depth: number): boolean {
    let matchedAny = false;
    for (const entry of entries) {
      const isDir = entry.kind === 'dir';
      const expanded = isDir && Boolean(expandedDirs[entry.path]);
      const loading = isDir && Boolean(loadingDirs[entry.path]);
      const nameMatches = !query || entry.name.toLowerCase().includes(query);

      if (!query) {
        rows.push({ entry, depth, expanded, loading });
        matchedAny = true;
        if (expanded) {
          const children = childrenByDir[entry.path];
          if (children) walk(children, depth + 1);
        }
        continue;
      }

      const startIndex = rows.length;
      rows.push({ entry, depth, expanded, loading });
      let childMatched = false;
      if (expanded) {
        const children = childrenByDir[entry.path];
        if (children) childMatched = walk(children, depth + 1);
      }
      if (nameMatches || childMatched) {
        matchedAny = true;
      } else {
        rows.splice(startIndex, rows.length - startIndex);
      }
    }
    return matchedAny;
  }

  walk(rootEntries, 0);
  return rows;
}

const errorMessage = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function isFileConflictError(error: unknown): boolean {
  return errorMessage(error).startsWith(FILE_CONFLICT_PREFIX);
}

export function formatSaveError(error: unknown): string {
  const message = errorMessage(error);
  if (message.startsWith(FILE_CONFLICT_PREFIX)) {
    return message.slice(FILE_CONFLICT_PREFIX.length).trim();
  }
  return message;
}

export function createFilesView(client: FilesViewClient) {
  const state = reactive({
    open: false,
    sidebarVisible: true,
    currentDir: '',
    parentDir: null as string | null,
    entries: [] as DirEntryItem[],
    truncated: false,
    dirLoading: false,
    dirError: '',
    showHidden: false,
    filter: '',
    expandedDirs: {} as Record<string, boolean>,
    childrenByDir: {} as Record<string, DirEntryItem[]>,
    loadingDirs: {} as Record<string, boolean>,
    handoffPath: null as string | null,
    selectedFile: null as string | null,
    fileContent: null as FileContent | null,
    fileLoading: false,
    fileError: '',
    markdownRaw: false,
    wrapLines: false,
    editing: false,
    draft: '',
    targetLocation: null as EditorTargetLocation | null,
    saving: false,
    saveError: '',
    saveConflict: false,
    savedAt: null as number | null,
  });

  let generation = 0;
  let dirRequest = 0;
  let fileRequest = 0;

  const canEdit = computed(() =>
    Boolean(state.fileContent && !state.fileContent.binary && !state.fileContent.truncated),
  );
  const dirty = computed(
    () => state.editing && state.fileContent !== null && state.draft !== state.fileContent.content,
  );

  const treeRows = computed(() =>
    flattenTreeRows(
      state.entries,
      state.expandedDirs,
      state.childrenByDir,
      state.loadingDirs,
      state.filter,
    ),
  );

  function resetEditState() {
    state.editing = false;
    state.draft = '';
    state.targetLocation = null;
    state.saving = false;
    state.saveError = '';
    state.saveConflict = false;
    state.savedAt = null;
  }

  function updateEntrySize(filePath: string, size: number) {
    state.entries = state.entries.map((entry) =>
      entry.path === filePath ? { ...entry, size } : entry,
    );
    const parent = parentDirOf(filePath);
    const children = state.childrenByDir[parent];
    if (children) {
      state.childrenByDir = {
        ...state.childrenByDir,
        [parent]: children.map((entry) => (entry.path === filePath ? { ...entry, size } : entry)),
      };
    }
  }

  function resetTree() {
    state.expandedDirs = {};
    state.childrenByDir = {};
    state.loadingDirs = {};
    state.filter = '';
  }

  function applyListing(listing: DirectoryListing) {
    state.currentDir = listing.path;
    state.parentDir = listing.parent;
    state.entries = listing.entries;
    state.truncated = listing.truncated;
    if (listing.handoffPath) {
      state.handoffPath = listing.handoffPath;
    } else {
      state.handoffPath = null;
    }
  }

  async function loadDir(path: string, keepExpanded = false): Promise<void> {
    const gen = generation;
    const req = ++dirRequest;
    state.dirLoading = true;
    state.dirError = '';
    if (!keepExpanded) {
      resetTree();
    }
    try {
      const listing = await client.listDir(path, state.showHidden);
      if (gen !== generation || req !== dirRequest) return;
      applyListing(listing);
      state.dirLoading = false;

      if (keepExpanded) {
        const expandedPaths = Object.keys(state.expandedDirs).filter((p) => state.expandedDirs[p]);
        await Promise.all(expandedPaths.map((sub) => loadSubdir(sub)));
      }
    } catch (error) {
      if (gen !== generation || req !== dirRequest) return;
      state.dirLoading = false;
      state.dirError = errorMessage(error);
    }
  }

  async function loadSubdir(dirPath: string): Promise<void> {
    const gen = generation;
    state.loadingDirs = { ...state.loadingDirs, [dirPath]: true };
    try {
      const listing = await client.listDir(dirPath, state.showHidden);
      if (gen !== generation) return;
      state.childrenByDir = { ...state.childrenByDir, [dirPath]: listing.entries };
    } catch {
      if (gen !== generation) return;
      state.childrenByDir = { ...state.childrenByDir, [dirPath]: [] };
    } finally {
      if (gen === generation) {
        const next = { ...state.loadingDirs };
        delete next[dirPath];
        state.loadingDirs = next;
      }
    }
  }

  async function selectFile(filePath: string): Promise<boolean> {
    const gen = generation;
    const req = ++fileRequest;
    resetEditState();
    state.selectedFile = filePath;
    state.fileLoading = true;
    state.fileError = '';
    state.markdownRaw = false;
    try {
      const loaded = await client.readFile(filePath);
      if (gen !== generation || req !== fileRequest) return false;
      state.fileContent = loaded;
      state.fileLoading = false;
      return true;
    } catch (error) {
      if (gen !== generation || req !== fileRequest) return false;
      state.fileContent = null;
      state.fileLoading = false;
      state.fileError = errorMessage(error);
      return false;
    }
  }

  function openBrowser(cwd: string, knownHandoffPath?: string) {
    generation += 1;
    resetTree();
    resetEditState();
    state.open = true;
    state.sidebarVisible = true;
    state.currentDir = cwd;
    state.parentDir = null;
    state.entries = [];
    state.handoffPath = knownHandoffPath ?? null;
    state.selectedFile = null;
    state.fileContent = null;
    state.fileError = '';
    state.fileLoading = false;
    state.markdownRaw = false;
    void loadDir(cwd);
  }

  function openHandoff(cwd: string, handoffPath: string) {
    generation += 1;
    resetTree();
    resetEditState();
    state.open = true;
    state.sidebarVisible = false;
    const baseDir = parentDirOf(handoffPath) || cwd;
    state.currentDir = baseDir;
    state.parentDir = null;
    state.entries = [];
    state.handoffPath = handoffPath;
    state.markdownRaw = false;
    void loadDir(baseDir);
    void selectFile(handoffPath);
  }

  async function openFileInEditor(
    cwd: string,
    filePath: string,
    location?: EditorTargetLocation | null,
    knownHandoffPath?: string,
  ): Promise<void> {
    generation += 1;
    const gen = generation;
    resetTree();
    resetEditState();
    state.open = true;
    state.sidebarVisible = false;
    const normalizedCwd = cwd.replace(/\/+$/, '');
    const insideCwd = Boolean(normalizedCwd && filePath.startsWith(`${normalizedCwd}/`));
    const baseDir = insideCwd ? cwd : parentDirOf(filePath) || cwd;
    state.currentDir = baseDir;
    state.parentDir = null;
    state.entries = [];
    state.handoffPath = knownHandoffPath ?? null;
    state.markdownRaw = false;
    if (baseDir) {
      void loadDir(baseDir);
    }
    const loaded = await selectFile(filePath);
    if (gen !== generation || !loaded || !canEdit.value) return;
    startEditing();
    state.targetLocation = location ?? null;
  }

  function navigateTo(dirPath: string) {
    if (!dirPath) return;
    void loadDir(dirPath);
  }

  function goUp() {
    if (state.parentDir) {
      void loadDir(state.parentDir);
    }
  }

  function toggleFolder(dirPath: string) {
    const currentlyExpanded = Boolean(state.expandedDirs[dirPath]);
    if (currentlyExpanded) {
      const next = { ...state.expandedDirs };
      delete next[dirPath];
      state.expandedDirs = next;
      return;
    }
    state.expandedDirs = { ...state.expandedDirs, [dirPath]: true };
    if (!state.childrenByDir[dirPath]) {
      void loadSubdir(dirPath);
    }
  }

  function toggleShowHidden() {
    state.showHidden = !state.showHidden;
    if (state.currentDir) {
      void loadDir(state.currentDir, true);
    }
  }

  function toggleSidebar() {
    state.sidebarVisible = !state.sidebarVisible;
  }

  function toggleMarkdownRaw() {
    state.markdownRaw = !state.markdownRaw;
  }

  function toggleWrapLines() {
    state.wrapLines = !state.wrapLines;
  }

  function openCurrentHandoff() {
    if (state.handoffPath) {
      void selectFile(state.handoffPath);
    }
  }

  function refresh() {
    if (state.currentDir) {
      void loadDir(state.currentDir, true);
    }
    if (state.selectedFile) {
      void selectFile(state.selectedFile);
    }
  }

  function startEditing() {
    if (!canEdit.value || !state.fileContent) return;
    state.draft = state.fileContent.content;
    state.editing = true;
    state.saveError = '';
    state.saveConflict = false;
    state.savedAt = null;
  }

  function updateDraft(value: string) {
    if (!state.editing) return;
    state.draft = value;
    if (!state.saveConflict) {
      state.saveError = '';
    }
    state.savedAt = null;
  }

  function cancelEditing() {
    resetEditState();
  }

  async function saveFile(force = false): Promise<boolean> {
    if (!state.editing || !state.fileContent || state.saving) return false;
    const gen = generation;
    const req = fileRequest;
    const targetPath = state.fileContent.path;
    const contentToSave = state.draft;
    const options: WriteFileOptions = force
      ? {}
      : {
          expectedModifiedMs: state.fileContent.modifiedMs,
          expectedSize: state.fileContent.size,
        };
    state.saving = true;
    state.saveError = '';
    try {
      const updated = await client.writeFile(targetPath, contentToSave, options);
      if (gen !== generation || req !== fileRequest || state.selectedFile !== targetPath) {
        return false;
      }
      state.fileContent = updated;
      state.draft = updated.content;
      state.saving = false;
      state.saveConflict = false;
      state.savedAt = Date.now();
      updateEntrySize(updated.path, updated.size);
      return true;
    } catch (error) {
      if (gen === generation && req === fileRequest) {
        state.saving = false;
        state.saveConflict = isFileConflictError(error);
        state.saveError = formatSaveError(error);
      }
      return false;
    }
  }

  async function reloadCurrentFile(): Promise<void> {
    if (!state.selectedFile) return;
    await selectFile(state.selectedFile);
  }

  function close() {
    generation += 1;
    state.open = false;
    resetTree();
    resetEditState();
    state.selectedFile = null;
    state.fileContent = null;
    state.fileError = '';
    state.dirError = '';
  }

  return {
    state,
    treeRows,
    canEdit,
    dirty,
    openBrowser,
    openHandoff,
    openFileInEditor,
    navigateTo,
    goUp,
    toggleFolder,
    selectFile,
    toggleShowHidden,
    toggleSidebar,
    toggleMarkdownRaw,
    toggleWrapLines,
    openCurrentHandoff,
    startEditing,
    updateDraft,
    cancelEditing,
    saveFile,
    reloadCurrentFile,
    refresh,
    close,
  };
}

export type FilesView = ReturnType<typeof createFilesView>;
