// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { searchPreviewWorkshop } from './workshop';

describe('preview Workshop search', () => {
  it.each([
    'steam://url/CommunityFilePage/3499001245/',
    'STEAM://url/CommunityFilePage/0003499001245/',
    'https://steamcommunity.com/sharedfiles/filedetails/?ID=0003499001245',
    'steamcommunity.com/workshop/filedetails/?searchtext=pack&id=3499001245',
    '#0003499001245',
    '0003499001245',
  ])('finds a collection by its Workshop ID or link %s', (query) => {
    const response = searchPreviewWorkshop({ query });

    expect(response.total).toBe(1);
    expect(response.items[0]?.workshopId).toBe('3499001245');
    expect(response.items[0]?.fileType).toBe('collection');
  });

  it.each([
    'https://steamcommunity.com/groups/example?id=2814104912',
    'https://example.test/steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
    'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912extra',
    '#',
    '#0',
    '#4912',
  ])('rejects non-Workshop URL or non-matching exact # query %s', (query) => {
    expect(searchPreviewWorkshop({ query }).items).toEqual([]);
  });
});
