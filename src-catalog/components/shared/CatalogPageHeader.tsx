import type { ReactNode } from 'react';

export interface CatalogPageHeaderProps {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
}

export function CatalogPageHeader({
  title,
  description,
  actions,
}: CatalogPageHeaderProps) {
  return (
    <div className="cat-page-header">
      <div>
        <h2 className="md-headline-small">{title}</h2>
        {description ? (
          <p className="md-body-medium cat-page-desc">{description}</p>
        ) : null}
      </div>
      {actions ? <div className="l4a-row-wrap">{actions}</div> : null}
    </div>
  );
}
