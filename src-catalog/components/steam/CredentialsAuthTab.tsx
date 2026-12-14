import { useState, type FormEvent } from 'react';
import { ShieldCheck } from 'lucide-react';
import type { SteamAuthFlowStatus } from '../../api';
import { Button, Callout, TextField } from '../../../src/components/m3/primitives';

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
    <div className="cat-stack" style={{ gap: 16, maxWidth: 480 }}>
      <form onSubmit={(e) => void handleStartCredentials(e)} className="cat-stack">
        <TextField
          label="Steam 登录用户名"
          className="md-mono"
          value={accountName}
          onChange={(e) => setAccountName(e.target.value)}
          placeholder="Steam 账号名 (非昵称)"
          required
        />
        <TextField
          label="Steam 密码"
          type="password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          placeholder="仅用于向 Steam CM 换取 Refresh Token，落盘不保存明文密码"
          required
        />
        <div>
          <Button
            type="submit"
            variant="filled"
            icon={<ShieldCheck size={15} />}
            disabled={busy || !accountName.trim() || !password}
          >
            发起账号认证
          </Button>
        </div>
      </form>

      {flow?.kind === 'credentials' && flow.state === 'authenticating' && (
        <Callout>
          <span className="md-body-small">
            正在验证 Steam 登录。如手机 Steam App 收到确认请求，请在手机上批准。
          </span>
        </Callout>
      )}
      {flow?.kind === 'credentials' && flow.state === 'waiting_for_code' && (
        <form onSubmit={(e) => void handleSubmitGuard(e)}>
          <Callout>
            <div className="cat-stack" style={{ width: '100%' }}>
              <div className="md-body-small">
                <strong>等待 Steam Guard 验证：</strong>{' '}
                {flow.codePrompt ?? '请在手机 Steam App 点击确认，或在下方输入邮箱/令牌 5 位验证码'}
              </div>
              <div className="l4a-row-wrap" style={{ alignItems: 'flex-end' }}>
                <div style={{ flex: 1 }}>
                  <TextField
                    label="Steam Guard 验证码"
                    className="md-mono"
                    placeholder="输入 5 位 Steam Guard 验证码"
                    value={guardCode}
                    onChange={(e) => setGuardCode(e.target.value)}
                  />
                </div>
                <Button type="submit" variant="filled" disabled={busy || !guardCode.trim()}>
                  提交验证码
                </Button>
              </div>
            </div>
          </Callout>
        </form>
      )}
    </div>
  );
}
