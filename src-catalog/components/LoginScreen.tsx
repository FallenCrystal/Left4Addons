import { useState, type FormEvent } from 'react';
import { Lock } from 'lucide-react';
import { formatErrorMessage, loginAdmin, type AdminLoginResponse } from '../api';
import { Button, Callout, TextField } from '../../src/components/m3/primitives';
import { BrandThemeHeader } from './shared/ui';

export interface LoginScreenProps {
  theme: 'dark' | 'light';
  onToggleTheme: () => void;
  onLoggedIn: (session: AdminLoginResponse) => void;
}

export function LoginScreen({ theme, onToggleTheme, onLoggedIn }: LoginScreenProps) {
  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!username.trim() || !password) return;
    setSubmitting(true);
    setError(null);
    try {
      onLoggedIn(await loginAdmin(username.trim(), password));
    } catch (err) {
      setError(formatErrorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="cat-login-shell">
      <form className="l4a-section-card cat-login-card" onSubmit={(e) => void handleSubmit(e)}>
        <BrandThemeHeader
          title="Left4Addons Catalog"
          subtitle="SteamKit CM 缓存控制台"
          heading
          theme={theme}
          onToggleTheme={onToggleTheme}
        />

        {error && (
          <Callout tone="error" role="alert">
            <span className="md-body-small">{error}</span>
          </Callout>
        )}

        <TextField
          id="cat-login-user"
          label="管理员账号"
          autoComplete="username"
          value={username}
          onChange={(e) => setUsername(e.target.value)}
          required
        />

        <TextField
          id="cat-login-pass"
          label="管理员密码"
          type="password"
          autoComplete="current-password"
          placeholder="请查看 catalog.toml 中的 [admin].password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          required
        />

        <Button
          type="submit"
          variant="filled"
          icon={<Lock size={15} />}
          disabled={submitting || !username.trim() || !password}
        >
          {submitting ? '正在验证会话…' : '登录控制台'}
        </Button>

        <p className="md-body-small cat-muted">
          首次启动会自动生成 <code className="md-mono">catalog.toml</code>{' '}
          配置文件并写入随机管理员密码，登录后可在系统设置中随时修改。
        </p>
      </form>
    </div>
  );
}
