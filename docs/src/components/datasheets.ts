import manifest from '../data/datasheets.json';

export interface Datasheet {
	id: string;
	title: string;
	vendor: string;
	parts: string[];
	kind: string;
	language: string;
	translation_of?: string;
	revision?: string;
	external?: boolean;
	file?: string;
	source_url: string;
	retrieved: string;
	sha256?: string;
	bytes?: number;
	official: boolean;
	notes?: string;
	archived?: boolean;
}

/** One document and its translations, original language first. */
export interface DatasheetGroup {
	main: Datasheet;
	versions: Datasheet[];
}

export const datasheets = (manifest as Datasheet[]).filter((entry) => !entry.archived);

const languageNames: Record<string, string> = {
	en: 'English',
	zh: '中文',
	ja: '日本語',
	ko: '한국어',
	de: 'Deutsch',
	fr: 'Français',
};

export const partNames: Record<string, string> = {
	d121: 'ArtInChip D121',
	ch32x035: 'WCH CH32X035',
	gt911: 'Goodix GT911',
	ch340: 'WCH CH340',
	p25q128h: 'Puya P25Q128H',
};

export function languageName(code: string): string {
	return languageNames[code] ?? code;
}

export function partName(id: string): string {
	return partNames[id] ?? id;
}

export function formatBytes(bytes: number): string {
	if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
	return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function languageOrder(a: Datasheet, b: Datasheet): number {
	if (a.language === b.language) return 0;
	if (a.language === 'en') return -1;
	if (b.language === 'en') return 1;
	return a.language.localeCompare(b.language);
}

/** Group entries with their translations. Translations whose original is not in `entries` stand alone. */
export function groupDatasheets(entries: Datasheet[]): DatasheetGroup[] {
	const ids = new Set(entries.map((e) => e.id));
	const groups = new Map<string, Datasheet[]>();
	for (const entry of entries) {
		const root = entry.translation_of && ids.has(entry.translation_of) ? entry.translation_of : entry.id;
		groups.set(root, [...(groups.get(root) ?? []), entry]);
	}
	return [...groups.values()]
		.map((versions) => {
			versions.sort(languageOrder);
			return { main: versions.find((v) => v.language === 'en') ?? versions[0]!, versions };
		})
		.sort((a, b) => kindRank(a.main.kind) - kindRank(b.main.kind) || a.main.title.localeCompare(b.main.title));
}

const KIND_ORDER = ['datasheet', 'reference-manual', 'user-manual', 'programming-guide', 'product-brief', 'schematic', 'application-note'];

function kindRank(kind: string): number {
	const i = KIND_ORDER.indexOf(kind);
	return i === -1 ? KIND_ORDER.length : i;
}

/** "reference-manual" -> "reference manual". */
export function kindName(kind: string): string {
	return kind.replace(/-/g, ' ');
}
