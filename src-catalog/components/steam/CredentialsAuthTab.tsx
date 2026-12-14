import { useState, type FormEvent } from 'react';
import { ShieldCheck } from 'lucide-react';
import type { SteamAuthFlowStatus } from '../../api';

export interface CredentialsAuthTabProps {
  flow?: SteamAuthFlowStatus;
  busy: boolean;
  onStartCredentials: (accountName: string, password: string) => Promise<void>;
  onSubmitGuard: (flowId: string, code: string) => Promise<void>;
}

export function CredentialsAuthTab({
  flow,
  busy,
  onStartCredentials,
  onSubmitGuard,
}: CredentialsAuthTabProps) {
  const [accountName, setAccountName] = useState('');
  const [password, setPassword] = useState('');
  const [guardCode, setGuardCode] = useState('');

  const handleStartCredentials = async (e: FormEvent) => {
    e.preventDefault();
    if (!accountName.trim() || !password) return;
    await onStartCredentials(accountName.trim(), password);
    setPassword('');
  };

  const handleSubmitGuard = async (e: FormEvent) => {
    e.preventDefault();
    if (!flow || !guardCode.trim()) return;
    await onSubmitGuard(flow.flowId, guardCode.trim());
    setGuardCode('');
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16, maxWidth: 480 }}>
      <form
        onSubmit={(e) => void handleStartCredentials(e)}
        style={{ display: 'flex', flexDirection: 'column', gap: 12 }}
      >
        <div className="cat-field">
          <label className="cat-label">Steam 登录用户名</label>
          <input
            className="cat-input cat-mono"
            value={accountName}
            onChange={(e) => setAccountName(e.target.value)}
            placeholder="Steam 账号名 (非昵称)"
            required
          />
        </div>
        <div className="cat-field">
          <label className="cat-label">Steam 密码</label>
          <input
            type="password"
            className="cat-input"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="仅用于向 Steam CM 换取 Refresh Token，落盘不保存明文密码"
            required
          />
        </div>
        <button
          type="submit"
          className="cat-btn cat-btn-primary"
          style={{ alignSelf: 'flex-start' }}
          disabled={busy || !accountName.trim() || !password}
        >
          <ShieldCheck size={15} />
          <span>发起账号认证</span>
        </button>
      </form>

      {flow?.kind === 'credentials' && flow.state === 'authenticating' && (
        <div className="cat-banner">正在验证 Steam 登录。如手机 Steam App 收到确认请求，请在手机上批准。</div>
      )}
      {flow?.kind === 'credentials' && flow.state === 'waiting_for_code' && (
        <form
          onSubmit={(e) => void handleSubmitGuard(e)}
          className="cat-banner"
          style={{ flexDirection: 'column', alignItems: 'stretch' }}
        >
          <div>
            <strong>等待 Steam Guard 验证：</strong>{' '}
            {flow.codePrompt ?? '请在手机 Steam App 点击确认，或在下方输入邮箱/令牌 5 位验证码'}
          </div>
          <div className="cat-row">
            <input
              className="cat-input cat-mono"
              placeholder="输入 5 位 Steam Guard 验证码"
              value={guardCode}
              onChange={(e) => setGuardCode(e.target.value)}
            />
            <button
              type="submit"
              className="cat-btn cat-btn-primary"
              disabled={busy || !guardCode.trim()}
            >
              提交验证码
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
