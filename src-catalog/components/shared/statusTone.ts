import type { SteamConnectionState, WorkshopItemStatus } from '../../api';

export type PillTone = 'primary' | 'secondary' | 'tertiary' | 'error' | 'surface';

export function connectionTone(state: SteamConnectionState): PillTone {
  switch (state) {
    case 'connected':
      return 'primary';
    case 'error':
      return 'error';
    default:
      return 'tertiary';
  }
}

export function itemStatusTone(status: WorkshopItemStatus): PillTone {
  switch (status) {
    case 'active':
      return 'primary';
    case 'removed':
      return 'error';
    default:
      return 'tertiary';
  }
}
