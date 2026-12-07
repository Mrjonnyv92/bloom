// Which tiles and round buttons the notch's command center shows, in order.
// Stored as JSON arrays of ids in `bloom-cc-pills` and `bloom-cc-buttons`.

export const PILL_IDS = ["wifi", "dockMode", "bluetooth", "notchMode"] as const;
export const BUTTON_IDS = [
	"dnd",
	"powerMode",
	"darkMode",
	"mic",
	"tray",
	"notifications",
	"screenshot",
	"lock",
	"settings",
	"restart"
] as const;

export type PillId = (typeof PILL_IDS)[number];
export type ButtonId = (typeof BUTTON_IDS)[number];
export type PowerMode = "efficiency" | "balanced" | "performance";

export const DEFAULT_PILLS: PillId[] = [...PILL_IDS];
export const DEFAULT_BUTTONS: ButtonId[] = ["dnd", "powerMode", "tray", "notifications", "settings", "restart"];

/** The saved list, keeping only known ids once each; the default when unset or unreadable. */
export function parseControlList<T extends string>(
	raw: unknown,
	known: readonly T[],
	fallback: T[]
): T[] {
	let list: unknown = raw;
	if (typeof raw === "string") {
		try {
			list = JSON.parse(raw);
		} catch {
			return fallback;
		}
	}
	if (!Array.isArray(list)) return fallback;
	const seen = new Set<T>();
	for (const id of list) {
		if ((known as readonly unknown[]).includes(id)) seen.add(id as T);
	}
	return [...seen];
}

/** Turns one control on or off, keeping the catalog's order. */
export function toggleControl<T extends string>(list: T[], id: T, known: readonly T[]): T[] {
	const on = new Set(list);
	if (on.has(id)) on.delete(id);
	else on.add(id);
	return known.filter((k) => on.has(k));
}

const POWER_ORDER: PowerMode[] = ["efficiency", "balanced", "performance"];

export function nextPowerMode(mode: PowerMode): PowerMode {
	return POWER_ORDER[(POWER_ORDER.indexOf(mode) + 1) % POWER_ORDER.length];
}
