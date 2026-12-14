import { formatIsoTime, type ItemRevisionEntry } from '../../api';

export interface ItemRevisionsTableProps {
  revisions: ItemRevisionEntry[];
}

export function ItemRevisionsTable({ revisions }: ItemRevisionsTableProps) {
  return (
    <div>
      <div className="cat-label" style={{ marginBottom: 8 }}>
        历史快照修订时间线 ({revisions.length})
      </div>
      <div className="cat-table-wrap">
        <table className="cat-table">
          <thead>
            <tr>
              <th>记录时间</th>
              <th>状态</th>
              <th>远端版本</th>
              <th>依赖数</th>
              <th>来源</th>
            </tr>
          </thead>
          <tbody>
            {revisions.map((rev) => (
              <tr key={rev.id}>
                <td style={{ fontSize: 12 }}>{formatIsoTime(rev.recordedAt)}</td>
                <td>
                  <span className="cat-badge">{rev.status}</span>
                </td>
                <td className="cat-mono" style={{ fontSize: 12 }}>
                  {rev.timeUpdated ?? '—'}
                </td>
                <td className="cat-mono">{rev.dependencies.length}</td>
                <td className="cat-mono" style={{ fontSize: 12 }}>
                  {rev.source}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
