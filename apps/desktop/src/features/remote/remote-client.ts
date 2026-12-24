import { invoke } from '@tauri-apps/api/core';
import type { RemoteStatus, RemoteWindowSummary } from './remote.ts';

export const REMOTE_STATUS_EVENT = 'zu-term://remote-status';

export const remoteClient = {
  status: () => invoke<RemoteStatus>('remote_status'),
  configure: (input: {
    serverUrl: string;
    deviceToken?: string | null;
    enabled: boolean;
    keepAwake: boolean;
  }) =>
    invoke<RemoteStatus>('remote_configure', {
      serverUrl: input.serverUrl,
      deviceToken: input.deviceToken ?? null,
      enabled: input.enabled,
      keepAwake: input.keepAwake,
    }),
  disconnect: () => invoke<RemoteStatus>('remote_disconnect'),
  authorizeClient: (fingerprint: string, allow: boolean) =>
    invoke<RemoteStatus>('remote_authorize_client', { fingerprint, allow }),
  revokeClient: (fingerprint: string) =>
    invoke<RemoteStatus>('remote_revoke_client', { fingerprint }),
  setKeepAwake: (keepAwake: boolean) =>
    invoke<RemoteStatus>('remote_set_keep_awake', { keepAwake }),
  publishWindow: (summary: RemoteWindowSummary) =>
    invoke<void>('remote_publish_window', { summary }),
  notifyAttention: (input: {
    workspaceName: string | null;
    paneId: string;
    paneTitle: string;
    kind: 'done' | 'bell' | 'notification';
    message?: string;
  }) =>
    invoke<void>('remote_notify_attention', {
      workspaceName: input.workspaceName,
      paneId: input.paneId,
      paneTitle: input.paneTitle,
      kind: input.kind,
      message: input.message ?? null,
    }),
};
