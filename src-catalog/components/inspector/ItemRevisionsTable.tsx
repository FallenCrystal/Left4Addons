import { formatTimestamp, type ItemRevisionEntry } from '../../api';
import { itemStatusTone } from '../shared/statusTone';

export interface ItemRevisionsTableProps {
  revisions: ItemRevisionEntry[];
}

export function ItemRevisionsTable({ revisions }: ItemRevisionsTableProps) {
  return (
    <div>
      <div className="md-label-medium cat-muted" style={{ marginBottom: 8 }}>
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
                <td className="md-body-small">{formatTimestamp(rev.recordedAt)}</td>
                <td>
                  <span className="md-pill" data-tone={itemStatusTone(rev.status)}>
                    {rev.status}
                  </span>
                </td>
                <td className="md-mono md-body-small">{rev.timeUpdated ?? '—'}</td>
                <td className="md-mono md-body-small">{rev.dependencies.length}</td>
                <td className="md-mono md-body-small">{rev.source}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
