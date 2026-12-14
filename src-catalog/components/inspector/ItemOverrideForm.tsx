import { useState, type FormEvent } from 'react';
import { Lock } from 'lucide-react';
import {
  parseWorkshopIdsInput,
  type AdminItemOverrideRequest,
  type WorkshopItemRecord,
  type WorkshopItemStatus,
} from '../../api';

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
    <form
      onSubmit={(e) => void handleSubmit(e)}
      className="cat-card"
      style={{ padding: 14 }}
    >
      <h4 className="cat-card-title" style={{ fontSize: 13.5 }}>
        <Lock size={14} />
        <span>管理员手动覆写与状态锁定</span>
      </h4>
      <div className="cat-row">
        <div className="cat-field">
          <label className="cat-label">状态</label>
          <select
            className="cat-select"
            value={ovStatus}
            onChange={(e) => setOvStatus(e.target.value as WorkshopItemStatus)}
          >
            <option value="active">active</option>
            <option value="removed">removed</option>
            <option value="private_or_unavailable">private_or_unavailable</option>
          </select>
        </div>
        <div className="cat-field" style={{ flex: 2 }}>
          <label className="cat-label">标题覆写</label>
          <input
            className="cat-input"
            value={ovTitle}
            onChange={(e) => setOvTitle(e.target.value)}
          />
        </div>
      </div>
      <div className="cat-field">
        <label className="cat-label">备用直链覆写 (file_url)</label>
        <input
          className="cat-input cat-mono"
          value={ovFileUrl}
          onChange={(e) => setOvFileUrl(e.target.value)}
          placeholder="https://..."
        />
      </div>
      <div className="cat-field">
        <label className="cat-label">前置依赖 ID 列表 (逗号分隔)</label>
        <input
          className="cat-input cat-mono"
          value={ovDepsText}
          onChange={(e) => setOvDepsText(e.target.value)}
          placeholder="2814105100, ..."
        />
      </div>
      <div className="cat-field">
        <label className="cat-label">覆写原因 (写入审计日志)</label>
        <input
          className="cat-input"
          value={ovReason}
          onChange={(e) => setOvReason(e.target.value)}
          placeholder="如：上游误删，锁定历史元数据与依赖边"
        />
      </div>
      <button
        type="submit"
        className="cat-btn cat-btn-primary cat-btn-sm"
        style={{ alignSelf: 'flex-start' }}
        disabled={busy}
      >
        <Lock size={13} />
        <span>保存并锁定覆写</span>
      </button>
    </form>
  );
}
