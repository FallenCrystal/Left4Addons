import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Copy, ExternalLink } from 'lucide-react';
import type { AddonSummary } from '../../../api/ipc';
import type { resolveLibraryAddonDetailFilter } from '../../../utils/contentFilter';
import { formatBytes, formatTimestamp } from '../../../utils/format';
import { Button, IconButton } from '../../m3/primitives';

function isHttpUrl(value: string): boolean {
  return /^https?:\/\/\S+$/i.test(value.trim());
}

function isZeroContentFlag(key: string, value: string): boolean {
  return key.startsWith('addoncontent_') && value.trim() === '0';
}

export interface AddonDetailKvGridProps {
  addon: AddonSummary;
  displayName: string;
  workshopTitle?: string;
  addonInfoTitle?: string;
  activeFingerprint?: string;
  redactText: boolean;
  onCopy: (text: string) => void;
}

export function AddonDetailKvGrid({
  addon,
  displayName,
  workshopTitle,
  addonInfoTitle,
  activeFingerprint,
  redactText,
  onCopy,
}: AddonDetailKvGridProps) {
  const { t } = useTranslation();

  return (
    <div className="l4a-kv-grid">
      <div className="l4a-kv-item">
        <span className="l4a-kv-label">{t('detail.author')}</span>
        <span className="l4a-kv-value">
          {redactText ? t('filter.redactedAuthor') : addon.author || t('common.unknown')}
        </span>
      </div>
      <div className="l4a-kv-item">
        <span className="l4a-kv-label">{t('detail.version')}</span>
        <span className="l4a-kv-value">{addon.version || '—'}</span>
      </div>
      <div className="l4a-kv-item">
        <span className="l4a-kv-label">{t('detail.size')}</span>
        <span className="l4a-kv-value">{formatBytes(addon.fileSize)}</span>
      </div>
      <div className="l4a-kv-item">
        <span className="l4a-kv-label">{t('detail.filesCount')}</span>
        <span className="l4a-kv-value">{addon.filesCount}</span>
      </div>
      {!redactText && workshopTitle && workshopTitle !== displayName && (
        <div className="l4a-kv-item" style={{ gridColumn: '1 / -1' }}>
          <span className="l4a-kv-label">{t('detail.workshopTitle')}</span>
          <span className="l4a-kv-value selectable">{workshopTitle}</span>
        </div>
      )}
      {!redactText &&
        addonInfoTitle &&
        addonInfoTitle !== displayName &&
        addonInfoTitle !== workshopTitle && (
          <div className="l4a-kv-item" style={{ gridColumn: '1 / -1' }}>
            <span className="l4a-kv-label">{t('detail.addonTitle')}</span>
            <span className="l4a-kv-value selectable">{addonInfoTitle}</span>
          </div>
        )}
      <div className="l4a-kv-item" style={{ gridColumn: '1 / -1' }}>
        <span className="l4a-kv-label">{t('detail.fileName')}</span>
        <span className="l4a-kv-value md-mono selectable">
          {redactText
            ? addon.workshopId
              ? `#${addon.workshopId}`
              : '—'
            : addon.currentFileName || '—'}
        </span>
      </div>
      {activeFingerprint && (
        <div className="l4a-kv-item" style={{ gridColumn: '1 / -1' }}>
          <span className="l4a-kv-label">{t('detail.hash')}</span>
          <div className="l4a-row-wrap">
            <span className="l4a-kv-value md-mono">{activeFingerprint.slice(0, 16)}</span>
            <IconButton
              size="sm"
              label={t('common.copy')}
              onClick={() => onCopy(activeFingerprint)}
            >
              <Copy size={14} />
            </IconButton>
          </div>
        </div>
      )}
      {addon.localTimeUpdated && (
        <div className="l4a-kv-item">
          <span className="l4a-kv-label">{t('detail.localUpdated')}</span>
          <span className="l4a-kv-value">{formatTimestamp(addon.localTimeUpdated)}</span>
        </div>
      )}
      {addon.remoteTimeUpdated && (
        <div className="l4a-kv-item">
          <span className="l4a-kv-label">{t('detail.remoteUpdated')}</span>
          <span className="l4a-kv-value">{formatTimestamp(addon.remoteTimeUpdated)}</span>
        </div>
      )}
    </div>
  );
}

