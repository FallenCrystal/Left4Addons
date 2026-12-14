import { QrCode } from 'lucide-react';
import type { SteamAuthFlowStatus } from '../../api';

export interface QrAuthTabProps {
  flow?: SteamAuthFlowStatus;
  flowActive: boolean;
  busy: boolean;
  onStartQr: () => Promise<void>;
}

export function QrAuthTab({ flow, flowActive, busy, onStartQr }: QrAuthTabProps) {
  return (
    <div className="cat-row" style={{ alignItems: 'flex-start', gap: 24 }}>
      <div style={{ display: 'flex', flexDirection: 'column', gap: 12, maxWidth: 420 }}>
        <p style={{ margin: 0, color: 'var(--cat-text-muted)', fontSize: 13 }}>
          使用手机 Steam App 扫描二维码即可直接签发持久化的 CM Refresh Token，无需在服务器输入账号密码。
        </p>
        <button
          type="button"
          className="cat-btn cat-btn-primary"
          style={{ alignSelf: 'flex-start' }}
          disabled={busy}
          onClick={() => void onStartQr()}
        >
          <QrCode size={15} />
          <span>{flow?.kind === 'qr' && flowActive ? '刷新登录二维码' : '生成 Steam 登录二维码'}</span>
        </button>
        {flow?.kind === 'qr' && flow.challengeUrl && (
          <div className="cat-kv">
            <span className="cat-kv-k">挑战链接 (状态: {flow.state})</span>
            <span className="cat-kv-v cat-mono" style={{ fontSize: 11.5 }}>
              {flow.challengeUrl}
            </span>
          </div>
        )}
      </div>

      {flow?.kind === 'qr' && flow.qrSvg && (
        <div
          className="cat-qr-box"
          aria-label="Steam 登录二维码"
          dangerouslySetInnerHTML={{ __html: flow.qrSvg }}
        />
      )}
    </div>
  );
}
