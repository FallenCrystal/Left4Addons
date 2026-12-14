import type { SteamConnectionState, WorkshopItemStatus } from '../../api';

export type BadgeTone = 'success' | 'warning' | 'danger' | 'info';

export function connectionTone(state: SteamConnectionState): BadgeTone {
  switch (state) {
    case 'connected':
      return 'success';
    case 'error':
      return 'danger';
    default:
      return 'warning';
  }
}

export function itemStatusTone(status: WorkshopItemStatus): BadgeTone {
  switch (status) {
    case 'active':
      return 'success';
    case 'removed':
      return 'danger';
    default:
      return 'warning';
  }
}