export interface AddonDetailMetadataSectionProps {
  addon: AddonSummary;
  detailFilter: ReturnType<typeof resolveLibraryAddonDetailFilter>;
  onOpenExternal: (url: string) => void;
  onCopy: (text: string) => void;
}

export function AddonDetailMetadataSection({
  addon,
  detailFilter,
  onOpenExternal,
  onCopy,
}: AddonDetailMetadataSectionProps) {
  const { t } = useTranslation();
  const [trackedAddonId, setTrackedAddonId] = useState(addon.id);
  const [showZeroFlags, setShowZeroFlags] = useState(false);

  if (trackedAddonId !== addon.id) {
    setTrackedAddonId(addon.id);
    setShowZeroFlags(false);
  }

  const { primaryInfoEntries, zeroFlagEntries } = useMemo(() => {
    const primary: [string, string][] = [];
    const zeros: [string, string][] = [];
    for (const [k, v] of Object.entries(addon.addonInfo)) {
      const trimmed = v.trim();
      if (!trimmed || k === 'addondescription' || k === 'description') continue;
      if (isZeroContentFlag(k, trimmed)) {
        zeros.push([k, trimmed]);
      } else {
        primary.push([k, trimmed]);
      }
    }
    return { primaryInfoEntries: primary, zeroFlagEntries: zeros };
  }, [addon.addonInfo]);

  const description = addon.addonInfo.addondescription ?? addon.addonInfo.description;
  const visibleInfoEntries = showZeroFlags
    ? [...primaryInfoEntries, ...zeroFlagEntries]
    : primaryInfoEntries;

  return (
    <>
      {description && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
          <span
            className="md-label-medium"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('detail.description')}
          </span>
          <div className="md-body-small selectable l4a-description-box">
            {detailFilter.redactText
              ? detailFilter.pendingEvaluation
                ? t('filter.evaluatingMedia')
                : t('filter.redactedDescription')
              : description}
          </div>
        </div>
      )}

      {detailFilter.redactText ? (
        <div className="md-body-small l4a-description-box">
          {detailFilter.pendingEvaluation
            ? t('filter.evaluatingMedia')
            : detailFilter.exclusionActive
              ? t('filter.redactedMeta')
              : t('filter.redactedDescription')}
        </div>
      ) : (
        (visibleInfoEntries.length > 0 || zeroFlagEntries.length > 0) && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
              <span
                className="md-label-medium"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('detail.metadata')}
              </span>
              {zeroFlagEntries.length > 0 && (
                <Button variant="text" size="sm" onClick={() => setShowZeroFlags((v) => !v)}>
                  {showZeroFlags
                    ? t('detail.hideZeroFlags')
                    : t('detail.showAllFields', {
                        count: primaryInfoEntries.length + zeroFlagEntries.length,
                      })}
                </Button>
              )}
            </div>
            <div className="l4a-list">
              {visibleInfoEntries.map(([k, v]) => {
                const urlValue = isHttpUrl(v);
                const stacked = urlValue || v.length > 28 || v.includes('\n');
                return (
                  <div
                    key={k}
                    className="l4a-info-row"
                    data-stacked={stacked ? 'true' : 'false'}
                  >
                    <span className="l4a-info-key md-body-small md-mono">{k}</span>
                    {urlValue ? (
                      <div className="l4a-info-url-wrap">
                        <button
                          type="button"
                          className="l4a-info-link md-body-small selectable"
                          onClick={() => onOpenExternal(v.trim())}
                        >
                          <span>{v.trim()}</span>
                          <ExternalLink size={12} style={{ flexShrink: 0 }} />
                        </button>
                        <IconButton
                          size="sm"
                          label={t('common.copy')}
                          onClick={() => onCopy(v.trim())}
                        >
                          <Copy size={13} />
                        </IconButton>
                      </div>
                    ) : (
                      <span className="l4a-info-value md-body-small selectable">{v}</span>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        )
      )}
    </>
  );
}
