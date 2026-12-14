import type { AddonSummary } from '../api/ipc';
import { matchesContentTagSearch } from './contentTags';
import { extractWorkshopIdInput } from './format';

export interface AddonSearchRedactionOptions {
  redactTitle?: boolean;
  redactDescription?: boolean;
  redactMeta?: boolean;
  redactTags?: boolean;
}

export function matchesAddonSearch(
  addon: AddonSummary,
  needle: string,
  redaction?: AddonSearchRedactionOptions,
): boolean {
  const raw = needle.trim();
  if (!raw) return true;
  const q = raw.toLowerCase();
  if (!redaction?.redactTitle) {
    if (addon.title.toLowerCase().includes(q)) return true;
    if (addon.addonTitle?.toLowerCase().includes(q)) return true;
    if (addon.workshopTitle?.toLowerCase().includes(q)) return true;
    if (!redaction?.redactMeta && addon.currentFileName?.toLowerCase().includes(q)) {
      return true;
    }
  }
  if (!redaction?.redactMeta && addon.author?.toLowerCase().includes(q)) return true;
  if (addon.workshopId) {
    const widLower = addon.workshopId.toLowerCase();
    if (widLower.includes(q)) return true;
    if (q.startsWith('#') && q.length > 1 && widLower.includes(q.slice(1))) return true;
    const parsedId = extractWorkshopIdInput(raw);
    if (parsedId && addon.workshopId === parsedId) return true;
  }
  if (addon.categories.some((c) => c.toLowerCase().includes(q))) return true;
  if (
    !redaction?.redactMeta &&
    !redaction?.redactTitle &&
    !redaction?.redactTags &&
    matchesContentTagSearch(addon.contentTags, q)
  ) {
    return true;
  }
  const mapPathNormalized = q.replace(/^(?:.*[\\/])?maps[\\/]/, '');
  const hasMapPathOrExt = mapPathNormalized !== q || mapPathNormalized.endsWith('.bsp');
  const bspStem = hasMapPathOrExt ? mapPathNormalized.replace(/\.bsp$/, '') : null;
  const consoleMapMatch = q.match(
    /^(?:map|changelevel2?|ss_map)\s+["']?([^\s"']+?)(?:\.bsp)?["']?(?:\s+(?:coop|versus|survival|scavenge|realism|mutation\w*))?\s*$/,
  );
  const consoleMapCode = consoleMapMatch
    ? consoleMapMatch[1].replace(/^(?:.*[\\/])?maps[\\/]/, '')
    : null;
  if (
    addon.maps.some((m) => {
      const codeLower = m.code.toLowerCase();
      return (
        codeLower.includes(q) ||
        (bspStem !== null && bspStem.length > 0 && codeLower.includes(bspStem)) ||
        (consoleMapCode !== null &&
          consoleMapCode.length > 0 &&
          codeLower.startsWith(consoleMapCode)) ||
        (!redaction?.redactTitle && m.name.toLowerCase().includes(q))
      );
    })
  ) {
    return true;
  }
  if (!redaction?.redactDescription) {
    const desc = addon.addonInfo.addondescription ?? addon.addonInfo.description;
    if (desc?.toLowerCase().includes(q)) return true;
  }
  return false;
}
