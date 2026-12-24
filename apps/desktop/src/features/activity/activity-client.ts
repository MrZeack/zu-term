import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ALERT_EVENT, type ActivityItem, type AllowEntry, type AllowInput } from './activity.ts';

export const activityClient = {
  /// Recent commands of this window's terminals (oldest first).
  list: () => invoke<ActivityItem[]>('command_activity'),
  onAlert: (handler: (item: ActivityItem) => void) =>
    listen<ActivityItem>(ALERT_EVENT, (event) => handler(event.payload)),
  allowlist: () => invoke<AllowEntry[]>('allowlist_list'),
  allow: (input: AllowInput) => invoke<AllowEntry>('allowlist_add', { input }),
  unallow: (id: number) => invoke<void>('allowlist_remove', { id }),
};
