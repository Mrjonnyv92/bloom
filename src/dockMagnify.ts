/** macOS-style dock magnification and launch bounce. */

/** The dock icon's unmagnified size in CSS px (see `.dock-icon` in Dock.css). */
export const DOCK_ICON_SIZE = 36;

/** How far the cursor's influence reaches, in icon widths each side. */
export const MAGNIFY_REACH_ICONS = 2.5;

/** How long a launched app's icon bounces if no window appears. */
export const BOUNCE_TIMEOUT_MS = 10_000;

/** Largest icon growth under the cursor, as a multiple of the icon's size. */
export function parseMagnificationSize(value: unknown): number {
	const size = parseFloat(String(value ?? ""));
	return Number.isFinite(size) ? Math.min(2, Math.max(1.2, size)) : 1.6;
}

/**
 * How much one icon grows when the cursor is `distance` px from its center:
 * the full `max` at the cursor, easing smoothly to 1 at `range`.
 */
export function magnificationAt(distance: number, range: number, max: number): number {
	if (!(range > 0) || distance >= range) return 1;
	const falloff = Math.cos((Math.PI / 2) * (distance / range));
	return 1 + (max - 1) * falloff * falloff;
}

/**
 * Sets `--mag` on every dock icon for a cursor at `clientX`, or back to 1
 * when `clientX` is null. Writes styles directly: this runs every frame
 * while the cursor moves, which must not re-render the dock.
 */
export function applyMagnification(
	dock: HTMLElement,
	clientX: number | null,
	max: number,
	scale: number
) {
	const range = DOCK_ICON_SIZE * scale * MAGNIFY_REACH_ICONS;
	for (const item of dock.querySelectorAll<HTMLElement>(".dock-icon-wrapper")) {
		let mag = 1;
		if (clientX !== null) {
			const rect = item.getBoundingClientRect();
			mag = magnificationAt(Math.abs(clientX - (rect.left + rect.width / 2)), range, max);
		}
		item.style.setProperty("--mag", mag.toFixed(3));
	}
}
