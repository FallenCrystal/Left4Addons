import { useCallback, useState, type FormEvent } from 'react';
import { FileText, KeyRound, RefreshCw, Server } from 'lucide-react';
import {
  changeAdminPassword,
  formatTimestamp,
  getAuditLogs,
  type CatalogOverviewResponse,
} from '../api';
import { Button, KvGrid, TextField } from '../../src/components/m3/primitives';
import { CatalogPageHeader, SectionCard, StatusPill } from './shared/ui';
import { useBusyAction, useReloadableQuery, type NotifyFn } from './shared/hooks';

export interface SettingsAuditPanelProps {
  overview: CatalogOverviewResponse;
  onInspectItem: (workshopId: string) => void;
  onNotify: NotifyFn;
}

export function SettingsAuditPanel({
  overview,
  onInspectItem,
  onNotify,
}: SettingsAuditPanelProps) {
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const { busy: savingPw, run } = useBusyAction(onNotify);

  const fetchLogs = useCallback(() => getAuditLogs(200), []);
  const { data: loadedLogs, loading: loadingLogs, reload: reloadLogs } = useReloadableQuery(
    fetchLogs,
    onNotify,
  );
  const logs = loadedLogs ?? [];

  const handlePasswordSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (newPassword.trim().length < 8) {
      onNotify('新密码长度至少需要 8 个字符', 'error');
      return;
    }
    await run(async () => {
      await changeAdminPassword(currentPassword, newPassword);
      setCurrentPassword('');
      setNewPassword('');
      reloadLogs();
    }, '管理员密码已更新并同步写入 catalog.toml');
  };

  return (
    <>
      <CatalogPageHeader
        title="管理员账号、配置与审计日志"
        description={
          <>
            管理 <code className="md-mono">catalog.toml</code> 持久化配置、修改控制台管理员密码并审阅关键运维事件。
          </>
        }
        actions={
          <Button
            variant="tonal"
            icon={<RefreshCw size={14} className={loadingLogs ? 'md-spin' : undefined} />}
            onClick={reloadLogs}
          >
            刷新日志
          </Button>
        }
      />

      <div className="cat-grid-2">
        <SectionCard title="实例运行路径" icon={<Server size={16} />}>
          <KvGrid
            style={{ gridTemplateColumns: '1fr' }}
            items={[
              { key: 'bind', label: '监听地址 (server.bind)', value: overview.bindAddr, mono: true },
              {
                key: 'config',
                label: '配置文件路径 (--config)',
                value: overview.configPath ?? '(内存测试模式)',
                mono: true,
              },
              {
                key: 'db',
                label: 'SQLite 数据库路径 (server.db_path)',
                value: overview.dbPath,
                mono: true,
              },
            ]}
          />
        </SectionCard>

        <SectionCard title="修改控制台管理员密码" icon={<KeyRound size={16} />}>
          <form onSubmit={(e) => void handlePasswordSubmit(e)} className="cat-stack">
            <TextField
              label="当前密码"
              type="password"
              autoComplete="current-password"
              value={currentPassword}
              onChange={(e) => setCurrentPassword(e.target.value)}
              required
            />
            <TextField
              label="新密码 (至少 8 位，保存至 catalog.toml)"
              type="password"
              autoComplete="new-password"
              minLength={8}
              value={newPassword}
              onChange={(e) => setNewPassword(e.target.value)}
              required
            />
            <div>
              <Button
                type="submit"
                variant="filled"
                icon={<KeyRound size={14} />}
                disabled={savingPw || !currentPassword || newPassword.length < 8}
              >
                {savingPw ? '正在更新…' : '更新密码'}
              </Button>
            </div>
          </form>
        </SectionCard>
      </div>

      <SectionCard title={`审计事件记录 (${logs.length})`} icon={<FileText size={16} />}>
        <div className="cat-table-wrap">
          <table className="cat-table">
            <thead>
              <tr>
                <th>时间</th>
                <th>操作人</th>
                <th>事件类型</th>
                <th>Workshop ID</th>
                <th>说明</th>
              </tr>
            </thead>
            <tbody>
              {logs.length === 0 ? (
                <tr>
                  <td colSpan={5} className="cat-table-empty">
                    暂无审计事件
                  </td>
                </tr>
              ) : (
                logs.map((entry) => {
                  const wid = entry.workshopId;
                  return (
                    <tr key={entry.id}>
                      <td className="md-body-small" style={{ whiteSpace: 'nowrap' }}>
                        {formatTimestamp(entry.createdAt)}
                      </td>
                      <td className="md-mono md-body-small">{entry.actor}</td>
                      <td>
                        <StatusPill tone="secondary">{entry.action}</StatusPill>
                      </td>
                      <td className="md-mono">
                        {wid ? (
                          <Button variant="outlined" size="sm" onClick={() => onInspectItem(wid)}>
                            #{wid}
                          </Button>
                        ) : (
                          '—'
                        )}
                      </td>
                      <td className="md-body-small">{entry.reason}</td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      </SectionCard>
    </>
  );
}
