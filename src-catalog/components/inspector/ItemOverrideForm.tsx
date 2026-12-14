import { useState, type FormEvent } from 'react';
import { Lock } from 'lucide-react';
import {
  parseWorkshopIdsInput,
  type AdminItemOverrideRequest,
  type WorkshopItemRecord,
  type WorkshopItemStatus,
} from '../../api';
import { Button, Select, TextField } from '../../../src/components/m3/primitives';

const OVERRIDE_STATUS_OPTIONS: { value: WorkshopItemStatus; label: string }[] = [
  { value: 'active', label: 'active' },
  { value: 'removed', label: 'removed' },
  { value: 'private_or_unavailable', label: 'private_or_unavailable' },
];

export interface ItemOverrideFormProps {
  item: WorkshopItemRecord;
  busy: boolean;
  onSubmit: (payload: AdminItemOverrideRequest) => Promise<void>;
}

export function ItemOverrideForm({ item, busy, onSubmit }: ItemOverrideFormProps) {
  const [ovStatus, setOvStatus] = useState<WorkshopItemStatus>(item.status);
  const [ovTitle, setOvTitle] = useState(item.title);
  const [ovFileUrl, setOvFileUrl] = useState(item.fileUrl ?? '');
  const [ovDepsText, setOvDepsText] = useState(
    item.dependencies.map((d) => d.workshopId).join(', '),
  );
  const [ovReason, setOvReason] = useState('');

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const depIds = parseWorkshopIdsInput(ovDepsText);
    const fileUrl = ovFileUrl.trim();
    await onSubmit({
      status: ovStatus,
      title: ovTitle.trim() || undefined,
      fileUrl: fileUrl === (item.fileUrl ?? '') ? undefined : fileUrl,
      previewUrl: item.previewUrl?.trim() || undefined,
      dependencies: depIds.map((id) => ({ workshopId: id, required: true })),
      reason: ovReason.trim() || '控制台管理员手动覆写',
    });
  };

  return (
    <form onSubmit={(e) => void handleSubmit(e)} className="l4a-filter-box">
      <h4 className="md-title-small l4a-row-wrap">
        <Lock size={14} />
        <span>管理员手动覆写与状态锁定</span>
      </h4>
      <div className="l4a-row-wrap" style={{ alignItems: 'flex-end' }}>
        <Select<WorkshopItemStatus>
          label="状态"
          value={ovStatus}
          options={OVERRIDE_STATUS_OPTIONS}
          onChange={setOvStatus}
        />
        <div style={{ flex: 2, minWidth: 200 }}>
          <TextField
            label="标题覆写"
            value={ovTitle}
            onChange={(e) => setOvTitle(e.target.value)}
          />
        </div>
      </div>
      <TextField
        label="备用直链覆写 (file_url)"
        className="md-mono"
        value={ovFileUrl}
        onChange={(e) => setOvFileUrl(e.target.value)}
        placeholder="https://..."
      />
      <TextField
        label="前置依赖 ID 列表 (逗号分隔)"
        className="md-mono"
        value={ovDepsText}
        onChange={(e) => setOvDepsText(e.target.value)}
        placeholder="2814105100, ..."
      />
      <TextField
        label="覆写原因 (写入审计日志)"
        value={ovReason}
        onChange={(e) => setOvReason(e.target.value)}
        placeholder="如：上游误删，锁定历史元数据与依赖边"
      />
      <div>
        <Button type="submit" variant="filled" size="sm" icon={<Lock size={13} />} disabled={busy}>
          保存并锁定覆写
        </Button>
      </div>
    </form>
  );
}
