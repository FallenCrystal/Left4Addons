import { useState, type FormEvent } from 'react';
import { KeyRound } from 'lucide-react';

export interface RefreshTokenTabProps {
  busy: boolean;
  onSaveToken: (accountName: string, refreshToken: string) => Promise<void>;
}

export function RefreshTokenTab({ busy, onSaveToken }: RefreshTokenTabProps) {
  const [tokenAccount, setTokenAccount] = useState('');
  const [refreshToken, setRefreshToken] = useState('');

  const handleSaveToken = async (e: FormEvent) => {
    e.preventDefault();
    if (!tokenAccount.trim() || !refreshToken.trim()) return;
    await onSaveToken(tokenAccount.trim(), refreshToken.trim());
    setRefreshToken('');
  };

  return (
    <form
      onSubmit={(e) => void handleSaveToken(e)}
      style={{ display: 'flex', flexDirection: 'column', gap: 12, maxWidth: 520 }}
    >
      <div className="cat-field">
        <label className="cat-label">Steam 登录账号名</label>
        <input
          className="cat-input cat-mono"
          value={tokenAccount}
          onChange={(e) => setTokenAccount(e.target.value)}
          placeholder="例如 my_steam_account"
          required
        />
      </div>
      <div className="cat-field">
        <label className="cat-label">Steam CM Refresh Token (JWT)</label>
        <textarea
          className="cat-textarea cat-mono"
          value={refreshToken}
          onChange={(e) => setRefreshToken(e.target.value)}
          placeholder="eyAidHlwIjogIkpXVCIsICJhbGciOiAiRWREU0EiIH0..."
          required
        />
      </div>
      <button
        type="submit"
        className="cat-btn cat-btn-primary"
        style={{ alignSelf: 'flex-start' }}
        disabled={busy || !tokenAccount.trim() || !refreshToken.trim()}
      >
        <KeyRound size={15} />
        <span>验证并保存 Token</span>
      </button>
    </form>
  );
}
