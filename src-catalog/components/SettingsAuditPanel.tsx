import { useEffect, useState, type FormEvent } from 'react';
import { FileText, KeyRound, RefreshCw, Server } from 'lucide-react';
import {
  changeAdminPassword,
  formatErrorMessage,
  formatTimestamp,
  getAuditLogs,
  type AuditLogEntry,
  type CatalogOverviewResponse,
} from '../api';
import { Button, KvGrid, TextField } from '../../src/components/m3/primitives';
import { CatalogPageHeader } from './shared/CatalogPageHeader';

export interface SettingsAuditPanelProps {
  overview: CatalogOverviewResponse;
  onInspectItem: (workshopId: string) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function SettingsAuditPanel({
  overview,
  onInspectItem,
  onNotify,
}: SettingsAuditPanelProps) {
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [savingPw, setSavingPw] = useState(false);

  const [logs, setLogs] = useState<AuditLogEntry[]>([]);
  const [loadingLogs, setLoadingLogs] = useState(true);
  const [reloadTick, setReloadTick] = useState(0);

  const reloadLogs = () => {
    setLoadingLogs(true);
    setReloadTick((n) => n + 1);
  };

  useEffect(() => {
    let cancelled = false;
    void getAuditLogs(200)
      .then((list) => {
        if (!cancelled) setLogs(list);
      })
      .catch((err) => {
        if (!cancelled) onNotify(formatErrorMessage(err), 'error');
      })
      .finally(() => {
        if (!cancelled) setLoadingLogs(false);
      });
    return () => {
      cancelled = true;
    };
  }, [onNotify, reloadTick]);

  const handlePasswordSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (newPassword.trim().length < 8) {
      onNotify('新密码长度至少需要 8 个字符', 'error');
      return;
    }
    setSavingPw(true);
    try {
      await changeAdminPassword(currentPassword, newPassword);
      setCurrentPassword('');
      setNewPassword('');
      reloadLogs();
      onNotify('管理员密码已更新并同步写入 catalog.toml');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setSavingPw(false);
    }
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
        <section className="l4a-section-card">
          <h3 className="md-title-medium l4a-row-wrap">
            <Server size={16} />
            <span>实例运行路径</span>
          </h3>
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
        </section>

        <section className="l4a-section-card">
          <h3 className="md-title-medium l4a-row-wrap">
            <KeyRound size={16} />
            <span>修改控制台管理员密码</span>
          </h3>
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
        </section>
      </div>

      <section className="l4a-section-card">
        <h3 className="md-title-medium l4a-row-wrap">
          <FileText size={16} />
          <span>审计事件记录 ({logs.length})</span>
        </h3>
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
                        <span className="md-pill" data-tone="secondary">
                          {entry.action}
                        </span>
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
      </section>
    </>
  );
}
