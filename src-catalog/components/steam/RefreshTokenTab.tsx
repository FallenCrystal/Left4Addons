import { useState, type FormEvent } from 'react';
import { KeyRound } from 'lucide-react';
import { Button, TextAreaField, TextField } from '../../../src/components/m3/primitives';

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
    <form onSubmit={(e) => void handleSaveToken(e)} className="cat-stack" style={{ maxWidth: 520 }}>
      <TextField
        label="Steam 登录账号名"
        className="md-mono"
        value={tokenAccount}
        onChange={(e) => setTokenAccount(e.target.value)}
        placeholder="例如 my_steam_account"
        required
      />
      <TextAreaField
        label="Steam CM Refresh Token (JWT)"
        className="md-mono"
        rows={4}
        value={refreshToken}
        onChange={(e) => setRefreshToken(e.target.value)}
        placeholder="eyAidHlwIjogIkpXVCIsICJhbGciOiAiRWREU0EiIH0..."
        required
      />
      <div>
        <Button
          type="submit"
          variant="filled"
          icon={<KeyRound size={15} />}
          disabled={busy || !tokenAccount.trim() || !refreshToken.trim()}
        >
          验证并保存 Token
        </Button>
      </div>
    </form>
  );
}
