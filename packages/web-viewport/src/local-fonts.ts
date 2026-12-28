export interface LocalFontInfo {
  family: string;
  fullName: string;
  postscriptName: string;
  style: string;
}

interface LocalFontData {
  family: string;
  fullName: string;
  postscriptName: string;
  style: string;
}

interface QueryLocalFontsWindow extends Window {
  queryLocalFonts?: (options?: { postscriptNames?: string[] }) => Promise<LocalFontData[]>;
}

let cachedFonts: LocalFontInfo[] | null = null;
let pending: Promise<LocalFontInfo[]> | null = null;

export function localFontsSupported(): boolean {
  return typeof (window as QueryLocalFontsWindow).queryLocalFonts === 'function';
}

export async function requestLocalFonts(): Promise<LocalFontInfo[]> {
  if (cachedFonts) return cachedFonts;
  if (pending) return pending;
  const query = (window as QueryLocalFontsWindow).queryLocalFonts;
  if (!query) return [];
  pending = (async () => {
    try {
      const fonts = await query();
      const seen = new Map<string, LocalFontInfo>();
      for (const f of fonts) {
        if (!seen.has(f.family)) {
          seen.set(f.family, {
            family: f.family,
            fullName: f.fullName,
            postscriptName: f.postscriptName,
            style: f.style,
          });
        }
      }
      cachedFonts = [...seen.values()];
      return cachedFonts;
    } catch (err) {
      console.warn('Local Font Access unavailable', err);
      return [];
    } finally {
      pending = null;
    }
  })();
  return pending;
}

export function getCachedLocalFonts(): LocalFontInfo[] {
  return cachedFonts ?? [];
}

/** Pick the best local family for a PDF font name, falling back to generic stacks. */
export function fontStackForPdfFont(pdfFontName: string, serif: boolean): string {
  const normalized = pdfFontName.replace(/^[A-Z]{6}\+/, '').toLowerCase();
  const fonts = cachedFonts ?? [];
  const match = fonts.find((f) => {
    const fam = f.family.toLowerCase();
    return normalized.includes(fam) || fam.includes(normalized.replace(/[^a-z0-9]/g, '')) && fam.length > 3;
  });
  const fallback = serif
    ? '"Noto Serif SC", "SimSun", "Times New Roman", serif'
    : '"Noto Sans SC", "Microsoft YaHei", Arial, sans-serif';
  if (match) return `"${match.family}", ${fallback}`;
  return fallback;
}
