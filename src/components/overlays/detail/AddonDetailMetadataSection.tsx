import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Copy, ExternalLink } from 'lucide-react';
import type { AddonSummary } from '../../../api/ipc';
import type { resolveLibraryAddonDetailFilter } from '../../../utils/contentFilter';
import { formatBytes, formatTimestamp } from '../../../utils/format';
import { Button, IconButton, KvGrid, type KvGridItem } from '../../m3/primitives';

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
  const items: KvGridItem[] = [
    {
      key: 'author',
      label: t('detail.author'),
      value: redactText ? t('filter.redactedAuthor') : addon.author || t('common.unknown'),
    },
    { key: 'version', label: t('detail.version'), value: addon.version || '—' },
    { key: 'size', label: t('detail.size'), value: formatBytes(addon.fileSize) },
    { key: 'filesCount', label: t('detail.filesCount'), value: addon.filesCount },
    ...(!redactText && workshopTitle && workshopTitle !== displayName
      ? [
          {
            key: 'workshopTitle',
            label: t('detail.workshopTitle'),
            value: workshopTitle,
            selectable: true,
            fullWidth: true,
          },
        ]
      : []),
    ...(!redactText &&
    addonInfoTitle &&
    addonInfoTitle !== displayName &&
    addonInfoTitle !== workshopTitle
      ? [
          {
            key: 'addonTitle',
            label: t('detail.addonTitle'),
            value: addonInfoTitle,
            selectable: true,
            fullWidth: true,
          },
        ]
      : []),
    {
      key: 'fileName',
      label: t('detail.fileName'),
      value: redactText
        ? addon.workshopId
          ? `#${addon.workshopId}`
          : '—'
        : addon.currentFileName || '—',
      mono: true,
      selectable: true,
      fullWidth: true,
    },
    ...(activeFingerprint
      ? [
          {
            key: 'hash',
            label: t('detail.hash'),
            fullWidth: true,
            value: (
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
            ),
          },
        ]
      : []),
    ...(addon.localTimeUpdated
      ? [
          {
            key: 'localUpdated',
            label: t('detail.localUpdated'),
            value: formatTimestamp(addon.localTimeUpdated),
          },
        ]
      : []),
    ...(addon.remoteTimeUpdated
      ? [
          {
            key: 'remoteUpdated',
            label: t('detail.remoteUpdated'),
            value: formatTimestamp(addon.remoteTimeUpdated),
          },
        ]
      : []),
  ];

  return <KvGrid items={items} />;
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
