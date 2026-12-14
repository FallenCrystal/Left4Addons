import { useTranslation } from 'react-i18next';
import { FolderInput, Layers, Power, PowerOff, X } from 'lucide-react';
import { Button, IconButton } from '../../m3/primitives';

export function ExplorerBatchBar({
  selectedCount,
  selectedLoadingCount,
  batchEnableConflictsSingle,
  canBatchRemoveFromFolder,
  busy,
  onSelectAll,
  onOpenMoveDialog,
  onRemoveFromFolder,
  onBulkToggle,
  onCreateBundle,
  onClose,
}: {
  selectedCount: number;
  selectedLoadingCount: number;
  batchEnableConflictsSingle: boolean;
  canBatchRemoveFromFolder: boolean;
  busy: boolean;
  onSelectAll: () => void;
  onOpenMoveDialog: () => void;
  onRemoveFromFolder: () => void;
  onBulkToggle: (enabled: boolean) => void;
  onCreateBundle: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="l4a-batch-bar" style={{ margin: 0 }}>
      <span className="md-label-large">
        {t('common.selected', { count: selectedCount })}
      </span>
      <Button variant="text" size="sm" onClick={onSelectAll}>
        {t('library.selectAll')}
      </Button>
      <div className="l4a-spacer" />
      <Button
        variant="text"
        size="sm"
        disabled={busy || selectedCount === 0}
        icon={<FolderInput size={14} />}
        onClick={onOpenMoveDialog}
      >
        {t('organize.moveToFolder')}
      </Button>
      {canBatchRemoveFromFolder && (
        <Button
          variant="text"
          size="sm"
          disabled={busy || selectedCount === 0}
          icon={<X size={14} />}
          onClick={onRemoveFromFolder}
        >
          {t('organize.removeFromFolder')}
        </Button>
      )}
      <Button
        variant="text"
        size="sm"
        disabled={busy || selectedLoadingCount === 0 || batchEnableConflictsSingle}
        icon={<Power size={14} />}
        onClick={() => onBulkToggle(true)}
      >
        {t('common.enable')}
      </Button>
      <Button
        variant="text"
        size="sm"
        disabled={busy || selectedLoadingCount === 0}
        icon={<PowerOff size={14} />}
        onClick={() => onBulkToggle(false)}
      >
        {t('common.disable')}
      </Button>
      <Button
        variant="text"
        size="sm"
        disabled={busy || selectedCount === 0}
        icon={<Layers size={14} />}
        onClick={onCreateBundle}
      >
        {t('library.createBundle')}
      </Button>
      <IconButton size="sm" label={t('common.close')} onClick={onClose}>
        <X size={15} />
      </IconButton>
    </div>
  );
}
