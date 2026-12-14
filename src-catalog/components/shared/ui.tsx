import type { ReactNode } from 'react';
import { Check, Copy, Moon, Server, Sun } from 'lucide-react';
import { Button, IconButton } from '../../../src/components/m3/primitives';
import type { PillTone } from './hooks';

export function StatusPill({ tone, children }: { tone: PillTone; children: ReactNode }) {
  return (
    <span className="md-pill" data-tone={tone}>
      {children}
    </span>
  );
}

export function CatalogPageHeader({
  title,
  description,
  actions,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="cat-page-header">
      <div>
        <h2 className="md-headline-small">{title}</h2>
        {description ? <p className="md-body-medium cat-page-desc">{description}</p> : null}
      </div>
      {actions ? <div className="l4a-row-wrap">{actions}</div> : null}
    </div>
  );
}

export function SectionCard({
  title,
  icon,
  actions,
  subtitle,
  children,
}: {
  title: ReactNode;
  icon?: ReactNode;
  actions?: ReactNode;
  subtitle?: ReactNode;
  children: ReactNode;
}) {
  const heading = (
    <h3 className={icon ? 'md-title-medium l4a-row-wrap' : 'md-title-medium'}>
      {icon}
      <span>{title}</span>
    </h3>
  );
  return (
    <section className="l4a-section-card">
      {actions || subtitle ? (
        <div>
          {actions ? (
            <div className="l4a-row-wrap cat-between">
              {heading}
              <div className="l4a-row-wrap">{actions}</div>
            </div>
          ) : (
            heading
          )}
          {subtitle ? (
            <div className="md-body-small cat-muted" style={{ marginTop: 4 }}>
              {subtitle}
            </div>
          ) : null}
        </div>
      ) : (
        heading
      )}
      {children}
    </section>
  );
}

export function BrandThemeHeader({
  title,
  subtitle,
  heading = false,
  theme,
  onToggleTheme,
}: {
  title: string;
  subtitle: string;
  heading?: boolean;
  theme: 'dark' | 'light';
  onToggleTheme: () => void;
}) {
  return (
    <div className="l4a-row-wrap cat-between">
      <div className="cat-brand">
        <div className="cat-brand-mark">
          <Server size={18} />
        </div>
        <div>
          {heading ? (
            <>
              <h1 className="md-title-large">{title}</h1>
              <p className="md-body-small cat-muted">{subtitle}</p>
            </>
          ) : (
            <>
              <div className="md-title-medium">{title}</div>
              <div className="md-body-small cat-muted">{subtitle}</div>
            </>
          )}
        </div>
      </div>
      <IconButton
        variant={heading ? 'outlined' : 'standard'}
        size="sm"
        label="切换深浅色主题"
        onClick={onToggleTheme}
      >
        {theme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}
      </IconButton>
    </div>
  );
}

export function CopyButton({
  copied,
  label,
  iconSize = 13,
  onClick,
}: {
  copied: boolean;
  label: string;
  iconSize?: number;
  onClick: () => void;
}) {
  return (
    <Button
      variant="outlined"
      size="sm"
      icon={copied ? <Check size={iconSize} /> : <Copy size={iconSize} />}
      onClick={onClick}
    >
      {label}
    </Button>
  );
}
