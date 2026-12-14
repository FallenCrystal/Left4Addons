import { useState, type FormEvent } from 'react';
import { Lock, Moon, Server, Sun } from 'lucide-react';
import { formatErrorMessage, loginAdmin, type AdminLoginResponse } from '../api';
import { Button, Callout, IconButton, TextField } from '../../src/components/m3/primitives';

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
      const res = await loginAdmin(username.trim(), password);
      onLoggedIn(res);
    } catch (err) {
      setError(formatErrorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="cat-login-shell">
      <form className="l4a-section-card cat-login-card" onSubmit={(e) => void handleSubmit(e)}>
        <div className="l4a-row-wrap cat-between">
          <div className="cat-brand">
            <div className="cat-brand-mark">
              <Server size={18} />
            </div>
            <div>
              <h1 className="md-title-large">Left4Addons Catalog</h1>
              <p className="md-body-small cat-muted">SteamKit CM 缓存控制台</p>
            </div>
          </div>
          <IconButton
            variant="outlined"
            size="sm"
            label="切换深浅色主题"
            onClick={onToggleTheme}
          >
            {theme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}
          </IconButton>
        </div>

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
