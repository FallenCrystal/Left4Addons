import { useTranslation } from 'react-i18next';
import { formatContentTag, getContentTagTone } from '../../utils/contentTags';

export interface ContentTagChipsProps {
  tags?: readonly string[];
  useIdiomaticWeaponNames?: boolean;
  maxVisible?: number;
  activeTag?: string;
  compact?: boolean;
  interactive?: boolean;
  selectionMode?: 'toggle' | 'action';
  forceLocale?: 'zh' | 'en';
  onSelectTag?: (tag: string) => void;
  onOverflowClick?: () => void;
  className?: string;
}

export function ContentTagChips({
  tags,
  useIdiomaticWeaponNames = true,
  maxVisible,
  activeTag,
  compact = false,
  interactive = false,
  selectionMode = 'toggle',
  forceLocale,
  onSelectTag,
  onOverflowClick,
  className = '',
}: ContentTagChipsProps) {
  const { t, i18n } = useTranslation();

  if (!tags || tags.length === 0) return null;

  const formatT = forceLocale ? i18n.getFixedT(forceLocale) : t;
  const limit = maxVisible !== undefined && maxVisible > 0 ? maxVisible : tags.length;
  const visible = tags.slice(0, limit);
  const hidden = tags.slice(limit);
  const hiddenTooltip =
    hidden.length > 0
      ? t('library.moreContentTags', {
          tags: hidden
            .map((tag) => formatContentTag(tag, formatT, useIdiomaticWeaponNames))
            .join(' · '),
        })
      : undefined;

  return (
    <div
      className={`l4a-content-tags-row ${className}`.trim()}
      data-compact={compact ? 'true' : 'false'}
    >
      {visible.map((tag) => {
        const label = formatContentTag(tag, formatT, useIdiomaticWeaponNames);
        const tone = getContentTagTone(tag);
        const active = selectionMode === 'toggle' && activeTag === tag;
        if (interactive && onSelectTag) {
          return (
            <button
              key={tag}
              type="button"
              className="l4a-content-tag"
              data-tone={tone}
              data-active={active ? 'true' : 'false'}
              data-interactive="true"
              data-tooltip={t('library.filterByContentTag', { name: label })}
              aria-label={t('library.filterByContentTag', { name: label })}
              aria-pressed={selectionMode === 'toggle' ? active : undefined}
              onClick={(e) => {
                e.stopPropagation();
                onSelectTag(tag);
              }}
            >
              <span className="l4a-truncate">{label}</span>
            </button>
          );
        }
        return (
          <span key={tag} className="l4a-content-tag" data-tone={tone}>
            <span className="l4a-truncate">{label}</span>
          </span>
        );
      })}
      {hidden.length > 0 &&
        (onOverflowClick ? (
          <button
            type="button"
            className="l4a-content-tag l4a-content-tag-more"
            data-tone="surface"
            data-interactive="true"
            data-tooltip={hiddenTooltip}
            aria-label={hiddenTooltip}
            onClick={(e) => {
              e.stopPropagation();
              onOverflowClick();
            }}
          >
            +{hidden.length}
          </button>
        ) : (
          <span
            role="note"
            tabIndex={0}
            className="l4a-content-tag l4a-content-tag-more"
            data-tone="surface"
            data-tooltip={hiddenTooltip}
            aria-label={hiddenTooltip}
          >
            +{hidden.length}
          </span>
        ))}
    </div>
  );
}
