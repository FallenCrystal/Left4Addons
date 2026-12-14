import { QrCode } from 'lucide-react';
import type { SteamAuthFlowStatus } from '../../api';
import { Button, KvGrid } from '../../../src/components/m3/primitives';

export interface QrAuthTabProps {
  flow?: SteamAuthFlowStatus;
  flowActive: boolean;
  busy: boolean;
  onStartQr: () => Promise<void>;
}

export function QrAuthTab({ flow, flowActive, busy, onStartQr }: QrAuthTabProps) {
  return (
    <div className="l4a-row-wrap" style={{ alignItems: 'flex-start', gap: 24 }}>
      <div className="cat-stack" style={{ maxWidth: 420 }}>
        <p className="md-body-small cat-muted">
          使用手机 Steam App 扫描二维码即可直接签发持久化的 CM Refresh Token，无需在服务器输入账号密码。
        </p>
        <div>
          <Button
            variant="filled"
            icon={<QrCode size={15} />}
            disabled={busy}
            onClick={() => void onStartQr()}
          >
            {flow?.kind === 'qr' && flowActive ? '刷新登录二维码' : '生成 Steam 登录二维码'}
          </Button>
        </div>
        {flow?.kind === 'qr' && flow.challengeUrl && (
          <KvGrid
            style={{ gridTemplateColumns: '1fr' }}
            items={[
              {
                key: 'challenge',
                label: `挑战链接 (状态: ${flow.state})`,
                value: flow.challengeUrl,
                mono: true,
                selectable: true,
              },
            ]}
          />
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
